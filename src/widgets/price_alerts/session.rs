//! The Price Alerts' session ([`Watcher`]): the prices its alerts read,
//! the alerts on their way to firing, the notifications they post, and the
//! lines its view shows (the widget's data, described in the parent
//! module).
//!
//! What decides is [`Engine`], which knows no signal and no clock: it is
//! told the alerts ([`Engine::sync`]) and each price as it is heard
//! ([`Engine::hear_statistics`], [`Engine::hear_live`]), and answers with
//! what to tell the user. [`Watcher::new`] is the plumbing around it.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    settings::{Alert, AlertSettings, Kind},
    trigger::{Gap, Gauge, Phase, Reading, Track},
};
use crate::{
    data::{
        Prices, SessionScope,
        ferris::{
            Capabilities, Ferris, MarketSelection, MarketStatsScope, MarketType, Product,
            StatsFieldName, StatsSnapshot,
            market_stats::{FieldMeta, FieldState, StatsMarket},
            stats_scopes,
            universe::FeedSnap,
        },
        net::{QueryState, Watch},
        prices::{PriceFeed, PriceKind},
    },
    exchanges, format,
    notify::{Level, Notice, Notifications},
    widgets::common::{Keyed, Shared, market_name},
};

/// Who a notification says it is from.
const ORIGIN: &str = "Price Alerts";
/// How often the lines are made again while the widget shows and a price
/// has changed: a busy market's price is heard several times a second.
const REFRESH: Duration = Duration::from_millis(250);
/// How far a market's live price may be from the last one its statistics
/// said, as a share of that, and still be believed. The live price is
/// asked for by the market's coin, on an exchange that names its
/// instruments its own way: one this far off is another instrument's, and
/// the statistics' price is read instead.
const LIVE_TOLERANCE: f64 = 0.05;
/// What a cell with nothing to show reads.
pub(super) const NONE: &str = "—";

/// An instrument whose price an exchange's own stream says: the exchange,
/// and the instrument as it names it.
pub(super) type Instrument = (String, String);

/// How a line says its alert stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Paused,
    /// No price has been read for it yet.
    Waiting,
    Armed,
    /// Past its level since it was first read: it has not fired.
    Past,
    Triggered,
}

impl State {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Paused => "Paused",
            Self::Waiting => "Waiting",
            Self::Armed => "Armed",
            Self::Past => "Past",
            Self::Triggered => "Triggered",
        }
    }

    /// What it means, for the line's tooltip.
    const fn meaning(self) -> &'static str {
        match self {
            Self::Paused => "Paused: it reads no price.",
            Self::Waiting => "Waiting for its first reading.",
            Self::Armed => "Armed.",
            Self::Past => {
                "Already past its level when it was first read: it is armed once the market comes back."
            }
            Self::Triggered => "Triggered: it is armed again once the market comes back.",
        }
    }
}

/// One alert's line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    /// What tells the line from every other, and from itself before an
    /// edit: its views are made once.
    pub key: Rc<str>,
    pub id: u32,
    pub market: Rc<MarketSelection>,
    /// Its condition as the line writes it: `≥ 62,000`.
    pub short: String,
    /// Its condition as it is said: `above 62,000`.
    pub said: String,
    /// How far its market is from firing it: `+1.24%`.
    pub gap: String,
    /// What its market reads and how the alert stands, in sentences.
    pub reads: String,
    pub state: State,
}

/// A price with its thousands apart and no more decimals than it has:
/// `62,010.5`.
fn figure(price: f64) -> String {
    let text = format::grouped(price, format::price_places(price));
    match text.split_once('.') {
        Some((whole, fraction)) => match fraction.trim_end_matches('0') {
            "" => whole.to_owned(),
            fraction => format!("{whole}.{fraction}"),
        },
        None => text,
    }
}

/// A funding rate in percent, as the Funding Rates writes one.
fn rate(percent: f64) -> String {
    format::funding_rate(&format!("{percent}"))
}

/// How far from firing, as a line shows it.
fn gap_text(gap: Gap) -> String {
    match gap {
        Gap::Price(share) => format::signed_percent(share),
        Gap::Funding(points) if points.abs() < 0.00005 => "0.0000%".to_owned(),
        Gap::Funding(points) => format!("{points:+.4}%"),
    }
}

