//! The Liquidation Feed's session ([`Liquidations`]): what it watches, as
//! its settings and the capabilities say ([`plan`]), one lease per source
//! of that, the liquidations those brought ([`Kept`]) and what was recorded
//! before them ([`super::recorded`]), and what its view
//! shows of them (the widget's data, described in the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    recorded::{Known, Recording, Scopes, pursue},
    settings::{LiquidationFeedSettings, Window},
};
use crate::{
    data::{
        SessionScope,
        ferris::{
            AmountUnit, Began, Capabilities, Ferris, Forced, LiquidationFeed, LiquidationRow,
            LiquidationSource, MarketKey, MarketSelection, PositionSide, PriceKind, Side,
        },
        markets::{Finder, Found, MarketId},
        net::QueryState,
    },
    exchanges,
    widgets::common::{Keyed, Shared, market_name},
};

/// The liquidations the list shows, at most.
pub(super) const MAX_SHOWN: usize = 200;
/// The liquidations a session keeps, at most: the oldest go first, and the
/// totals of a window that reaches further back than the oldest kept say
/// since when they are.
pub(super) const MAX_KEPT: usize = 20_000;
/// The markets a feed gives a subscription of their own, at most: a
/// connection to the backend allows 200 between every widget of the app,
/// and a market of an exchange without one stream for all of them takes
/// one. The markets past it, in the settings' order, are not watched, and
/// the feed says so.
pub(super) const MAX_TOPICS: usize = 25;
/// How often the totals are made again while shown with nothing new: what
/// leaves the window leaves them.
const TICK: Duration = Duration::from_secs(1);

/// The position a liquidation closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closed {
    /// A long, sold by force.
    Long,
    /// A short, bought back by force.
    Short,
}

impl Closed {
    /// What a forced order on `side` closed: a sell closes a long, a buy a
    /// short.
    pub const fn of(side: Side) -> Self {
        match side {
            Side::Sell => Self::Long,
            Side::Buy => Self::Short,
        }
    }
}

/// One of the session's leases: where rows come from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum LeaseKey {
    /// One market's `liquidations` topic.
    Channel(MarketKey),
    /// An exchange's one topic of every market's liquidations.
    Exchange(Rc<str>),
}

/// Which rows of a lease a line counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Filter {
    /// Every one: the lease is the line's own.
    All,
    /// One market's among an exchange's: by its catalog id where the
    /// selection has one, else by the venue's own id of it.
    Market {
        id: Option<Rc<str>>,
        native: Rc<str>,
    },
}

impl Filter {
    /// The rows of `market` among its exchange's.
    fn of(market: &MarketSelection) -> Self {
        Self::Market {
            id: market.market_id.as_deref().map(Rc::from),
            native: market
                .exchange_market_id
                .as_deref()
                .unwrap_or(&market.exchange_symbol)
                .into(),
        }
    }

    /// Whether it counts a row of the market the catalog knows as
    /// `market_id` and its venue as `native`.
    pub(super) fn admits(&self, market_id: Option<&str>, native: &str) -> bool {
        match self {
            Self::All => true,
            Self::Market { id: Some(id), .. } => market_id == Some(&**id),
            Self::Market {
                id: None,
                native: own,
            } => own.eq_ignore_ascii_case(native),
        }
    }
}

/// What a line of the totals is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Watched {
    Market(Rc<MarketSelection>),
    /// Every market of an exchange, by its id.
    Exchange(Rc<str>),
}

impl Watched {
    /// `Bybit BTC/USDT PERP USDT-M`, `Binance (all markets)`.
    pub fn name(&self) -> String {
        match self {
            Self::Market(market) => market_name(market),
            Self::Exchange(exchange) => {
                format!("{} (all markets)", exchanges::display_name(exchange))
            }
        }
    }
}

/// What tells two lines apart.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum LineKey {
    Market(MarketKey),
    Exchange(Rc<str>),
}

/// One thing the settings watch: a market, or an exchange whole.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub key: LineKey,
    pub watched: Watched,
    /// The lease its rows come from; `None` when it has none (its exchange
    /// publishes no liquidations, or it is past [`MAX_TOPICS`]).
    pub(super) lease: Option<LeaseKey>,
    pub(super) filter: Filter,
}

/// What a lease is of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Lease {
    /// The exchange id, lower case.
    exchange: Rc<str>,
    /// The market, for a market's own lease.
    market: Option<Rc<MarketSelection>>,
    /// Its exchange is recorded: what was before the lease can be asked for.
    recorded: bool,
}

/// How an exchange's liquidations reach the feed, for what it says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Note {
    /// The exchange's name.
    pub exchange: String,
    /// It publishes none (what is watched of it stays empty).
    pub silent: bool,
    /// Its channel does not carry every liquidation.
    pub partial: bool,
    /// What the backend says of the source and its limits, or of why
    /// there is none.
    pub text: String,
}

