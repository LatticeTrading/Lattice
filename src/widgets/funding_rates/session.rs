//! The Funding Rates' session ([`Funding`]): the statistics watches its
//! markets need, and the rows its view shows (the widget's data, described
//! in the parent module).

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::{Column, FundingRatesSettings, PairKey, Past, Period, Toggle};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Capabilities, Ferris, MarketSelection, MarketStatsScope, Product, StatsFieldName,
            StatsSnapshot,
            funding_history::{FundingSummary, Settled, WINDOWS},
            market_stats::{Decimal, FieldState, Funding as FundingValue, StatsMarket},
            market_totals::{CoinTotals, MOST},
            stats_scopes,
            universe::FeedSnap,
        },
        net::{ApiError, QueryState, Watch},
    },
    exchanges, format,
    widgets::common::{Keyed, Shared},
};

/// Funding is a perpetual's: the only product asked for.
const PRODUCTS: [Product; 1] = [Product::Perp];
/// The one field asked for, so a scope's request stays small.
const FIELDS: [StatsFieldName; 1] = [StatsFieldName::Funding];
/// How often the rows are made again while shown: ages count seconds, and
/// a value turns stale without new data.
const TICK: Duration = Duration::from_secs(1);
/// What a cell with nothing to show reads.
pub(super) const NONE: &str = "—";

/// Which way a rate reads: what colors it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::widgets) enum Sign {
    Positive,
    Negative,
    Zero,
}

/// One period's rate as its cell shows it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::widgets) struct Rate {
    /// `0.00125%`.
    pub text: String,
    pub sign: Sign,
}

impl Rate {
    /// An API-supplied percentage for display (the old app's
    /// `formatFundingPercentage`, and how it told the sign: from what
    /// shows, so a rate that rounds to zero has none).
    pub(in crate::widgets) fn of(percent: &Decimal) -> Self {
        Self::written(percent.as_str())
    }

    /// [`Self::of`] of a percentage as text.
    fn written(percent: &str) -> Self {
        let text = format!("{}%", format::funding_rate(percent));
        let sign = if text == "0%" {
            Sign::Zero
        } else if text.starts_with('-') {
            Sign::Negative
        } else {
            Sign::Positive
        };
        Self { text, sign }
    }
}

/// A figure worked out from settled rates, with what its cell says on hover:
/// how it came to be, or why there is none.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Figure {
    pub rate: Option<Rate>,
    pub says: String,
}

impl Figure {
    fn none(says: impl Into<String>) -> Self {
        Self {
            rate: None,
            says: says.into(),
        }
    }

    pub fn text(&self) -> &str {
        self.rate.as_ref().map_or(NONE, |rate| &rate.text)
    }

    pub fn sign(&self) -> Option<Sign> {
        self.rate.as_ref().map(|rate| rate.sign)
    }
}

/// One watched market's row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub key: PairKey,
    pub market: Rc<MarketSelection>,
    /// Each period's rate, in [`Period::ALL`]'s order; `None` while the
    /// funding is not available (or stale) or the API restates none.
    pub rates: [Option<Rate>; 4],
    /// What it has paid, in [`Past::ALL`]'s order.
    past: [Figure; 4],
    /// What its coin pays a year on every exchange.
    coin: Figure,
    /// How often funding is paid (`8h`).
    pub interval: String,
    /// How long ago the backend received the funding (`12s`).
    pub age: String,
    /// When it did, as ISO 8601.
    pub received: String,
}

impl Row {
    /// `period`'s rate.
    pub fn rate(&self, period: Period) -> Option<&Rate> {
        let at = Period::ALL.iter().position(|kept| *kept == period)?;
        self.rates[at].as_ref()
    }

    /// What `column` shows of it that is worked out from many rates.
    pub fn figure(&self, column: Column) -> Option<&Figure> {
        match column {
            Column::Coin => Some(&self.coin),
            Column::Past(past) => Some(&self.past[past as usize]),
            _ => None,
        }
    }
}

/// A watched market, with what its row is known and ordered by.
#[derive(Clone, PartialEq)]
pub(super) struct Watched {
    key: PairKey,
    market: Rc<MarketSelection>,
}

/// What the widget says above its rows, besides them.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// No exchange serves funding statistics.
    Unsupported,
    Ready,
}

/// One scope the session polls, and its query's state.
#[derive(Clone)]
struct Feed {
    scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
    }
}

/// An exchange's funding summary as asked for.
type Summary = QueryState<FundingSummary>;