/// An alert as the engine keeps it: with what its market last read.
#[derive(Debug)]
struct Watched {
    alert: Alert,
    market: Rc<MarketSelection>,
    key: Rc<str>,
    /// The instrument its live price is asked for by, when it reads one.
    live: Option<Instrument>,
    /// The price its market's statistics last said, while they are fresh.
    last: Option<f64>,
    /// Its funding rate, in percent per eight hours, likewise.
    funding: Option<f64>,
}

impl Watched {
    fn of(alert: &Alert) -> Self {
        Self {
            market: Rc::new(alert.market.clone()),
            key: format!(
                "{}|{}|{}",
                alert.id,
                market_name(&alert.market),
                alert.condition.short()
            )
            .into(),
            live: instrument(alert),
            last: None,
            funding: None,
            alert: alert.clone(),
        }
    }
}

/// The instrument `alert` reads a live price of, where an exchange's own
/// stream may say one: a running alert on the price of a perpetual, which
/// such an exchange names by its coin (as the Trade Panel names the
/// instrument of a market sent to it).
fn instrument(alert: &Alert) -> Option<Instrument> {
    let market = &alert.market;
    let read = !alert.paused
        && !alert.condition.kind().is_funding()
        && market.kind == MarketType::Perp
        && market.dex.is_none()
        && !market.base.is_empty();
    read.then(|| (market.exchange.clone(), market.base.clone()))
}

/// The instruments the running `alerts` read live, each once.
pub(super) fn instruments(alerts: &[Alert]) -> Vec<Instrument> {
    let mut wanted: Vec<Instrument> = Vec::new();
    for found in alerts.iter().filter_map(instrument) {
        if !wanted.contains(&found) {
            wanted.push(found);
        }
    }
    wanted
}

/// What `watched`'s market reads now: its live price while there is one
/// to believe, else its statistics'.
fn reading(live: &HashMap<Instrument, f64>, watched: &Watched) -> Reading {
    let live = watched
        .live
        .as_ref()
        .and_then(|instrument| live.get(instrument))
        .copied();
    let price = match (live, watched.last) {
        (Some(live), Some(last)) if (live - last).abs() > last * LIVE_TOLERANCE => Some(last),
        (Some(live), _) => Some(live),
        (None, last) => last,
    };
    Reading {
        price,
        funding: watched.funding,
    }
}

/// What a fired alert tells the user.
fn notice(watched: &Watched, gauge: Gauge, reading: Reading) -> Notice {
    let (market, condition) = (&watched.market, &watched.alert.condition);
    let name = market_name(market);
    let price = reading.price.unwrap_or_default();
    let body = match (condition.kind(), gauge.from) {
        (Kind::FundingAbove | Kind::FundingBelow, _) => format!(
            "{name} funding is {}% per 8h.",
            rate(reading.funding.unwrap_or_default())
        ),
        (kind @ (Kind::Rise | Kind::Fall), Some(from)) if from > 0.0 => {
            let (side, end) = if kind == Kind::Rise {
                ("above", "low")
            } else {
                ("below", "high")
            };
            format!(
                "{name} is at {}, {:.2}% {side} its {end} of the last {} ({}).",
                figure(price),
                (price - from).abs() / from * 100.0,
                condition.span().unwrap_or_default().id(),
                figure(from)
            )
        }
        _ => format!("{name} is at {}.", figure(price)),
    };
    Notice::new(
        Level::Warning,
        format!("{} {}", market.symbol, condition.said()),
    )
    .body(body)
    .origin(ORIGIN)
}

/// The alerts on their way to firing, and what their markets last read.
#[derive(Debug, Default)]
pub(super) struct Engine {
    /// The alerts, in the settings' order.
    watched: Vec<Watched>,
    /// Each running alert that has been read for, by its id.
    tracks: HashMap<u32, Track>,
    /// The live prices heard, by instrument.
    live: HashMap<Instrument, f64>,
}