/// What a feed watches, and how: its settings read against the
/// capabilities ([`plan`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Plan {
    /// The totals' lines: the exchanges watched whole, then the markets,
    /// each in the settings' order.
    pub lines: Vec<Line>,
    /// The leases to hold, each once.
    pub leases: Vec<(LeaseKey, Lease)>,
    /// One per exchange watched, in the lines' order.
    pub notes: Vec<Note>,
    /// The markets that need a subscription of their own.
    pub topics: usize,
    /// How many of them are past [`MAX_TOPICS`], and not watched.
    pub unwatched: usize,
    /// The server records some exchange's liquidations.
    pub records: bool,
}

/// What watching `markets` and `exchanges` (whole) comes to under
/// `capabilities`: one source per exchange.
///
/// - An exchange is watched whole only where its channel is one stream of
///   every market's (Binance): one lease, whatever is watched of it.
/// - A market of such an exchange is read from that stream, by its id.
/// - A market of an exchange whose channel is per market (Bybit, Extended,
///   Lighter) has its own topic. Its trades are not read, though Lighter's
///   and Extended's carry the same prints marked: one source, so nothing
///   shows twice whichever channel's frame comes first.
/// - A market of an exchange that publishes none (Hyperliquid; Phoenix,
///   whose live trades are never marked), or of one the capabilities say
///   nothing of, has no lease, and its note says why where the backend
///   does.
///
/// The markets that take a subscription each are held to [`MAX_TOPICS`].
pub(super) fn plan(
    capabilities: &Capabilities,
    markets: &[MarketSelection],
    whole: &[String],
) -> Plan {
    let mut exchanges_known = capabilities.exchanges.iter();
    let mut plan = Plan {
        records: exchanges_known.any(|known| capabilities.records_liquidations(&known.exchange)),
        ..Plan::default()
    };
    let note = |plan: &mut Plan, exchange: &str, source: &LiquidationSource| {
        let name = exchanges::display_name(exchange).to_owned();
        if plan.notes.iter().any(|note| note.exchange == name) {
            return;
        }
        let (silent, partial, text) = match source {
            LiquidationSource::Channel { partial, note, .. } => {
                (false, *partial, note.clone().unwrap_or_default())
            }
            LiquidationSource::None(why) => (true, false, why.clone().unwrap_or_default()),
        };
        plan.notes.push(Note {
            exchange: name,
            silent,
            partial,
            text,
        });
    };
    let lease = |plan: &mut Plan, key: &LeaseKey, lease: Lease| {
        if !plan.leases.iter().any(|(held, _)| held == key) {
            plan.leases.push((key.clone(), lease));
        }
    };
    for exchange in whole {
        let id: Rc<str> = exchange.trim().to_ascii_lowercase().into();
        let source = capabilities.liquidations(&id, None);
        // Offered only where one stream carries every market's.
        let LiquidationSource::Channel {
            every_market: true, ..
        } = source
        else {
            continue;
        };
        let key = LeaseKey::Exchange(id.clone());
        if plan
            .lines
            .iter()
            .any(|line| line.lease.as_ref() == Some(&key))
        {
            continue;
        }
        note(&mut plan, &id, &source);
        let held = Lease {
            exchange: id.clone(),
            market: None,
            recorded: capabilities.records_liquidations(&id),
        };
        lease(&mut plan, &key, held);
        plan.lines.push(Line {
            key: LineKey::Exchange(id.clone()),
            watched: Watched::Exchange(id),
            lease: Some(key),
            filter: Filter::All,
        });
    }
    for market in markets {
        let id: Rc<str> = market.exchange.trim().to_ascii_lowercase().into();
        let source = capabilities.liquidations(&id, Some(market.kind.product()));
        note(&mut plan, &id, &source);
        let identity = market.identity();
        let market = Rc::new(market.clone());
        let (key, filter) = match &source {
            LiquidationSource::Channel {
                every_market: true, ..
            } => (Some(LeaseKey::Exchange(id.clone())), Filter::of(&market)),
            LiquidationSource::Channel { .. } => {
                (Some(LeaseKey::Channel(identity.clone())), Filter::All)
            }
            LiquidationSource::None(_) => (None, Filter::All),
        };
        // A subscription of its own, while there is room for one.
        let key = match key {
            Some(key @ LeaseKey::Channel(_)) => {
                plan.topics += 1;
                if plan.topics > MAX_TOPICS {
                    plan.unwatched += 1;
                    None
                } else {
                    Some(key)
                }
            }
            other => other,
        };
        if let Some(key) = &key {
            let held = Lease {
                exchange: id.clone(),
                market: (!matches!(key, LeaseKey::Exchange(_))).then(|| market.clone()),
                recorded: capabilities.records_liquidations(&id),
            };
            lease(&mut plan, key, held);
        }
        plan.lines.push(Line {
            key: LineKey::Market(identity),
            watched: Watched::Market(market),
            lease: key,
            filter,
        });
    }
    plan
}