/// The summaries watched, by exchange.
type Summaries = Signal<Vec<(String, ReadSignal<Summary>)>>;

/// Some coins' totals as asked for.
type Totals = QueryState<CoinTotals>;

/// What the rows show besides their own statistics.
#[derive(Default)]
pub(super) struct Besides {
    /// The summaries, by exchange.
    pub past: Vec<(String, Summary)>,
    /// The totals, each request's with the markets it named.
    pub coins: Vec<(Vec<String>, Totals)>,
}

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// A Funding Rates widget's session state: what its view shows (its
/// watches live in the effects `new` starts).
pub(crate) struct Funding {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// What to say above the rows.
    pub(super) status: Memo<Status>,
    /// The rows, in the table's order, updated while the widget is visible.
    pub(super) rows: Signal<Shared<Vec<Row>>>,
}

impl Funding {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<FundingRatesSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let feeds = signal(Vec::<Feed>::new());
        // Whether any exchange serves funding statistics; `None` until the
        // capabilities are known.
        let offered = signal(None::<bool>);
        let watched = computed(move || settings.with(|settings| ordered(settings.markets())));
        let exchanges = computed(move || {
            let mut exchanges: Vec<String> = watched.with(|watched| {
                watched
                    .iter()
                    .map(|watched| watched.market.exchange.clone())
                    .collect()
            });
            exchanges.sort();
            exchanges.dedup();
            exchanges
        });
        let summaries = follow_summaries(scope, ferris.clone(), settings, exchanges);
        let totals = follow_totals(scope, ferris.clone(), settings, watched);
        follow_exchanges(scope, ferris, found, exchanges, feeds, offered);

        let status = computed(move || {
            let failed = found.with(|state| match (&state.data, &state.error) {
                (None, None) => Some(Status::Loading),
                (None, Some(error)) => Some(Status::Failed(error.message.clone())),
                _ => None,
            });
            match (failed, offered.get()) {
                (Some(status), _) => status,
                (None, Some(false)) => Status::Unsupported,
                _ => Status::Ready,
            }
        });

        let rows = signal(Shared::new(Vec::new()));
        scope.while_visible(move || {
            // Bumped every second while there are rows to age.
            let tick = signal(0_u64);
            effect(move || {
                tick.get();
                let now = unix_ms();
                let snaps: Vec<FeedSnap> = feeds.with(|feeds| {
                    feeds
                        .iter()
                        .map(|feed| {
                            feed.state.with(|state| {
                                FeedSnap::new(
                                    feed.scope.clone(),
                                    state.data.clone(),
                                    state.error.clone(),
                                )
                            })
                        })
                        .collect()
                });
                let past: Vec<(String, Summary)> = summaries.with(|summaries| {
                    let read = |(exchange, state): &(String, ReadSignal<Summary>)| {
                        (exchange.clone(), state.get())
                    };
                    summaries.iter().map(read).collect()
                });
                let coins = totals.with(|totals| {
                    let read = |(ids, state): &(Vec<String>, ReadSignal<Totals>)| {
                        (ids.clone(), state.get())
                    };
                    totals.iter().map(read).collect()
                });
                let besides = Besides { past, coins };
                let next = watched.with(|watched| rows_of(watched, &snaps, &besides, now));
                rows.set(Shared::new(next));
            });
            spawn(async move {
                let mut ticks = 0_u64;
                loop {
                    timer(TICK).await;
                    if watched.with_untracked(Vec::is_empty) {
                        continue;
                    }
                    ticks = ticks.wrapping_add(1);
                    tick.try_set(ticks);
                }
            });
        });

        Self {
            _discovery: discovery,
            status,
            rows,
        }
    }
}

/// `markets` in the table's order: by exchange name, then pair, then
/// catalog id (the old app's sort).
pub(super) fn ordered(markets: &[MarketSelection]) -> Vec<Watched> {
    let mut watched: Vec<Watched> = markets
        .iter()
        .map(|market| Watched {
            key: PairKey::of(market),
            market: Rc::new(market.clone()),
        })
        .collect();
    watched.sort_by(|a, b| {
        let (a, b) = (&a.market, &b.market);
        format::compare_text(
            exchanges::display_name(&a.exchange),
            exchanges::display_name(&b.exchange),
        )
        .then_with(|| format::compare_text(&a.symbol, &b.symbol))
        .then_with(|| a.market_id.cmp(&b.market_id))
    });
    watched
}

