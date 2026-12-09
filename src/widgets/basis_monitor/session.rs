//! The Basis Monitor's session ([`BasisSession`]): the statistics watches
//! its markets need, and the rows its view shows (the widget's data,
//! described in the parent module).
//!
//! The figures are worked out by plain functions the tests call:
//! [`basis_bps`], [`annualized`], [`next_funding`] and [`countdown_text`],
//! and [`rows_of`], which makes the rows from the feeds' snapshots.

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::BasisMonitorSettings;
use crate::{
    data::{
        SessionScope,
        ferris::{
            Capabilities, Ferris, MarketKey, MarketSelection, MarketStatsScope, MarketType,
            Product, StatsFieldName, StatsSnapshot,
            market_stats::{FieldState, Funding as FundingValue, StatsField, StatsMarket},
            stats_scopes,
            universe::FeedSnap,
        },
        net::{QueryState, Watch},
    },
    exchanges, format,
    widgets::{
        common::{Keyed, Shared},
        funding_rates::session::{Rate, Sign, payment_interval},
    },
};

/// The products with a mark price and an index to hold it against.
const PRODUCTS: [Product; 2] = [Product::Perp, Product::Future];
/// The fields asked for: the three prices and the two fundings.
const FIELDS: [StatsFieldName; 5] = [
    StatsFieldName::MarkPrice,
    StatsFieldName::IndexPrice,
    StatsFieldName::LastPrice,
    StatsFieldName::Funding,
    StatsFieldName::LastSettledFunding,
];
/// How often the rows are made again while shown: the countdowns count
/// seconds, and a value turns stale without new data.
const TICK: Duration = Duration::from_secs(1);
/// A day, in milliseconds.
const DAY: f64 = 86_400_000.0;
/// What a cell with nothing to show reads.
pub(super) const NONE: &str = "—";

/// How far a mark price stands from its index, in basis points:
/// `(mark − index) / index × 10 000`. `None` without a positive index.
pub(super) fn basis_bps(mark: f64, index: f64) -> Option<f64> {
    let bps = (mark - index) / index * 10_000.0;
    (index > 0.0 && bps.is_finite()).then_some(bps)
}

/// A basis as its cell shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Basis {
    pub bps: f64,
    /// `+12.50`, `-3.08`, `0.00`.
    pub text: String,
    pub sign: Sign,
}

impl Basis {
    /// `bps` for display: two decimals, signed, and its sign told from
    /// what shows, so a basis that rounds to zero has none.
    pub fn of(bps: f64) -> Self {
        let figure = format!("{bps:.2}");
        let (text, sign) = if figure.bytes().all(|digit| !matches!(digit, b'1'..=b'9')) {
            ("0.00".to_owned(), Sign::Zero)
        } else if figure.starts_with('-') {
            (figure, Sign::Negative)
        } else {
            (format!("+{figure}"), Sign::Positive)
        };
        Self { bps, text, sign }
    }
}

/// `funding` restated per year, which is what makes an hourly venue's rate
/// comparable with an eight-hour one's: the API-supplied annualized
/// equivalent the Funding Rates' 1Y column reads, written out by its
/// [`Rate::of`]. `None` when the API restates none.
pub(super) fn annualized(funding: &FundingValue) -> Option<Rate> {
    funding
        .equivalents
        .as_ref()?
        .annualized_percent
        .as_ref()
        .map(Rate::of)
}

/// When funding paid every `interval_ms` is next paid after `now` (both
/// Unix milliseconds): the next multiple of the interval from midnight UTC,
/// the schedule venues keep (00:00, 08:00 and 16:00 for eight hours; the
/// top of the hour for one). `None` for an interval that does not divide a
/// day, whose schedule is not known.
pub(super) fn next_funding(interval_ms: f64, now: f64) -> Option<f64> {
    let scheduled = interval_ms.is_finite() && interval_ms >= 1_000.0 && DAY % interval_ms == 0.0;
    (scheduled && now.is_finite()).then(|| ((now / interval_ms).floor() + 1.0) * interval_ms)
}