/// One liquidation, and where it is from.
#[derive(Clone, Debug)]
pub(super) struct Event {
    /// Its lease's slot in the session and its row's number there: what
    /// keys its row (two leases' rows never share a key). One that only the
    /// recording has brought is numbered from [`Kept::RECORDED`] on.
    pub(super) slot: u64,
    pub(super) sequence: u64,
    /// The exchange id.
    pub exchange: Rc<str>,
    /// The market's pair (`BTC/USDT`), or its venue's id of it where the
    /// backend's catalog does not hold it yet.
    pub pair: Rc<str>,
    /// Its whole name, for assistive tech and its tooltip.
    pub name: Rc<str>,
    /// What the catalog and the venue know its market as.
    pub(super) market_id: Option<Rc<str>>,
    pub(super) native: Rc<str>,
    /// Its market, where its lease is that market's own.
    pub(super) market: Option<Rc<MarketSelection>>,
    pub kind: Forced,
    /// The side of the forced order.
    pub(super) side: Side,
    /// The position it closed; `None` for a deleverage, which closes no
    /// one side.
    pub closed: Option<Closed>,
    /// Its price, where its venue gives one.
    pub price: Option<f64>,
    /// The price is the bankruptcy price of the position closed, not what
    /// anything traded at (Bybit).
    pub bankruptcy: bool,
    pub amount: f64,
    /// What the amount counts when that is not the base asset
    /// (`contracts`), or is not known.
    pub unit: Option<&'static str>,
    /// What it was worth, in its market's quote currency, where its row
    /// says: never worked out here.
    pub value: Option<f64>,
    /// When it happened, in Unix milliseconds.
    pub at: f64,
}

impl Event {
    pub fn key(&self) -> (u64, u64) {
        (self.slot, self.sequence)
    }

    /// When it happened, in Unix milliseconds.
    pub fn at(&self) -> f64 {
        self.at
    }

    /// Its market (tracked): the one its lease is of, or what `finder` finds
    /// by its catalog id, or else by its venue's id.
    pub fn sent(&self, finder: &Finder) -> Option<Found> {
        match (&self.market, &self.market_id) {
            (Some(market), _) => Some(Found::Known(market.clone())),
            (None, Some(id)) => finder.listed(&self.exchange, id),
            (None, None) => finder.held(&self.exchange, &self.native),
        }
    }

    /// Whether `other`, of the same time, is the same liquidation told by
    /// the lease's other source.
    fn is_told_by(&self, other: &Self) -> bool {
        self.slot == other.slot
            && self.native.eq_ignore_ascii_case(&other.native)
            && (self.side, self.kind) == (other.side, other.kind)
            && (self.price, self.amount) == (other.price, other.amount)
    }

    /// Whether it is worth `min` or more. One with no worth published is
    /// not known to be, and shows only when every size does.
    fn reaches(&self, min: f64) -> bool {
        match self.value {
            Some(value) => value >= min,
            None => min <= 0.0,
        }
    }
}

impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

/// What names an event's market: the market of a lease of its own, shared
/// by its events.
#[derive(Clone)]
pub(super) struct Named {
    pair: Rc<str>,
    name: Rc<str>,
    market_id: Option<Rc<str>>,
    native: Rc<str>,
    market: Rc<MarketSelection>,
}

impl Named {
    pub(super) fn of(market: &Rc<MarketSelection>) -> Self {
        Self {
            pair: market.symbol.as_str().into(),
            name: market_name(market).into(),
            market_id: market.market_id.as_deref().map(Rc::from),
            native: market
                .exchange_market_id
                .as_deref()
                .unwrap_or(&market.exchange_symbol)
                .into(),
            market: market.clone(),
        }
    }
}

impl Event {
    /// The liquidation a channel row is, the `row.sequence`th of the lease
    /// in `slot` on `exchange`: `named`'s for a market's own lease, else
    /// the market the row names. Nothing is worked out: its price and its
    /// worth are the row's or none.
    pub(super) fn of_row(
        slot: u64,
        exchange: &Rc<str>,
        named: Option<&Named>,
        row: &LiquidationRow,
    ) -> Self {
        let found = &row.liquidation;
        let (pair, name, market_id, native) = match named {
            Some(named) => (
                named.pair.clone(),
                named.name.clone(),
                named.market_id.clone(),
                named.native.clone(),
            ),
            None => {
                let pair: Rc<str> = found
                    .symbol
                    .as_deref()
                    .unwrap_or(&found.exchange_market_id)
                    .into();
                let name = format!("{} {pair}", exchanges::display_name(exchange));
                (
                    pair,
                    name.into(),
                    found.market_id.as_deref().map(Rc::from),
                    found.exchange_market_id.as_str().into(),
                )
            }
        };
        let closed = match (found.kind, found.position) {
            (Forced::Deleverage, _) => None,
            (_, Some(PositionSide::Long)) => Some(Closed::Long),
            (_, Some(PositionSide::Short)) => Some(Closed::Short),
            (Forced::Liquidation, None) => Some(Closed::of(found.side)),
        };
        Self {
            slot,
            sequence: row.sequence,
            exchange: exchange.clone(),
            pair,
            name,
            market_id,
            native,
            market: named.map(|named| named.market.clone()),
            kind: found.kind,
            side: found.side,
            closed,
            price: found.price,
            bankruptcy: found.price_kind == PriceKind::Bankruptcy,
            amount: found.amount,
            unit: match found.unit {
                AmountUnit::Base => None,
                AmountUnit::Contracts => Some("contracts"),
                AmountUnit::Quote => Some("quote"),
                AmountUnit::Unknown => Some("unknown unit"),
            },
            value: found.notional,
            at: found.timestamp,
        }
    }
}