impl Engine {
    /// Takes the settings' `alerts`: an alert that is as it was keeps
    /// where it had come to, and one that is new, changed or paused starts
    /// over (a paused one when it runs again). True when anything changed.
    pub fn sync(&mut self, alerts: &[Alert]) -> bool {
        let same = self.watched.len() == alerts.len()
            && self
                .watched
                .iter()
                .zip(alerts)
                .all(|(watched, alert)| watched.alert == *alert);
        if same {
            return false;
        }
        let mut previous = std::mem::take(&mut self.watched);
        for alert in alerts {
            let held = previous
                .iter()
                .position(|watched| watched.alert.id == alert.id)
                .map(|at| previous.swap_remove(at));
            let watched = match held {
                Some(watched) if watched.alert == *alert => watched,
                Some(watched) => {
                    let moved = watched.alert.market != alert.market
                        || watched.alert.condition != alert.condition;
                    if moved || alert.paused {
                        self.tracks.remove(&alert.id);
                    }
                    let mut next = Watched::of(alert);
                    if watched.alert.market == alert.market {
                        (next.last, next.funding) = (watched.last, watched.funding);
                    }
                    next
                }
                None => {
                    self.tracks.remove(&alert.id);
                    Watched::of(alert)
                }
            };
            self.watched.push(watched);
        }
        for gone in previous {
            self.tracks.remove(&gone.alert.id);
        }
        let watched = &self.watched;
        self.live.retain(|instrument, _| {
            watched
                .iter()
                .any(|watched| watched.live.as_ref() == Some(instrument))
        });
        true
    }

    /// Takes what the statistics say of each running alert's market now
    /// (`quoted`: its price and its funding rate, each while fresh), and
    /// reads every alert again. Answers with what fired.
    pub fn hear_statistics(
        &mut self,
        quoted: impl Fn(&MarketSelection) -> (Option<f64>, Option<f64>),
        now_ms: f64,
    ) -> Vec<Notice> {
        for watched in &mut self.watched {
            (watched.last, watched.funding) = if watched.alert.paused {
                (None, None)
            } else {
                quoted(&watched.market)
            };
        }
        self.read(None, now_ms)
    }

    /// Takes `instrument`'s live price, or that its stream says none any
    /// more, and reads the alerts on it again. Answers with what fired.
    pub fn hear_live(
        &mut self,
        instrument: &Instrument,
        price: Option<f64>,
        now_ms: f64,
    ) -> Vec<Notice> {
        match price.filter(|price| price.is_finite() && *price > 0.0) {
            Some(price) => self.live.insert(instrument.clone(), price),
            None => self.live.remove(instrument),
        };
        self.read(Some(instrument), now_ms)
    }

    /// Reads the running alerts again (those on `only`, when it names an
    /// instrument), and answers with what the ones that fired tell.
    fn read(&mut self, only: Option<&Instrument>, now_ms: f64) -> Vec<Notice> {
        let mut fired = Vec::new();
        for watched in &self.watched {
            if watched.alert.paused || only.is_some_and(|only| watched.live.as_ref() != Some(only))
            {
                continue;
            }
            let condition = &watched.alert.condition;
            let reading = reading(&self.live, watched);
            let track = self
                .tracks
                .entry(watched.alert.id)
                .or_insert_with(|| Track::new(condition));
            if track.take(condition, reading, now_ms)
                && let Some(gauge) = track.gauge()
            {
                fired.push(notice(watched, gauge, reading));
            }
        }
        fired
    }

    /// The alerts' lines, in the settings' order.
    pub fn rows(&self) -> Vec<Row> {
        self.watched
            .iter()
            .map(|watched| self.row(watched))
            .collect()
    }

    fn row(&self, watched: &Watched) -> Row {
        let (alert, condition) = (&watched.alert, &watched.alert.condition);
        let track = self.tracks.get(&alert.id).filter(|_| !alert.paused);
        let state = match track.map(Track::phase) {
            _ if alert.paused => State::Paused,
            None | Some(Phase::Waiting) => State::Waiting,
            Some(Phase::Armed) => State::Armed,
            Some(Phase::Past) => State::Past,
            Some(Phase::Triggered) => State::Triggered,
        };
        let gauge = track.and_then(Track::gauge);
        let reading = reading(&self.live, watched);
        let reads = match condition.kind() {
            _ if alert.paused => None,
            Kind::FundingAbove | Kind::FundingBelow => reading
                .funding
                .map(|funding| format!("funding is {}% per 8h", rate(funding))),
            kind => reading.price.map(|price| {
                let from = gauge.and_then(|gauge| gauge.from).map(|from| {
                    format!(
                        ", and its {} in the last {} that the alert has run was {}",
                        if kind == Kind::Rise { "low" } else { "high" },
                        condition.span().unwrap_or_default().id(),
                        figure(from)
                    )
                });
                format!("is at {}{}", figure(price), from.unwrap_or_default())
            }),
        };
        let name = market_name(&watched.market);
        Row {
            key: watched.key.clone(),
            id: alert.id,
            market: watched.market.clone(),
            short: condition.short(),
            said: condition.said(),
            gap: gauge.map_or_else(|| NONE.to_owned(), |gauge| gap_text(gauge.gap)),
            reads: match reads {
                Some(reads) => format!("{name} {reads}. {}", state.meaning()),
                None => format!("{name}. {}", state.meaning()),
            },
            state,
        }
    }
}