/// Watches what the markets of each of `exchanges` have paid while a column
/// shows it: one request per exchange, shared with whatever else asks.
fn follow_summaries(
    session: SessionScope,
    ferris: Ferris,
    settings: Signal<FundingRatesSettings>,
    exchanges: Memo<Vec<String>>,
) -> Summaries {
    let shows = computed(move || settings.with(FundingRatesSettings::shows_past));
    let watches = Keyed::<String, Watch<FundingSummary>>::default();
    let summaries = signal(Vec::new());
    effect(move || {
        let wanted = if shows.get() {
            exchanges.get()
        } else {
            Vec::new()
        };
        untracked(|| {
            watches.follow(
                wanted
                    .into_iter()
                    .map(|exchange| (exchange.clone(), exchange)),
                |_, _| true,
                |exchange| {
                    let query = ferris.funding_summary_query(exchange);
                    session.run(|| ferris.queries().watch(query))
                },
            );
            summaries.set(watches.with(|held| {
                let state = |(exchange, watch): &(String, Watch<FundingSummary>)| {
                    (exchange.clone(), watch.state())
                };
                held.iter().map(state).collect()
            }));
        });
    });
    summaries
}

/// Watches the totals of the coins of `watched` while their column shows:
/// a request for each [`MOST`] of the markets, in the order of their ids, so
/// widgets of the same markets share it. Other markets are another request.
fn follow_totals(
    session: SessionScope,
    ferris: Ferris,
    settings: Signal<FundingRatesSettings>,
    watched: Memo<Vec<Watched>>,
) -> Signal<Vec<(Vec<String>, ReadSignal<Totals>)>> {
    let wanted = computed(move || {
        if !settings.with(|settings| settings.shows(Toggle::CoinAverage)) {
            return Vec::new();
        }
        let mut ids: Vec<String> = watched.with(|watched| {
            let ids = watched.iter();
            ids.filter_map(|watched| watched.market.market_id.clone())
                .collect()
        });
        ids.sort();
        ids.dedup();
        ids.chunks(MOST).map(<[String]>::to_vec).collect::<Vec<_>>()
    });
    let watches = Keyed::<Vec<String>, Watch<CoinTotals>>::default();
    let totals = signal(Vec::new());
    effect(move || {
        let wanted = wanted.get();
        untracked(|| {
            watches.follow(
                wanted.into_iter().map(|ids| (ids.clone(), ids)),
                |_, _| true,
                |ids| {
                    let query = ferris.coin_totals_query(ids);
                    session.run(|| ferris.queries().watch(query))
                },
            );
            totals.set(watches.with(|held| {
                let state =
                    |(ids, watch): &(Vec<String>, Watch<CoinTotals>)| (ids.clone(), watch.state());
                held.iter().map(state).collect()
            }));
        });
    });
    totals
}

/// What the coin of `market` pays a year on every exchange, by the totals it
/// was asked in.
fn coin_of(market: &MarketSelection, totals: &[(Vec<String>, Totals)]) -> Figure {
    let id = market.market_id.as_deref().unwrap_or_default();
    let asked = totals
        .iter()
        .find(|(ids, _)| ids.iter().any(|asked| asked == id));
    let Some((_, state)) = asked.filter(|(_, state)| !state.is_loading()) else {
        return Figure::none("The coin's funding is loading.");
    };
    let Some(totals) = &state.data else {
        let says = state
            .error
            .as_ref()
            .map(|error| unread("coin funding", error));
        return Figure::none(says.unwrap_or_default());
    };
    let Some(coin) = totals.of(id) else {
        return Figure::none("This market is not recorded, so its coin is not known.");
    };
    let Some(apr) = coin.funding_apr else {
        return Figure::none(format!(
            "No exchange has both a funding rate and an open interest of {}.",
            coin.coin
        ));
    };
    let mut says = format!(
        "{}'s funding a year across all exchanges, weighted by open interest:",
        coin.coin
    );
    for member in &coin.members {
        says.push_str(&format!(
            "\n{}  {:.1}% of it at {}",
            exchanges::display_name(&member.exchange),
            member.weight,
            Rate::written(&member.apr.to_string()).text,
        ));
    }
    if totals.stale || state.error.is_some() {
        says.push_str("\nNot up to date: the latest refresh failed.");
    }
    Figure {
        rate: Some(Rate::written(&apr.to_string())),
        says,
    }
}