/// How many liquidations, and what they are worth together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sum {
    pub value: f64,
    pub count: u32,
}

impl Sum {
    fn add(&mut self, value: f64) {
        self.value += value;
        self.count += 1;
    }
}

/// One line's totals over the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LineTotal {
    pub key: LineKey,
    pub watched: Watched,
    pub longs: Sum,
    pub shorts: Sum,
}

/// The totals over the window: each line's, in the plan's order, and
/// everything watched together (a liquidation two lines count, an
/// exchange's and one of its markets', is in them once).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Totals {
    pub lines: Vec<LineTotal>,
    pub longs: Sum,
    pub shorts: Sum,
    /// The liquidations of the window, of the minimum size or with no
    /// size known, that are in no total: those with no worth published,
    /// which is not worked out for them.
    pub unvalued: u32,
    /// The deleverages of the window, which close no one side and are in
    /// neither side's total.
    pub deleverages: u32,
}

impl Totals {
    /// Everything watched: the total of the positions `closed` names.
    pub fn of(&self, closed: Closed) -> Sum {
        match closed {
            Closed::Long => self.longs,
            Closed::Short => self.shorts,
        }
    }
}

/// How the feeds stand.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Status {
    /// The capabilities have not answered, or some lease has had no frame
    /// yet.
    pub loading: bool,
    /// What is watched whose topic the server ended or refused.
    pub failed: Vec<String>,
    /// The liquidations kept, of whatever size.
    pub kept: usize,
    /// The last day of some lease is still on its way.
    pub recalling: bool,
    /// The exchanges whose last day did not load yet; it is asked for again.
    pub unrecalled: Vec<String>,
    /// The exchanges whose recording was interrupted.
    pub interrupted: Vec<String>,
    /// The exchanges that are recorded, and since when (Unix ms) where that
    /// is known.
    pub recorded: Vec<(String, Option<f64>)>,
    /// Since when (Unix ms) the totals count an exchange, where that is
    /// after their window began.
    pub since: Vec<(String, f64)>,
    /// The same of all of them, where the oldest went for want of room.
    pub cut: Option<f64>,
}

/// A line as the totals read it: the slot of its lease, when it has one.
pub(super) type Counted = (Option<u64>, Line);

/// The liquidations a session keeps, oldest first: every one its leases
/// brought in the longest window, of whatever size (so a change of the
/// minimum size or of the window needs nothing fetched again).
///
/// They come from two sources, the live rows and the recorded ones, which
/// tell of the same liquidations wherever both reach. One is told by its
/// market, time, side, price and amount; two alike of one source are two.
/// So of each there are as many as the source that has the most.
#[derive(Default)]
pub(super) struct Kept {
    events: Vec<Event>,
    /// When the newest of those let go for want of room happened (Unix ms),
    /// 0 while none was.
    cut: f64,
}

impl Kept {
    /// The number recorded rows are counted from, which no live one reaches.
    pub const RECORDED: u64 = 1 << 63;

    /// Keeps the live row `event`, in time order, unless it happened before
    /// the longest window as of `now`. One the recording told of already
    /// takes its place.
    pub fn insert(&mut self, event: Event, now: f64) {
        if event.at < now - Window::LONGEST.millis() {
            return;
        }
        let from = self.events.partition_point(|kept| kept.at < event.at);
        let same = self.events[from..].partition_point(|kept| kept.at <= event.at);
        let mut told = self.events[from..from + same].iter_mut();
        let told = told.find(|kept| kept.sequence >= Self::RECORDED && kept.is_told_by(&event));
        if let Some(told) = told {
            *told = event;
            return;
        }
        self.events.insert(from + same, event);
        self.cap();
    }