/// A time left as a countdown shows it: `07:59:05`, to the second above.
pub(super) fn countdown_text(left_ms: f64) -> String {
    // `as` saturates, and makes zero of what is no number.
    let seconds = (left_ms / 1000.0).ceil().max(0.0) as u64;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// A price with its thousands apart, fewer decimals the larger it is.
fn price_text(price: f64) -> String {
    format::grouped(price, format::price_places(price))
}

/// One watched market's row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
    /// The mark, index and last prices; [`NONE`] for one not available.
    pub mark: String,
    pub index: String,
    pub last: String,
    /// The mark's distance from the index; `None` without both.
    pub basis: Option<Basis>,
    /// The current funding and the last settled one, each per year; `None`
    /// while it is not available or the API restates none.
    pub funding: Option<Rate>,
    pub settled: Option<Rate>,
    /// How often funding is paid (`8h`).
    pub interval: String,
    /// The time left to the next funding (`07:59:05`).
    pub countdown: String,
    /// Whether any figure shown is past its exchange's freshness window,
    /// or kept through a failed refresh.
    pub stale: bool,
    /// Why the row shows nothing, when that is known.
    pub note: Option<String>,
}

/// A watched market, with what its row is known by.
#[derive(Clone, PartialEq)]
pub(super) struct Watched {
    key: MarketKey,
    market: Rc<MarketSelection>,
}

/// `markets` as the session watches them, in their order (the table's).
pub(super) fn watched_of(markets: &[MarketSelection]) -> Vec<Watched> {
    markets
        .iter()
        .map(|market| Watched {
            key: market.identity(),
            market: Rc::new(market.clone()),
        })
        .collect()
}

/// The statistics scope's product a market's row reads, for a market that
/// has a basis: a perpetual or a future.
fn product_of(market: &MarketSelection) -> Option<Product> {
    matches!(market.kind, MarketType::Perp | MarketType::Future).then(|| market.kind.product())
}

/// What the widget says above its rows, besides them.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// No exchange serves these statistics.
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

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// Each exchange and product with a watched market, once: what is polled.
type Wanted = Vec<(String, Product)>;

/// A Basis Monitor's session state: what its view shows (its watches live
/// in the effects `new` starts).
pub(crate) struct BasisSession {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// What to say above the rows.
    pub(super) status: Memo<Status>,
    /// The rows, in the table's order, updated while the widget is visible.
    pub(super) rows: Signal<Shared<Vec<Row>>>,
}