/// What `market` has paid, in [`Past::ALL`]'s order, by its exchange's
/// summary as of `now`.
fn past_of(market: &MarketSelection, summary: Option<&Summary>, now: f64) -> [Figure; 4] {
    let none = |says: String| Past::ALL.map(|_| Figure::none(says.clone()));
    let Some(state) = summary.filter(|state| !state.is_loading()) else {
        return none("The settled rates are loading.".to_owned());
    };
    let Some(summary) = &state.data else {
        let says = state
            .error
            .as_ref()
            .map_or_else(String::new, |error| unread("funding history", error));
        return none(says);
    };
    let fetching = if summary.complete {
        ""
    } else {
        " The past is still being fetched."
    };
    let id = market.market_id.as_deref().unwrap_or_default();
    let Some(settled) = summary.markets.get(id) else {
        return none(format!(
            "There are no settled rates of this market.{fetching}"
        ));
    };
    let mut note = String::new();
    if summary.sampled {
        let exchange = exchanges::display_name(&market.exchange);
        note.push_str(&format!(
            " {exchange} publishes no past rates: these are the ones seen nearest each settlement."
        ));
    }
    if summary.stale || state.error.is_some() {
        note.push_str(" The latest refresh failed: this is from before it.");
    }
    let last = match settled.last_ms {
        Some(at) => format!(" The last one was at {}.", format::iso_time(Some(at))),
        None => String::new(),
    };
    Past::ALL.map(|past| match past {
        Past::Week | Past::Month | Past::Quarter => {
            let at = past as usize;
            let days = WINDOWS[at];
            match settled.paid[at] {
                Some(paid) => Figure {
                    rate: Some(Rate::written(&paid.to_string())),
                    says: format!(
                        "The settled rates of the last {days} days added up.{last}{note}"
                    ),
                },
                None => Figure::none(format!("{}{fetching}", lacking(settled, days, now))),
            }
        }
        Past::Percentile => match settled.percentile {
            Some(share) => Figure {
                rate: Some(Rate {
                    text: format!("{share:.1}"),
                    sign: Sign::Zero,
                }),
                says: format!(
                    "{share:.1}% of the settled rates of the last 90 days were at or below the \
                     last one, each restated per year.{last}{note}"
                ),
            },
            None => Figure::none(format!("{}{fetching}", lacking(settled, 14, now))),
        },
    })
}

/// Why there is no `what`: a Ferris that does not serve it yet says 404
/// and nothing else.
fn unread(what: &str, error: &ApiError) -> String {
    if error.status == Some(404) {
        format!("This server does not serve {what} yet.")
    } else {
        format!("The {what} could not be read: {}", error.message)
    }
}

/// Why `settled` has no figure over `days` days.
fn lacking(settled: &Settled, days: u32, now: f64) -> String {
    const DAY: f64 = 86_400_000.0;
    match settled.first_ms {
        Some(first) if now - first < f64::from(days) * DAY => {
            let since = format::iso_time(Some(first));
            let since = since.get(..10).unwrap_or(&since);
            format!("Settled rates go back to {since} only: this needs {days} days of them.")
        }
        Some(_) => format!("A settled rate of the last {days} days is missing."),
        None => "There are no settled rates of this market.".to_owned(),
    }
}

/// Keeps one statistics watch per funding scope of the exchanges whose
/// markets are watched, and `feeds` listing them: an exchange with no
/// watched market is not polled, a scope no longer needed is let go (the
/// shared query keeps its value for a while, so watching it again soon is
/// instant), and a kept scope keeps its watch and its data. `offered` says
/// whether the capabilities offer any funding scope at all. Runs under the
/// session, so the watches live as long as it does.
fn follow_exchanges(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    exchanges: Memo<Vec<String>>,
    feeds: Signal<Vec<Feed>>,
    offered: Signal<Option<bool>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Vec<String>)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = exchanges.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same exchanges change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, exchanges)| {
                Rc::ptr_eq(document, &capabilities) && *exchanges == wanted
            });
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), wanted.clone()));
        untracked(|| {
            let scopes = stats_scopes(&capabilities, &PRODUCTS, &FIELDS);
            let any = Some(!scopes.is_empty());
            if offered.get_untracked() != any {
                offered.set(any);
            }
            let polled = scopes
                .into_iter()
                .filter(|scope| wanted.contains(&scope.exchange));
            // A kept scope keeps its watch unless its cadence changed (the
            // new watch is made before the old one goes, so the value stays
            // cached between them).
            watches.follow(
                polled.map(|scope| (scope.key.clone(), Rc::new(scope))),
                |(held, _), scope| {
                    let same = held.capability.poll_interval == scope.capability.poll_interval;
                    if same {
                        *held = scope.clone();
                    }
                    same
                },
                |scope| {
                    let watch =
                        session.run(|| ferris.queries().watch(ferris.market_stats_query(scope)));
                    (scope.clone(), watch)
                },
            );
            feeds.set(watches.with(|held| {
                held.iter()
                    .map(|(_, (scope, watch))| Feed {
                        scope: scope.clone(),
                        state: watch.state(),
                    })
                    .collect()
            }));
        });
    });
}