    /// Keeps the recorded `rows`, oldest first, but those that are here
    /// already and those from before the longest window as of `now`.
    pub fn take(&mut self, rows: impl Iterator<Item = Event>, now: f64) {
        let oldest = now - Window::LONGEST.millis();
        let mut rows = rows.filter(|row| row.at >= oldest).peekable();
        if rows.peek().is_none() {
            return;
        }
        let mut merged = Vec::with_capacity(self.events.len());
        let mut kept = std::mem::take(&mut self.events).into_iter().peekable();
        // Whether each of those kept of one time answers for a row.
        let mut answers: Vec<bool> = Vec::new();
        loop {
            let time = match (kept.peek(), rows.peek()) {
                (Some(kept), Some(row)) => kept.at.min(row.at),
                (Some(kept), None) => kept.at,
                (None, Some(row)) => row.at,
                (None, None) => break,
            };
            let first = merged.len();
            while let Some(event) = kept.next_if(|event| event.at <= time) {
                merged.push(event);
            }
            answers.clear();
            answers.resize(merged.len() - first, false);
            while let Some(row) = rows.next_if(|row| row.at <= time) {
                let told = merged[first..].iter().zip(&mut answers);
                let told = told
                    .filter(|(event, answers)| !**answers && event.is_told_by(&row))
                    .map(|(_, answers)| answers)
                    .next();
                match told {
                    Some(answers) => *answers = true,
                    None => merged.push(row),
                }
            }
        }
        self.events = merged;
        self.cap();
    }

    fn contains(&self, key: (u64, u64)) -> bool {
        self.events.iter().any(|event| event.key() == key)
    }

    /// Lets go of what happened before the longest window.
    pub fn prune(&mut self, now: f64) {
        let oldest = now - Window::LONGEST.millis();
        let stale = self.events.partition_point(|event| event.at < oldest);
        self.events.drain(..stale);
    }

    /// Lets go of what no line counts any more: the liquidations of a
    /// lease that is gone, or of a market of an exchange's stream that is
    /// no longer watched.
    pub fn keep_counted(&mut self, lines: &[Counted]) {
        self.events.retain(|event| counted(lines, event));
    }

    /// The time since which all are here, where the oldest went for want of
    /// room; 0 where none did.
    pub fn cut(&self) -> f64 {
        self.cut
    }

    /// How many are kept.
    pub fn count(&self) -> usize {
        self.events.len()
    }

    /// The newest [`MAX_SHOWN`] worth `min` or more, newest first.
    pub fn shown(&self, min: f64) -> Vec<Event> {
        self.events
            .iter()
            .rev()
            .filter(|event| event.reaches(min))
            .take(MAX_SHOWN)
            .cloned()
            .collect()
    }

    /// The totals of `lines`: the liquidations worth `min` or more that
    /// happened at `since` or later. One with no worth published is in no
    /// total, and a deleverage in neither side's: both are counted apart.
    pub fn totals(&self, lines: &[Counted], min: f64, since: f64) -> Totals {
        let mut totals = Totals {
            lines: lines
                .iter()
                .map(|(_, line)| LineTotal {
                    key: line.key.clone(),
                    watched: line.watched.clone(),
                    longs: Sum::default(),
                    shorts: Sum::default(),
                })
                .collect(),
            ..Totals::default()
        };
        let first = self.events.partition_point(|event| event.at < since);
        for event in &self.events[first..] {
            if !event.reaches(min) {
                continue;
            }
            let Some(value) = event.value else {
                totals.unvalued += 1;
                continue;
            };
            let Some(closed) = event.closed else {
                totals.deleverages += 1;
                continue;
            };
            let mut any = false;
            for ((slot, line), total) in lines.iter().zip(&mut totals.lines) {
                if *slot != Some(event.slot)
                    || !line
                        .filter
                        .admits(event.market_id.as_deref(), &event.native)
                {
                    continue;
                }
                any = true;
                match closed {
                    Closed::Long => total.longs.add(value),
                    Closed::Short => total.shorts.add(value),
                }
            }
            if any {
                match closed {
                    Closed::Long => totals.longs.add(value),
                    Closed::Short => totals.shorts.add(value),
                }
            }
        }
        totals
    }

    /// Lets go of the oldest beyond [`MAX_KEPT`].
    fn cap(&mut self) {
        let over = self.events.len().saturating_sub(MAX_KEPT);
        if let Some(last) = self.events.drain(..over).next_back() {
            self.cut = self.cut.max(last.at);
        }
    }
}

/// Whether some line of `lines` counts `event`.
fn counted(lines: &[Counted], event: &Event) -> bool {
    lines.iter().any(|(slot, line)| {
        *slot == Some(event.slot)
            && line
                .filter
                .admits(event.market_id.as_deref(), &event.native)
    })
}

/// One lease the session holds.
pub(super) struct Source {
    slot: u64,
    pub(super) exchange: Rc<str>,
    /// Its market's names, for a market's own lease.
    market: Option<Named>,
    /// What the feed's status calls it.
    name: String,
    /// Its lease, held from just after it is made: the lease's `on_change`
    /// reads this source, which is made first.
    stream: RefCell<Option<LiquidationFeed>>,
    /// The number of the first of its rows not read yet.
    next: Cell<u64>,
    /// Which of its rows are kept: the filters of the lines that count
    /// them.
    pub(super) filters: RefCell<Vec<Filter>>,
    /// What it asks of the rows from before it began, and while it was cut.
    pub(super) recording: Recording,
}