impl BasisSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BasisMonitorSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let feeds = signal(Vec::<Feed>::new());
        // Whether any exchange serves these statistics; `None` until the
        // capabilities are known.
        let offered = signal(None::<bool>);
        let watched = computed(move || settings.with(|settings| watched_of(&settings.markets())));
        // Each exchange and product with a watched market, once.
        let wanted = computed(move || {
            let mut wanted = Wanted::new();
            watched.with(|watched| {
                for watched in watched {
                    let Some(product) = product_of(&watched.market) else {
                        continue;
                    };
                    let scope = (watched.market.exchange.trim().to_ascii_lowercase(), product);
                    if !wanted.contains(&scope) {
                        wanted.push(scope);
                    }
                }
            });
            wanted
        });
        follow_exchanges(scope, ferris, found, wanted, feeds, offered);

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
            // Bumped every second while there are rows to count down.
            let tick = signal(0_u64);
            effect(move || {
                tick.get();
                let now = unix_ms();
                // The scopes polled are known once the capabilities are.
                let known = offered.get().is_some();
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
                let next = watched.with(|watched| rows_of(watched, &snaps, known, now));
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

/// Keeps one statistics watch per scope of the exchanges and products
/// whose markets are watched, and `feeds` listing them: what nobody
/// watches is not polled, a scope no longer needed is let go (the shared
/// query keeps its value for a while, so watching it again soon is
/// instant), and a kept scope keeps its watch and its data. `offered` says
/// whether the capabilities offer any such scope at all. Runs under the
/// session, so the watches live as long as it does.
fn follow_exchanges(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    wanted: Memo<Wanted>,
    feeds: Signal<Vec<Feed>>,
    offered: Signal<Option<bool>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Wanted)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = wanted.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same markets' scopes change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, kept)| Rc::ptr_eq(document, &capabilities) && *kept == wanted);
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
            let polled = scopes.into_iter().filter(|scope| {
                wanted.iter().any(|(exchange, product)| {
                    *exchange == scope.exchange && *product == scope.partition.product
                })
            });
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

/// The settlement asset a selection names: its own member, or what follows
/// the colon of its request symbol (`BTC/USDT:USDT`).
fn settlement(market: &MarketSelection) -> Option<&str> {
    market.settle.as_deref().or_else(|| {
        let (_, settled) = market.request_symbol.split_once(':')?;
        settled.split('-').next().filter(|asset| !asset.is_empty())
    })
}

/// `market`'s statistics and the feed they came in.
///
/// A selection the catalog issued is found by its catalog id, which the
/// statistics share. A perpetual without one (the default markets, a
/// selection saved by an old build) is found by its base and quote, and
/// its settlement where both say one; a dated future is not looked for
/// that way, since nothing but its id tells its expiries apart.
fn statistics<'a>(
    snaps: &'a [FeedSnap],
    market: &MarketSelection,
) -> Option<(&'a FeedSnap, &'a StatsMarket)> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let listed = |stats: &StatsMarket| match market.market_id.as_deref() {
        Some(id) => stats.market_id == id,
        None => {
            market.kind == MarketType::Perp
                && stats.product == Product::Perp
                && same(&stats.base, &market.base)
                && same(&stats.quote, &market.quote)
                && match (stats.settle.as_deref(), settlement(market)) {
                    (Some(theirs), Some(mine)) => same(theirs, mine),
                    _ => true,
                }
        }
    };
    snaps
        .iter()
        .filter(|snap| same(&snap.scope.exchange, market.exchange.trim()))
        .filter_map(|snap| {
            let markets = &snap.snapshot.as_ref()?.markets;
            let stats = markets.iter().rev().find(|stats| listed(stats))?;
            Some((snap, stats))
        })
        .next_back()
}

/// A field's value while it can be shown as of `now` (available, or
/// stale), and whether it is stale.
fn shown<'a, T>(
    snap: &FeedSnap,
    field: Option<&'a StatsField<T>>,
    now: f64,
) -> Option<(&'a T, bool)> {
    let field = field?;
    let value = field.value.as_ref()?;
    match snap.effective(Some(field.meta()), now) {
        FieldState::Available => Some((value, false)),
        FieldState::Stale => Some((value, true)),
        _ => None,
    }
}

/// A price field of `found` as a number, while it can be shown, and
/// whether it is stale.
fn price_of(
    found: Option<(&FeedSnap, &StatsMarket)>,
    field: StatsFieldName,
    now: f64,
) -> Option<(f64, bool)> {
    let (snap, stats) = found?;
    let (price, stale) = shown(snap, stats.fields.price(field), now)?;
    let amount = price.amount.as_str().trim().parse::<f64>().ok()?;
    (amount.is_finite() && amount > 0.0).then_some((amount, stale))
}

/// A funding field of `found`, while it can be shown, and whether it is
/// stale.
fn funding_of<'a>(
    found: Option<(&'a FeedSnap, &'a StatsMarket)>,
    field: StatsFieldName,
    now: f64,
) -> Option<(&'a FundingValue, bool)> {
    let (snap, stats) = found?;
    shown(snap, stats.fields.funding(field), now)
}