/// `market`'s statistics and the feed they came in: the last listing of
/// its catalog id among its exchange's scopes.
fn statistics<'a>(
    snaps: &'a [FeedSnap],
    market: &MarketSelection,
) -> Option<(&'a FeedSnap, &'a StatsMarket)> {
    let id = market.market_id.as_deref()?;
    snaps
        .iter()
        .filter(|snap| snap.scope.exchange == market.exchange)
        .filter_map(|snap| {
            let markets = &snap.snapshot.as_ref()?.markets;
            let stats = markets.iter().rev().find(|stats| stats.market_id == id)?;
            Some((snap, stats))
        })
        .next_back()
}

/// The rows of `watched`, in its order, from what `snaps` and `besides` hold
/// as of `now`.
pub(super) fn rows_of(
    watched: &[Watched],
    snaps: &[FeedSnap],
    besides: &Besides,
    now: f64,
) -> Vec<Row> {
    watched
        .iter()
        .map(|watched| row(watched, snaps, besides, now))
        .collect()
}

/// `watched`'s row as of `now`: its rates while its funding is available
/// or stale, and its interval and age whatever its state (the old table's
/// rules).
fn row(watched: &Watched, snaps: &[FeedSnap], besides: &Besides, now: f64) -> Row {
    let mut summaries = besides.past.iter();
    let summary = summaries.find(|(exchange, _)| *exchange == watched.market.exchange);
    let field = statistics(snaps, &watched.market).and_then(|(snap, stats)| {
        let field = stats.fields.funding.as_ref()?;
        Some((snap.effective(stats, StatsFieldName::Funding, now), field))
    });
    let value = field.and_then(|(_, field)| field.value.as_ref());
    let equivalents = field
        .filter(|(state, _)| matches!(state, FieldState::Available | FieldState::Stale))
        .and(value)
        .and_then(|value| value.equivalents.as_ref());
    let rates = Period::ALL.map(|period| {
        let equivalents = equivalents?;
        let percent = match period {
            Period::Hour => &equivalents.one_hour_percent,
            Period::EightHours => &equivalents.eight_hour_percent,
            Period::Day => &equivalents.one_day_percent,
            Period::Year => &equivalents.annualized_percent,
        };
        percent.as_ref().map(Rate::of)
    });
    let received = field.and_then(|(_, field)| field.received_timestamp);
    Row {
        key: watched.key.clone(),
        market: watched.market.clone(),
        rates,
        past: past_of(&watched.market, summary.map(|(_, summary)| summary), now),
        coin: coin_of(&watched.market, &besides.coins),
        interval: value.map_or_else(|| NONE.to_owned(), payment_interval),
        age: received.map_or_else(
            || NONE.to_owned(),
            |at| format!("{}s", ((now - at) / 1000.0).floor().max(0.0)),
        ),
        received: received.map_or_else(|| NONE.to_owned(), |at| format::iso_time(Some(at))),
    }
}

/// How often `funding` is paid: in whole hours or minutes when it is, else
/// in milliseconds.
pub(in crate::widgets) fn payment_interval(funding: &FundingValue) -> String {
    interval_text(funding.payment_interval_ms)
}

/// A payment interval of so many milliseconds, as [`payment_interval`]
/// writes it.
pub(in crate::widgets) fn interval_text(ms: Option<f64>) -> String {
    const HOUR: f64 = 3_600_000.0;
    const MINUTE: f64 = 60_000.0;
    match ms {
        None => NONE.to_owned(),
        Some(ms) if ms % HOUR == 0.0 => format!("{}h", ms / HOUR),
        Some(ms) if ms % MINUTE == 0.0 => format!("{}m", ms / MINUTE),
        Some(ms) => format!("{ms}ms"),
    }
}