impl Source {
    /// The liquidation a channel row is, as this lease's.
    pub(super) fn event_of_row(&self, row: &LiquidationRow) -> Event {
        Event::of_row(self.slot, &self.exchange, self.market.as_ref(), row)
    }

    /// Keeps the liquidations among the rows its lease brought since the
    /// last read that some line counts; with `again`, among every row it
    /// still holds, for what the lines newly count (what is kept already
    /// is not kept twice).
    fn read(&self, kept: &RefCell<Kept>, again: bool) {
        let feed = self.stream.borrow();
        let Some(feed) = feed.as_ref() else {
            return;
        };
        let from = if again { 0 } else { self.next.get() };
        let now = unix_ms();
        let filters = self.filters.borrow();
        let mut kept = kept.borrow_mut();
        let mut next = self.next.get();
        let mut keep = |sequence: u64, event: Option<Event>| {
            next = next.max(sequence + 1);
            if let Some(event) = event
                && !(again && kept.contains(event.key()))
            {
                kept.insert(event, now);
            }
        };
        feed.with_rows(|rows| {
            for row in rows.iter().filter(|row| row.sequence >= from) {
                let found = &row.liquidation;
                let wanted = filters.iter().any(|filter| {
                    filter.admits(found.market_id.as_deref(), &found.exchange_market_id)
                });
                keep(row.sequence, wanted.then(|| self.event_of_row(row)));
            }
        });
        self.next.set(next);
    }

    /// How often its stream began.
    pub(super) fn began(&self) -> Began {
        let stream = self.stream.borrow();
        stream
            .as_ref()
            .map_or_else(Began::default, LiquidationFeed::began)
    }

    pub(super) fn loading(&self) -> bool {
        self.stream
            .borrow()
            .as_ref()
            .is_some_and(LiquidationFeed::loading)
    }

    fn failed(&self) -> bool {
        self.stream
            .borrow()
            .as_ref()
            .is_some_and(LiquidationFeed::failed)
    }
}

/// A feed's session state: what its view shows (its leases, the
/// liquidations kept and its settings live in the effects `new` starts).
pub(crate) struct Liquidations {
    /// What the feed watches and how; `None` until the capabilities have
    /// answered: nothing is watched before they say what there is.
    pub(super) plan: Signal<Option<Shared<Plan>>>,
    /// The exchanges that can be watched whole, by id, in the
    /// capabilities' order: those with one stream of every market's.
    pub(super) offered: Memo<Vec<String>>,
    /// The liquidations the list shows, newest first, updated while the
    /// widget is visible.
    pub(super) rows: Signal<Shared<Vec<Event>>>,
    /// The totals over the window, updated while the widget is visible.
    pub(super) totals: Signal<Totals>,
    /// How the feeds stand, updated while the widget is visible.
    pub(super) status: Signal<Status>,
    /// Finds the market of a liquidation of an exchange's stream, to send
    /// it to the link color.
    pub(super) finder: Finder,
}