/// What the alerts ask the statistics for.
#[derive(Clone, Debug, Default, PartialEq)]
struct Wanted {
    /// The exchanges and products of the running alerts' markets.
    markets: Vec<(String, Product)>,
    /// Whether any running alert reads a funding rate.
    funding: bool,
}

impl Wanted {
    fn of(alerts: &[Alert]) -> Self {
        let mut wanted = Self::default();
        for alert in alerts.iter().filter(|alert| !alert.paused) {
            let market = (alert.market.exchange.clone(), alert.market.kind.product());
            if !wanted.markets.contains(&market) {
                wanted.markets.push(market);
            }
            wanted.funding |= alert.condition.kind().is_funding();
        }
        wanted
    }

    /// The fields asked for: a market's last price, its mark for one that
    /// says no last price, and funding only while an alert reads it.
    fn fields(&self) -> Vec<StatsFieldName> {
        let mut fields = vec![StatsFieldName::LastPrice, StatsFieldName::MarkPrice];
        if self.funding {
            fields.insert(0, StatsFieldName::Funding);
        }
        fields
    }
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

/// Keeps one statistics watch per scope of the exchanges and products the
/// running alerts' markets are of, and `feeds` listing them: what no alert
/// reads is not polled, and a kept scope keeps its watch and its data.
/// Runs under the session, so the watches live as long as it does.
fn follow_statistics(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    wanted: Memo<Wanted>,
    feeds: Signal<Vec<Feed>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Wanted)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = wanted.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same markets change nothing.
        let same = followed.borrow().as_ref().is_some_and(|(document, asked)| {
            Rc::ptr_eq(document, &capabilities) && *asked == wanted
        });
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), wanted.clone()));
        untracked(|| {
            let mut products: Vec<Product> = Vec::new();
            for (_, product) in &wanted.markets {
                if !products.contains(product) {
                    products.push(*product);
                }
            }
            let polled = stats_scopes(&capabilities, &products, &wanted.fields())
                .into_iter()
                .filter(|scope| {
                    wanted.markets.iter().any(|(exchange, product)| {
                        *exchange == scope.exchange && *product == scope.partition.product
                    })
                });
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

/// What `snaps` say of `market` as of `now_ms`: its price (the last one
/// traded at, or its mark where the exchange says no last price) and its
/// funding rate in percent per eight hours. Each only while it is fresh: a
/// figure that is stale is not what the market reads now, and no alert
/// fires on it.
pub(super) fn quoted(
    snaps: &[FeedSnap],
    market: &MarketSelection,
    now_ms: f64,
) -> (Option<f64>, Option<f64>) {
    let Some((snap, stats)) = statistics(snaps, market) else {
        return (None, None);
    };
    let fresh = |meta: FieldMeta<'_>| snap.effective(Some(meta), now_ms) == FieldState::Available;
    let price = [StatsFieldName::LastPrice, StatsFieldName::MarkPrice]
        .into_iter()
        .find_map(|name| {
            let field = stats.fields.price(name)?;
            let price = field.value.as_ref().filter(|_| fresh(field.meta()))?;
            price.amount.as_str().parse::<f64>().ok()
        })
        .filter(|price| price.is_finite() && *price > 0.0);
    let funding = stats
        .fields
        .funding
        .as_ref()
        .and_then(|field| field.value.as_ref().filter(|_| fresh(field.meta())))
        .and_then(|funding| funding.equivalents.as_ref()?.eight_hour_percent.as_ref())
        .and_then(|percent| percent.as_str().parse::<f64>().ok())
        .filter(|percent| percent.is_finite());
    (price, funding)
}

/// A Price Alerts widget's session state: what its view shows (its
/// watches and streams live in the effects `new` starts).
pub(crate) struct Watcher {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// The alerts' lines, in the settings' order, updated while the widget
    /// is visible.
    pub(super) rows: Signal<Shared<Vec<Row>>>,
    /// Why some prices cannot be read now, if they cannot.
    pub(super) problem: Memo<Option<String>>,
}

impl Watcher {
    /// A session following `settings`, the session's copy of the tab's,
    /// which tells `center` of each alert that fires (nobody, where there
    /// is no center: a widget rendered on its own).
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        prices: Prices,
        center: Option<Notifications>,
        settings: Signal<AlertSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let engine: Rc<RefCell<Engine>> = Rc::default();
        // A price changed since the lines were made.
        let dirty = Rc::new(Cell::new(false));
        // Counts the changes of the alerts the engine has taken.
        let revision = signal(0_u32);
        let post = move |fired: Vec<Notice>| {
            if let Some(center) = center {
                for notice in fired {
                    center.post(notice);
                }
            }
        };

        let alerts =
            computed(move || settings.with(|settings| Rc::new(settings.alerts().to_vec())));
        let wanted = computed(move || alerts.with(|alerts| Wanted::of(alerts)));
        let feeds = signal(Vec::<Feed>::new());
        follow_statistics(scope, ferris, found, wanted, feeds);

        // The alerts and their markets' statistics, whenever either
        // changes: this is where an alert on a polled price fires, shown or
        // not.
        {
            let (engine, dirty) = (engine.clone(), dirty.clone());
            effect(move || {
                let next = alerts.get();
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
                let now = unix_ms();
                let (changed, fired) = {
                    let mut engine = engine.borrow_mut();
                    let changed = engine.sync(&next);
                    let quoted = |market: &MarketSelection| quoted(&snaps, market, now);
                    (changed, engine.hear_statistics(quoted, now))
                };
                dirty.set(true);
                untracked(|| {
                    if changed {
                        revision.update(|revision| *revision = revision.wrapping_add(1));
                    }
                    post(fired);
                });
            });
        }

        // The live prices, where an exchange's own stream says them: one
        // hold per instrument, kept while a running alert reads it. This is
        // where an alert on a live price fires, shown or not.
        {
            let (engine, dirty) = (engine.clone(), dirty.clone());
            let held: Keyed<Instrument, Option<PriceFeed>> = Keyed::default();
            let live = computed(move || alerts.with(|alerts| instruments(alerts)));
            effect(move || {
                let wanted = live.get();
                untracked(|| {
                    held.follow(
                        wanted
                            .into_iter()
                            .map(|instrument| (instrument.clone(), instrument)),
                        |_, _| true,
                        |instrument| {
                            let (engine, dirty) = (engine.clone(), dirty.clone());
                            let heard = instrument.clone();
                            let hears = move |price: Option<f64>| {
                                let fired = engine.borrow_mut().hear_live(&heard, price, unix_ms());
                                dirty.set(true);
                                post(fired);
                            };
                            let (venue, name) = instrument;
                            scope.run(|| prices.follow(venue, name, PriceKind::Live, hears))
                        },
                    );
                });
            });
        }

        let problem = computed(move || {
            let failed = found.with(|state| match (&state.data, &state.error) {
                (None, Some(error)) => Some(format!("Could not load prices: {}", error.message)),
                _ => None,
            });
            failed.or_else(|| {
                feeds.with(|feeds| {
                    feeds.iter().find_map(|feed| {
                        feed.state.with(|state| {
                            let error = state.error.as_ref()?;
                            // A partition the exchange does not have after
                            // all is no failure.
                            let absent = state.data.is_none() && error.code == "BAD_SYMBOL";
                            (!absent).then(|| {
                                format!(
                                    "Could not refresh {} prices: {}",
                                    exchanges::display_name(&feed.scope.exchange),
                                    error.message
                                )
                            })
                        })
                    })
                })
            })
        });

        let rows = signal(Shared::new(Vec::new()));
        scope.while_visible(move || {
            let refresh = {
                let (engine, dirty) = (engine.clone(), dirty.clone());
                move || {
                    dirty.set(false);
                    let next = engine.borrow().rows();
                    if rows.with_untracked(|rows| *rows.0 != next) {
                        rows.try_set(Shared::new(next));
                    }
                }
            };
            // At once when it shows and when the alerts change.
            {
                let refresh = refresh.clone();
                effect(move || {
                    revision.get();
                    untracked(&refresh);
                });
            }
            // And as prices change, a few times a second at most.
            let dirty = dirty.clone();
            spawn(async move {
                loop {
                    timer(REFRESH).await;
                    if dirty.get() {
                        refresh();
                    }
                }
            });
        });

        Self {
            _discovery: discovery,
            rows,
            problem,
        }
    }
}