/// The rows of `watched`, in its order, from what `snaps` hold as of `now`.
/// `known` says the capabilities have been read, so `snaps` are every scope
/// there is for the watched markets.
pub(super) fn rows_of(watched: &[Watched], snaps: &[FeedSnap], known: bool, now: f64) -> Vec<Row> {
    watched
        .iter()
        .map(|watched| row(watched, snaps, known, now))
        .collect()
}

/// `watched`'s row as of `now`.
fn row(watched: &Watched, snaps: &[FeedSnap], known: bool, now: f64) -> Row {
    let market = &watched.market;
    let found = statistics(snaps, market);
    let mark = price_of(found, StatsFieldName::MarkPrice, now);
    let index = price_of(found, StatsFieldName::IndexPrice, now);
    let last = price_of(found, StatsFieldName::LastPrice, now);
    let funding = funding_of(found, StatsFieldName::Funding, now);
    let settled = funding_of(found, StatsFieldName::LastSettledFunding, now);
    let basis = mark
        .zip(index)
        .and_then(|((mark, _), (index, _))| basis_bps(mark, index))
        .map(Basis::of);
    // How often the market pays: the current funding says, else the last
    // settled one.
    let paid = [funding, settled]
        .into_iter()
        .flatten()
        .map(|(funding, _)| funding)
        .find(|funding| funding.payment_interval_ms.is_some());
    let countdown = paid
        .and_then(|funding| funding.payment_interval_ms)
        .and_then(|interval| next_funding(interval, now))
        .map_or_else(|| NONE.to_owned(), |next| countdown_text(next - now));
    let price = |price: Option<(f64, bool)>| {
        price.map_or_else(|| NONE.to_owned(), |(price, _)| price_text(price))
    };
    let stale = [mark, index, last]
        .into_iter()
        .flatten()
        .any(|(_, stale)| stale)
        || [funding, settled]
            .into_iter()
            .flatten()
            .any(|(_, stale)| stale);
    Row {
        key: watched.key.clone(),
        market: market.clone(),
        mark: price(mark),
        index: price(index),
        last: price(last),
        basis,
        funding: funding.and_then(|(funding, _)| annualized(funding)),
        settled: settled.and_then(|(funding, _)| annualized(funding)),
        interval: paid.map_or_else(|| NONE.to_owned(), payment_interval),
        countdown,
        stale,
        note: note(market, snaps, found.is_some(), known),
    }
}

/// Why `market`'s row shows nothing, when that is known: it has no basis
/// (a spot market), its exchange reports no such statistics, their request
/// failed, or they do not list it. `None` while they show (`found`) or may
/// yet arrive.
fn note(market: &MarketSelection, snaps: &[FeedSnap], found: bool, known: bool) -> Option<String> {
    let exchange = exchanges::display_name(&market.exchange);
    let name = format!("{exchange} {}", market.symbol);
    let Some(product) = product_of(market) else {
        return Some(format!(
            "{name} is a {} market: it has no index to hold a mark price against, and no funding.",
            market.kind.as_str()
        ));
    };
    if found || !known {
        return None;
    }
    let feeds: Vec<&FeedSnap> = snaps
        .iter()
        .filter(|snap| {
            snap.scope
                .exchange
                .eq_ignore_ascii_case(market.exchange.trim())
                && snap.scope.partition.product == product
                && !snap.absent()
        })
        .collect();
    if feeds.is_empty() {
        let products = if product == Product::Future {
            "futures"
        } else {
            "perpetuals"
        };
        return Some(format!(
            "{name}: {exchange} reports no mark or index prices for its {products}."
        ));
    }
    let failed = feeds
        .iter()
        .filter(|snap| snap.snapshot.is_none())
        .find_map(|snap| snap.error.as_ref());
    if let Some(error) = failed {
        return Some(format!("{name}: {}", error.message));
    }
    feeds
        .iter()
        .all(|snap| snap.snapshot.is_some())
        .then(|| format!("{name} is not in {exchange}'s statistics."))
}