impl Liquidations {
    /// A feed following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        finder: Finder,
        settings: Signal<LiquidationFeedSettings>,
    ) -> Self {
        let rows = signal(Shared::new(Vec::new()));
        let totals = signal(Totals::default());
        let status = signal(Status {
            loading: true,
            ..Status::default()
        });
        let plan = signal(None::<Shared<Plan>>);
        let watched: Rc<Keyed<LeaseKey, Rc<Source>>> = Rc::default();
        let kept: Rc<RefCell<Kept>> = Rc::default();
        // Rows arrived (or the settings changed) since the view's rows and
        // totals were made.
        let dirty = Rc::new(Cell::new(true));
        // Bumped when `dirty` is set, so the visible view schedules a frame.
        let wake = signal(0_u64);
        let mark: Rc<dyn Fn()> = {
            let (dirty, wakes) = (dirty.clone(), Cell::new(0_u64));
            Rc::new(move || {
                if !dirty.replace(true) {
                    wakes.set(wakes.get().wrapping_add(1));
                    wake.try_set(wakes.get());
                }
            })
        };

        // The leases follow what the settings watch, as the capabilities
        // say each exchange's liquidations are read.
        let discovery = scope.run(|| ferris.watch_capabilities());
        let found = discovery.state();
        let capabilities =
            computed(move || found.with(|state: &QueryState<Capabilities>| state.data.clone()));
        let offered = computed(move || {
            capabilities.with(|capabilities| {
                let Some(capabilities) = capabilities else {
                    return Vec::new();
                };
                let exchanges = capabilities.exchanges.iter();
                exchanges
                    .filter(|exchange| {
                        matches!(
                            capabilities.liquidations(&exchange.exchange, None),
                            LiquidationSource::Channel {
                                every_market: true,
                                ..
                            }
                        )
                    })
                    .map(|exchange| exchange.exchange.trim().to_ascii_lowercase())
                    .collect()
            })
        });
        let markets = computed(move || settings.with(LiquidationFeedSettings::markets));
        let whole = computed(move || settings.with(LiquidationFeedSettings::exchanges));
        let filter =
            computed(move || settings.with(|settings| (settings.min_size(), settings.window())));
        {
            let (watched, kept, mark) = (watched.clone(), kept.clone(), mark.clone());
            let next_slot = Cell::new(0_u64);
            // Held so the capabilities stay watched, and refreshed, for as
            // long as the session lives.
            let _discovery = discovery;
            effect(move || {
                let _held = &_discovery;
                let Some(capabilities) = capabilities.get() else {
                    return;
                };
                let next = markets
                    .with(|markets| whole.with(|whole| self::plan(&capabilities, markets, whole)));
                if plan.with_untracked(|held| held.as_ref().is_some_and(|held| *held.0 == next)) {
                    return;
                }
                untracked(|| follow(&ferris, &watched, &next, &kept, &mark, &next_slot));
                plan.set(Some(Shared::new(next)));
                mark();
            });
        }
        // What was before a lease is asked for once its markets' ids are
        // known: they are the recording's names for them.
        {
            let (watched, kept, mark) = (watched.clone(), kept.clone(), mark.clone());
            let finder = finder.clone();
            effect(move || {
                let Some(plan) = plan.get() else {
                    return;
                };
                watched.with(|held| {
                    for (key, source) in held {
                        let mut leases = plan.0.leases.iter();
                        let lease = leases.find_map(|(of, lease)| (of == key).then_some(lease));
                        let filters = source.filters.borrow().clone();
                        let scopes = lease.map_or(Scopes::None, |lease| {
                            scopes(lease, &filters, |market| finder.market_id(market))
                        });
                        untracked(|| {
                            source.recording.ask_for(scopes);
                            pursue(source, &kept, &mark);
                        });
                    }
                });
                mark();
            });
        }
        {
            let mark = mark.clone();
            effect(move || {
                filter.get();
                mark();
            });
        }

        scope.while_visible(move || {
            let refresh: Rc<dyn Fn()> = {
                let (watched, kept, dirty) = (watched.clone(), kept.clone(), dirty.clone());
                Rc::new(move || {
                    dirty.set(false);
                    let now = unix_ms();
                    let (min, window) = filter.get_untracked();
                    let min = f64::from(min);
                    let planned = plan.get_untracked();
                    let (next_rows, next_totals, next_status) = watched.with(|held| {
                        let mut kept = kept.borrow_mut();
                        kept.prune(now);
                        let sources = held.iter().map(|(_, source)| source);
                        let from = now - window.millis();
                        let recorded = sources
                            .clone()
                            .filter(|source| source.recording.asks())
                            .map(|source| (&*source.exchange, source.recording.known()));
                        let next_status = Status {
                            loading: planned.is_none()
                                || sources.clone().any(|source| source.loading()),
                            failed: sources
                                .filter(|source| source.failed())
                                .map(|source| source.name.clone())
                                .collect(),
                            kept: kept.count(),
                            cut: Some(kept.cut()).filter(|cut| *cut > from),
                            ..recalled(recorded, from)
                        };
                        let lines = planned
                            .as_ref()
                            .map_or_else(Vec::new, |plan| counted_lines(&plan.0, held));
                        let next_totals = kept.totals(&lines, min, from);
                        (kept.shown(min), next_totals, next_status)
                    });
                    // Only what changed: a second with no liquidation sets
                    // nothing.
                    batch(|| {
                        if rows.with_untracked(|rows| *rows.0 != next_rows) {
                            rows.try_set(Shared::new(next_rows));
                        }
                        if totals.with_untracked(|totals| *totals != next_totals) {
                            totals.try_set(next_totals);
                        }
                        if status.with_untracked(|status| *status != next_status) {
                            status.try_set(next_status);
                        }
                    });
                })
            };
            refresh();
            {
                let (dirty, refresh) = (dirty.clone(), refresh.clone());
                effect(move || {
                    wake.get();
                    if dirty.get() {
                        let refresh = refresh.clone();
                        spawn(async move {
                            next_frame().await;
                            refresh();
                        });
                    }
                });
            }
            spawn(async move {
                loop {
                    timer(TICK).await;
                    refresh();
                }
            });
        });

        Self {
            plan,
            offered,
            rows,
            totals,
            status,
            finder,
        }
    }
}

/// What `lease`, whose rows `filters` count, asks of the recording, `id`
/// giving the catalog's id of a market that carries none.
pub(super) fn scopes(
    lease: &Lease,
    filters: &[Filter],
    id: impl FnOnce(&MarketSelection) -> MarketId,
) -> Scopes {
    if !lease.recorded {
        return Scopes::None;
    }
    if let Some(market) = &lease.market {
        let id = match &market.market_id {
            Some(id) => MarketId::Known(id.clone()),
            None => id(market),
        };
        return match id {
            MarketId::Known(id) => Scopes::Of(vec![Some(id.into())]),
            MarketId::Awaited | MarketId::Failed => Scopes::Awaited,
            MarketId::Unlisted => Scopes::None,
        };
    }
    // The markets watched, where that is all and each has its id.
    let ids = filters.iter().map(|filter| match filter {
        Filter::Market { id, .. } => id.clone(),
        Filter::All => None,
    });
    let ids: Option<Vec<Rc<str>>> = ids.collect();
    Scopes::Of(ids.map_or_else(|| vec![None], |ids| ids.into_iter().map(Some).collect()))
}

/// What the status says of the recorded pasts of `leases`, each with its
/// exchange, the totals reaching back to `from`: each exchange once, since
/// the latest any of its leases is whole.
pub(super) fn recalled<'a>(leases: impl Iterator<Item = (&'a str, Known)>, from: f64) -> Status {
    fn once(names: &mut Vec<String>, name: &str) {
        if !names.iter().any(|held| held == name) {
            names.push(name.to_owned());
        }
    }
    let mut status = Status::default();
    for (exchange, known) in leases {
        let name = exchanges::display_name(exchange);
        status.recalling |= known.loading;
        if known.failed {
            once(&mut status.unrecalled, name);
        }
        if known.stale {
            once(&mut status.interrupted, name);
        }
        match status.recorded.iter_mut().find(|(held, _)| held == name) {
            Some((_, since)) => *since = since.or(known.since),
            None => status.recorded.push((name.to_owned(), known.since)),
        }
        // Until all of it came it is no less than what came.
        let whole = Some(known.from).filter(|whole| *whole > from && !known.loading);
        if let Some(whole) = whole {
            match status.since.iter_mut().find(|(held, _)| held == name) {
                Some((_, since)) => *since = since.max(whole),
                None => status.since.push((name.to_owned(), whole)),
            }
        }
    }
    status
}

/// `plan`'s lines, each with the slot of its lease among `held`.
fn counted_lines(plan: &Plan, held: &[(LeaseKey, Rc<Source>)]) -> Vec<Counted> {
    plan.lines
        .iter()
        .map(|line| {
            let slot = line.lease.as_ref().and_then(|key| {
                held.iter()
                    .find_map(|(held, source)| (held == key).then_some(source.slot))
            });
            (slot, line.clone())
        })
        .collect()
}

/// Holds one lease per source of `plan`: a lease already held is kept
/// (with its slot and its liquidations), a new one reads its rows on each
/// change, and the rest are let go with what they brought. A lease whose
/// lines changed (an exchange's stream, of which another market is now
/// watched) reads what it still holds again, for what they newly count.
///
/// A lease's `on_change` runs in the socket's callback. It keeps the
/// liquidations among the new rows there, hidden or not: a feed holds its
/// newest rows only, so what is not read as it arrives is gone on a busy
/// stream. What the view shows is made of them once a frame.
fn follow(
    ferris: &Ferris,
    watched: &Keyed<LeaseKey, Rc<Source>>,
    plan: &Plan,
    kept: &Rc<RefCell<Kept>>,
    mark: &Rc<dyn Fn()>,
    next_slot: &Cell<u64>,
) {
    let filters_of = |key: &LeaseKey| -> Vec<Filter> {
        let lines = plan.lines.iter();
        lines
            .filter(|line| line.lease.as_ref() == Some(key))
            .map(|line| line.filter.clone())
            .collect()
    };
    watched.follow(
        plan.leases
            .iter()
            .map(|(key, lease)| (key.clone(), (key, lease))),
        |_, _| true,
        |(key, lease)| {
            let slot = next_slot.get();
            next_slot.set(slot + 1);
            let source = Rc::new(Source {
                slot,
                exchange: lease.exchange.clone(),
                market: lease.market.as_ref().map(Named::of),
                name: match &lease.market {
                    Some(market) => market_name(market),
                    None => Watched::Exchange(lease.exchange.clone()).name(),
                },
                stream: RefCell::new(None),
                next: Cell::new(0),
                filters: RefCell::new(filters_of(key)),
                recording: Recording::new(ferris),
            });
            let on_change = {
                let (source, kept, mark) = (Rc::downgrade(&source), kept.clone(), mark.clone());
                move || {
                    if let Some(source) = source.upgrade() {
                        source.read(&kept, false);
                        pursue(&source, &kept, &mark);
                    }
                    mark();
                }
            };
            let stream = match (*key, &lease.market) {
                (LeaseKey::Channel(_), Some(market)) => ferris.liquidations(market, on_change),
                _ => ferris.exchange_liquidations(&lease.exchange, on_change),
            };
            *source.stream.borrow_mut() = Some(stream);
            // What a feed another widget started already holds.
            source.read(kept, false);
            source
        },
    );
    watched.with(|held| {
        for (key, source) in held {
            let filters = filters_of(key);
            if *source.filters.borrow() != filters {
                *source.filters.borrow_mut() = filters;
                source.read(kept, true);
                // What they newly count was not kept of the recording either.
                source.recording.ask_for(Scopes::None);
            }
        }
        kept.borrow_mut().keep_counted(&counted_lines(plan, held));
    });
}
