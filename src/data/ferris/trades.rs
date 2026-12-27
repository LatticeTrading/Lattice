//! Trades: one market's recent prints, shared by every widget watching it
//! (the old app's `FerrisTradesService` and `SharedTradeFeed`).
//!
//! A [`TradeFeed`] is a lease on one market's feed. The first lease of a
//! market starts it: it subscribes to the market's `trades` topic, then
//! asks `fetchTrades` for the last 200 prints (subscribing first, so no
//! print is lost while the snapshot is in flight; venues that publish no
//! trade history, Variational today, are never asked). Later
//! leases of the same market share it: one topic, one snapshot, one
//! buffer. The last lease dropping ends it (the socket unsubscribes after
//! its grace). The sharing, leases and listeners are the generic
//! [`FeedHub`](crate::data::net::FeedHub)'s; this module is the trade
//! logic only.
//!
//! The feed keeps the newest [`MAX_ROWS`] prints in time order, drops
//! prints it has seen (by id, the last [`MAX_SEEN`]), and counts live
//! arrivals over the last five seconds for the trades-per-second rate.
//! Ids alone cannot drop the prints the snapshot and the stream both carry
//! around the moment the feed starts: some venues number a print
//! differently in each. So the two meet at a [`Seams`] in time, and each
//! side only adds the prints on its side of it.
//!
//! A stream that was cut leaves out what printed meanwhile. Once it is back
//! the feed asks for the last [`REFILL`] prints (a venue may give fewer) and
//! adds those that fall in the gap: one request per feed, many feeds one
//! after another ([`Turns`](crate::data::net::Turns)). What printed in a gap
//! longer than that reaches back is not to be had. A snapshot that fails is
//! asked for again a few times while the topic streams, and whenever the
//! stream comes back.
//!
//! Each lease's `on_change` hears every change; it runs in the socket's
//! callback, so a consumer marks itself dirty there and does its work once
//! a frame.
//!
//! A print its venue forced carries Ferris's `forced` marker
//! ([`Trade::forced`]: a liquidation or a deleverage; Lighter and Extended
//! mark theirs, and no other venue's public prints say). `type` is the
//! venue's order type and never says so. Such a print may have no price
//! (Lighter's deleverages): [`Trade::price`] is then `None`, never zero,
//! so it is placed on no candle or tick line and reads as no price in a
//! column.
//!
//! Two venues say who traded in every public print ([`names_traders`]):
//! Hyperliquid both wallets, Lighter both accounts by their numbers. Their
//! prints carry the buyer, the seller and the order of the side that took
//! liquidity ([`OrderId`]), so the fills of one order can be told from
//! another's. No other venue's do: TxFlow's name two wallets too, and which
//! of them bought is not checked.

use std::{
    cell::{Cell, RefCell},
    collections::{HashSet, VecDeque},
    rc::Rc,
    time::Duration,
};

use alloy::primitives::{Address, B256};
use nsh_core::{prelude::*, time::unix_ms};
use serde_json::{Value, json};

use super::{
    Channel, Ferris, FerrisPush, MarketKey, MarketSelection, Operation, Requirement, RestTarget,
};
use crate::data::net::{ApiError, FeedLease, FeedNode, TaskHandle, TopicPhase, backoff};

/// The prints a feed keeps, and the snapshot it asks for.
pub const MAX_ROWS: usize = 200;
/// The prints asked for to fill a gap.
const REFILL: usize = 1_000;
/// How often a snapshot is asked for at most, until the stream comes back
/// again, and the longest wait between two tries: the prints it would bring
/// are soon older than the ones that streamed meanwhile.
const TRIES: u32 = 5;
const RETRY: Duration = Duration::from_secs(8);
/// The gaps remembered while no snapshot fills them.
const MAX_GAPS: usize = 8;
/// The ids a feed remembers to drop repeats.
const MAX_SEEN: usize = 5_000;
/// The window the trades-per-second rate counts arrivals over.
const RATE_WINDOW_MS: f64 = 5_000.0;
/// Arrivals kept for the rate, at most (a burst past this is undercounted).
const MAX_ARRIVALS: usize = MAX_SEEN * 2;
/// How long a feed reads as loading with no snapshot and no print.
const LOADING_FOR: Duration = Duration::from_secs(5);

/// Which side took liquidity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

/// Why its venue forced a print.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Forced {
    /// A position closed by its venue for want of margin.
    Liquidation,
    /// A position reduced against a bankrupt one (auto-deleveraging),
    /// where the venue tells it from a liquidation.
    Deleverage,
}

impl Forced {
    /// Ferris's name for it (`forced` on a trade, `kind` on a row of the
    /// `liquidations` channel).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Liquidation => "liquidation",
            Self::Deleverage => "deleverage",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Liquidation, Self::Deleverage]
            .into_iter()
            .find(|forced| forced.as_str() == name)
    }
}

/// Who traded, as the venue's public prints name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Party {
    /// A wallet, by its address.
    Wallet(Address),
    /// An account, by its number on its venue, which says whose it is when
    /// asked.
    Account(u64),
}

/// The order a print filled, as its venue tells it from others. Two prints
/// of one order have one id and one taker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OrderId {
    /// The transaction it came in.
    Transaction(B256),
    Number(u64),
}

/// Whether `exchange`'s public prints say who traded.
pub fn names_traders(exchange: &str) -> bool {
    matches!(exchange, "hyperliquid" | "lighterxyz")
}

/// One print, as Ferris's unified trade shape gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade {
    /// The venue's id (`info.tid` when the unified id is missing; else made
    /// from the time, price and amount).
    pub id: String,
    pub side: Side,
    /// What it printed at. `None` only for a print marked forced that came
    /// with no price: it has none, which is not a price of zero.
    pub price: Option<f64>,
    pub amount: f64,
    /// What it was worth in the quote currency, where the frame says
    /// (`cost`: the venue's own figure for Lighter's forced prints).
    pub cost: Option<f64>,
    /// When it printed, in Unix milliseconds.
    pub timestamp: f64,
    /// Why its venue forced it (`forced`); `None` for an ordinary print.
    pub forced: Option<Forced>,
    /// Who bought and who sold, where the venue says ([`names_traders`]).
    pub buyer: Option<Party>,
    pub seller: Option<Party>,
    /// The order that took liquidity, where the venue tells it.
    pub order: Option<OrderId>,
    /// Whether it is a slice of a TWAP: a piece of a large order its venue
    /// spreads over time, which names no order.
    pub twap: bool,
}

impl Trade {
    /// Reads one unified trade as the old app did: a missing or unreadable
    /// time is `now`, a missing or unreadable price or amount is zero. A
    /// print marked forced is the exception: without a price above zero
    /// it has none. `None` only when it is not an object.
    pub fn from_value(value: &Value, now: f64) -> Option<Self> {
        let trade = value.as_object()?;
        let number = |value: Option<&Value>| {
            match value? {
                Value::Number(number) => number.as_f64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            }
            .filter(|number: &f64| number.is_finite())
        };
        let id_text = |value: Option<&Value>| match value? {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        };
        let timestamp = number(trade.get("timestamp")).unwrap_or(now);
        // The marker, whatever it says: one this build does not know still
        // says the print was no ordinary one.
        let marker = trade.get("forced").filter(|marker| !marker.is_null());
        let read = number(trade.get("price"));
        let price = match marker {
            None => Some(read.unwrap_or(0.0)),
            Some(_) => read.filter(|price| *price > 0.0),
        };
        let amount = number(trade.get("amount")).unwrap_or(0.0);
        let id = id_text(trade.get("id"))
            .or_else(|| id_text(trade.get("info").and_then(|info| info.get("tid"))))
            .unwrap_or_else(|| format!("{timestamp}-{}-{amount}", price.unwrap_or(0.0)));
        Some(Self {
            id,
            side: match trade.get("side").and_then(Value::as_str) {
                Some("sell") => Side::Sell,
                _ => Side::Buy,
            },
            price,
            amount,
            cost: number(trade.get("cost")).filter(|cost| *cost > 0.0),
            timestamp,
            forced: marker.and_then(Value::as_str).and_then(Forced::parse),
            buyer: None,
            seller: None,
            order: None,
            twap: false,
        })
    }

    /// The trade with who traded it, from the venue's own record of it
    /// (`info`), for a venue whose prints say ([`names_traders`]).
    ///
    /// Hyperliquid's: `users`, the buyer's address and the seller's (checked
    /// 2026-12-27 against the fills of both), and the `hash` of the taker's
    /// transaction, which is all zeros for a slice of a TWAP. Lighter's: an
    /// account number and an order number for each side.
    fn with_traders(mut self, info: &Value) -> Self {
        if let Some(Value::Array(users)) = info.get("users") {
            let user = |at: usize| Some(Party::Wallet(users.get(at)?.as_str()?.parse().ok()?));
            (self.buyer, self.seller) = (user(0), user(1));
            let hash = info.get("hash").and_then(Value::as_str);
            if let Some(hash) = hash.and_then(|hash| hash.parse::<B256>().ok()) {
                self.twap = hash.is_zero();
                self.order = (!self.twap).then_some(OrderId::Transaction(hash));
            }
            return self;
        }
        let number = |name: &str| info.get(name).and_then(Value::as_u64);
        self.buyer = number("bid_account_id").map(Party::Account);
        self.seller = number("ask_account_id").map(Party::Account);
        let order = match self.side {
            Side::Buy => number("bid_id"),
            Side::Sell => number("ask_id"),
        };
        self.order = order.filter(|id| *id != 0).map(OrderId::Number);
        self
    }

    /// Who took liquidity, where the venue says.
    pub fn taker(&self) -> Option<Party> {
        match self.side {
            Side::Buy => self.buyer,
            Side::Sell => self.seller,
        }
    }

    /// What it is placed at on a candle made of prints, when it is: its price,
    /// unless it is a deleverage (settled off the book) or has none. A
    /// liquidation is a print like another: its venue's candles count it.
    /// They do on Extended (its WIF-USD, 2026-12-04 23:09 UTC: the 1m
    /// candle's low was the liquidation's price and its volume the sum of
    /// every print of the minute, the two marked `LIQUIDATION` included);
    /// what a venue's candles do with a deleverage is not checked (none was
    /// found to check; Lighter's come with no price at all).
    pub fn candle_price(&self) -> Option<f64> {
        match self.forced {
            Some(Forced::Deleverage) => None,
            Some(Forced::Liquidation) | None => self.price,
        }
    }

    /// What tells it from every other print of its market.
    fn identity(&self) -> String {
        let kind = self.forced.map_or("trade", Forced::as_str);
        format!("{kind}:{}", self.id)
    }
}

/// The trades in a payload: an array, or one under `trades` or `data`.
fn trades_in(payload: &Value) -> &[Value] {
    let list = match payload {
        Value::Object(record) => record.get("trades").or_else(|| record.get("data")),
        other => Some(other),
    };
    list.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// When the oldest and the newest of `trades` printed; `None` for none.
fn span(trades: &[Trade]) -> Option<(f64, f64)> {
    let mut times = trades.iter().map(|trade| trade.timestamp);
    let first = times.next()?;
    Some(times.fold((first, first), |(oldest, newest), at| {
        (oldest.min(at), newest.max(at))
    }))
}

/// A print a feed kept, numbered in arrival order (what keys it in a list).
#[derive(Debug, PartialEq)]
pub struct TradeRow {
    pub trade: Trade,
    pub sequence: u64,
    /// It streamed as it printed; else it was fetched, whenever it printed.
    pub live: bool,
}

/// Where a snapshot meets the live stream.
///
/// Both carry the prints of the moment the feed starts (it subscribes,
/// then fetches), and ids cannot always tell they are the same prints: on
/// Ferris, Binance's snapshot is aggregate trades and its stream raw ones,
/// Aster's the reverse, and Phoenix numbers a snapshot print by its
/// transaction signature and a live one by a sequence number (checked live
/// 2026-11-13; Bybit, Hyperliquid, Apex, KuCoin and Bitfinex share ids).
/// So a snapshot only adds what falls in a [`Gap`] of the stream: before
/// its first print, or between the last one before a cut and the first one
/// after it. Whichever side brings prints first keeps them: a stream after
/// the snapshot adds what is newer than its newest. Ids still drop repeats
/// within each side, and where the two are seen to share ids they decide at
/// the very edges.
#[derive(Debug)]
struct Seams {
    /// What the stream left out, oldest first; the last is still open while
    /// it has not spoken since.
    gaps: Vec<Gap>,
    /// The newest print of a snapshot that came before the stream spoke.
    snapshot_to: Option<f64>,
}

/// A time the stream said nothing of, in Unix milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gap {
    /// The last live print before it: minus infinity before the first.
    after: f64,
    /// The first one after it: infinity until there is one.
    before: f64,
}

impl Gap {
    const fn from(after: f64) -> Self {
        Self {
            after,
            before: f64::INFINITY,
        }
    }

    fn is_open(self) -> bool {
        self.before == f64::INFINITY
    }
}

impl Default for Seams {
    /// Neither side has brought a print yet.
    fn default() -> Self {
        Self {
            gaps: vec![Gap::from(f64::NEG_INFINITY)],
            snapshot_to: None,
        }
    }
}

impl Seams {
    /// The stream was cut, `newest` its last print kept.
    fn cut(&mut self, newest: Option<f64>) {
        self.snapshot_to = None;
        // Cut again before it spoke: the same gap goes on.
        if self.gaps.last().is_some_and(|gap| gap.is_open()) {
            return;
        }
        self.gaps
            .push(Gap::from(newest.unwrap_or(f64::NEG_INFINITY)));
        let extra = self.gaps.len().saturating_sub(MAX_GAPS);
        self.gaps.drain(..extra);
    }

    /// Whether a print the stream brings is beyond the snapshot's.
    fn admits_live(&self, at: f64) -> bool {
        self.snapshot_to.is_none_or(|to| at > to)
    }

    /// The stream brought prints, the oldest of them printed at `oldest`.
    fn streamed(&mut self, oldest: f64) {
        if let Some(gap) = self.gaps.last_mut().filter(|gap| gap.is_open()) {
            gap.before = oldest;
        }
    }

    /// Whether a snapshot's print falls in a gap, or, where `edges` are for
    /// the ids to decide, on the edge of one.
    fn admits_fetched(&self, at: f64, edges: bool) -> bool {
        self.gaps.iter().any(|gap| {
            (at > gap.after && at < gap.before) || (edges && (at == gap.after || at == gap.before))
        })
    }

    /// A snapshot came, its newest print printed at `newest`: what it does
    /// not have of the gaps no later one has.
    fn filled(&mut self, newest: Option<f64>) {
        if self.gaps.last().is_some_and(|gap| gap.is_open()) {
            self.snapshot_to = newest;
        }
        self.gaps.clear();
    }

    /// Whether a gap between live prints is to be filled, not only what was
    /// before the first.
    fn refills(&self) -> bool {
        self.gaps.iter().any(|gap| gap.after.is_finite())
    }
}

/// A feed's buffer and status.
struct State {
    /// The newest prints, oldest first.
    rows: VecDeque<Rc<TradeRow>>,
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
    /// When each live print arrived (Unix ms), oldest first.
    arrivals: VecDeque<f64>,
    sequence: u64,
    seams: Seams,
    /// The topic streams: the server took it, on the connection there is.
    streaming: bool,
    /// How often the stream was cut so far.
    cuts: u64,
    /// The market's exchange publishes no trade history: never asked.
    denied: bool,
    /// No snapshot and no print yet, for at most [`LOADING_FOR`].
    loading: bool,
    /// The server refused the topic, or it could not be made.
    failed: bool,
}

impl State {
    fn prune_arrivals(&mut self, now: f64) {
        while self
            .arrivals
            .front()
            .is_some_and(|&at| at <= now - RATE_WINDOW_MS)
        {
            self.arrivals.pop_front();
        }
        while self.arrivals.len() > MAX_ARRIVALS {
            self.arrivals.pop_front();
        }
    }

    /// Keeps `trade` unless it was seen; true when kept. The oldest go
    /// beyond [`MAX_ROWS`] with [`Self::trim`].
    fn keep(&mut self, trade: Trade, live: bool) -> bool {
        let identity = trade.identity();
        if !self.seen.insert(identity.clone()) {
            return false;
        }
        self.seen_order.push_back(identity);
        while self.seen_order.len() > MAX_SEEN {
            if let Some(stale) = self.seen_order.pop_front() {
                self.seen.remove(&stale);
            }
        }
        let row = Rc::new(TradeRow {
            trade,
            sequence: self.sequence,
            live,
        });
        self.sequence += 1;
        // In time order; a live print almost always goes at the end.
        let at = self
            .rows
            .iter()
            .rposition(|kept| kept.trade.timestamp <= row.trade.timestamp)
            .map_or(0, |before| before + 1);
        self.rows.insert(at, row);
        true
    }

    /// Lets go of the oldest prints beyond [`MAX_ROWS`].
    fn trim(&mut self) {
        let extra = self.rows.len().saturating_sub(MAX_ROWS);
        self.rows.drain(..extra);
    }
}

/// A market's feed, shared by its leases.
type Feed = FeedNode<MarketKey, Prints>;

/// What a market's feed keeps: the market, its buffer and status, and what
/// streams into them.
struct Prints {
    ferris: Ferris,
    market: MarketSelection,
    state: RefCell<State>,
    subscription: RefCell<Option<super::Subscription>>,
    /// The task that asks for the snapshot until it comes, while it does,
    /// and whether it only waits to ask again.
    asking: RefCell<Option<TaskHandle>>,
    waiting: Cell<bool>,
    /// The loading deadline.
    deadline: RefCell<Option<TaskHandle>>,
}

impl Prints {
    fn new(ferris: &Ferris, market: &MarketSelection) -> Self {
        Self {
            ferris: ferris.clone(),
            market: market.clone(),
            state: RefCell::new(State {
                rows: VecDeque::new(),
                seen: HashSet::new(),
                seen_order: VecDeque::new(),
                arrivals: VecDeque::new(),
                sequence: 0,
                seams: Seams::default(),
                streaming: false,
                cuts: 0,
                denied: false,
                loading: true,
                failed: false,
            }),
            subscription: RefCell::new(None),
            asking: RefCell::new(None),
            waiting: Cell::new(false),
            deadline: RefCell::new(None),
        }
    }
}

/// Starts a new feed: subscribes to its market's topic, asks for the
/// snapshot, and sets the loading deadline.
fn start(feed: &Rc<Feed>) {
    let Prints { ferris, market, .. } = feed.state();
    let label = format!("{} {}", market.exchange, market.request_symbol);
    match market.topic(Channel::Trades) {
        Ok(topic) => {
            let (on_data, on_phase) = (Rc::downgrade(feed), Rc::downgrade(feed));
            let subscription = ferris.subscribe_with_phase(
                topic,
                move |push: &FerrisPush| {
                    if let Some(feed) = on_data.upgrade() {
                        receive(&feed, push.data());
                    }
                },
                move |phase| {
                    if let Some(feed) = on_phase.upgrade() {
                        phase_changed(&feed, phase);
                    }
                },
            );
            *feed.state().subscription.borrow_mut() = Some(subscription);
        }
        Err(error) => {
            log::error!("Trades: cannot stream {label}: {}", error.message);
            let mut state = feed.state().state.borrow_mut();
            state.loading = false;
            state.failed = true;
        }
    }
    ask(feed);
    let weak = Rc::downgrade(feed);
    let deadline = TaskHandle::spawn(async move {
        timer(LOADING_FOR).await;
        if let Some(feed) = weak.upgrade() {
            settle(&feed);
        }
    });
    *feed.state().deadline.borrow_mut() = Some(deadline);
}

/// Asks for the snapshot that fills what the stream left out, up to
/// [`TRIES`] times, unless a request for it is out or nothing is left out.
fn ask(feed: &Rc<Feed>) {
    let prints = feed.state();
    let first = {
        let state = prints.state.borrow();
        let busy = prints.asking.borrow().is_some() && !prints.waiting.get();
        if busy || state.denied || state.seams.gaps.is_empty() {
            return;
        }
        // A list just opened is not kept waiting.
        !state.streaming && !state.seams.refills()
    };
    prints.waiting.set(false);
    let (ferris, market) = (prints.ferris.clone(), prints.market.clone());
    let weak = Rc::downgrade(feed);
    let task = TaskHandle::spawn(async move {
        let label = format!("{} {}", market.exchange, market.request_symbol);
        let mut most = REFILL;
        for tries in 1..=TRIES {
            if !first || tries > 1 {
                ferris.catching_up.turn().await;
            }
            let Some(refills) = weak
                .upgrade()
                .map(|feed| feed.state().state.borrow().seams.refills())
            else {
                return;
            };
            let limit = if refills { most } else { MAX_ROWS };
            let asked = snapshot(&ferris, &market, limit, &label).await;
            let Some(feed) = weak.upgrade() else {
                return;
            };
            match asked {
                Ok(payload) => {
                    done(&feed);
                    fill(&feed, &payload);
                    return;
                }
                Err(Missing::Denied) => {
                    feed.state().state.borrow_mut().denied = true;
                    break;
                }
                // A venue may refuse to give so many at once.
                Err(Missing::Failed { outage: false }) => most = MAX_ROWS,
                Err(Missing::Failed { outage: true }) => {
                    // Nobody is there: the stream coming back asks again.
                    if !feed.state().state.borrow().streaming {
                        break;
                    }
                }
            }
            settle(&feed);
            if tries < TRIES {
                feed.state().waiting.set(true);
                drop(feed);
                timer(backoff(tries, RETRY)).await;
                if let Some(feed) = weak.upgrade() {
                    feed.state().waiting.set(false);
                }
            }
        }
        if let Some(feed) = weak.upgrade() {
            done(&feed);
            settle(&feed);
        }
    });
    let ended = prints.asking.borrow_mut().replace(task);
    drop(ended);
}

/// Nothing is asked for any more: the task that did ends, or is ended.
fn done(feed: &Feed) {
    let prints = feed.state();
    prints.waiting.set(false);
    let ended = prints.asking.borrow_mut().take();
    drop(ended);
}

/// `market`'s prints in `payload`, a print without a time being of `now`.
fn read(payload: &Value, now: f64, market: &MarketSelection) -> Vec<Trade> {
    let named = names_traders(&market.exchange);
    trades_in(payload)
        .iter()
        .filter_map(|record| {
            let trade = Trade::from_value(record, now)?;
            Some(match record.get("info").filter(|_| named) {
                Some(info) => trade.with_traders(info),
                None => trade,
            })
        })
        .collect()
}

/// Takes in a live frame's prints, those beyond the snapshot's.
fn receive(feed: &Feed, payload: &Value) {
    let now = unix_ms();
    let changed = {
        let mut state = feed.state().state.borrow_mut();
        // Only live data says the topic streams; a snapshot does not.
        let mut changed = state.loading || state.failed;
        state.loading = false;
        state.failed = false;
        let trades = read(payload, now, &feed.state().market);
        if let Some((oldest, _)) = span(&trades) {
            state.seams.streamed(oldest);
        }
        for trade in trades {
            if state.seams.admits_live(trade.timestamp) && state.keep(trade, true) {
                changed = true;
                state.arrivals.push_back(now);
            }
        }
        state.prune_arrivals(now);
        changed
    };
    if changed {
        feed.notify();
    }
    // Only now: one large order can fill in more prints than the feed keeps,
    // all in one frame, and whoever adds them up has just read every one.
    feed.state().state.borrow_mut().trim();
}

/// Takes in a snapshot's prints, those the stream left out.
fn fill(feed: &Feed, payload: &Value) {
    let changed = {
        let mut state = feed.state().state.borrow_mut();
        let mut changed = std::mem::replace(&mut state.loading, false);
        let trades = read(payload, unix_ms(), &feed.state().market);
        let shared = trades
            .iter()
            .any(|trade| state.seen.contains(&trade.identity()));
        let newest = span(&trades).map(|(_, newest)| newest);
        for trade in trades {
            if state.seams.admits_fetched(trade.timestamp, shared) {
                changed |= state.keep(trade, false);
            }
        }
        state.seams.filled(newest);
        changed
    };
    if changed {
        feed.notify();
    }
    // Only now: a tick chart keeps more prints than the feed, and has just
    // taken in every one that filled the gap.
    feed.state().state.borrow_mut().trim();
}

fn phase_changed(feed: &Rc<Feed>, phase: TopicPhase) {
    let prints = feed.state();
    let (changed, back, cut) = {
        let mut state = prints.state.borrow_mut();
        let streamed = state.streaming;
        let streams = matches!(phase, TopicPhase::Subscribed | TopicPhase::Live);
        let cut = streamed
            && matches!(
                phase,
                TopicPhase::Connecting | TopicPhase::Subscribing | TopicPhase::Failed
            );
        state.streaming = streams || (streamed && !cut);
        if cut {
            state.cuts += 1;
            let newest = state.rows.back().map(|row| row.trade.timestamp);
            state.seams.cut(newest);
        }
        let changed = match phase {
            TopicPhase::Failed if !state.failed => {
                state.failed = true;
                state.loading = false;
                true
            }
            TopicPhase::Subscribed | TopicPhase::Live if state.failed => {
                state.failed = false;
                true
            }
            _ => false,
        };
        (changed, streams && !streamed, cut)
    };
    if cut {
        // What it would bring now has the hole's beginning only: it is
        // asked for once the stream is back.
        done(feed);
    }
    if back {
        ask(feed);
    }
    if changed {
        feed.notify();
    }
}

/// No longer loading (the snapshot failed or the deadline passed), whether
/// or not a print came.
fn settle(feed: &Feed) {
    let changed = std::mem::replace(&mut feed.state().state.borrow_mut().loading, false);
    if changed {
        feed.notify();
    }
}

/// Why there is no snapshot.
enum Missing {
    /// The venue publishes no trade history.
    Denied,
    /// The request failed; `outage`: with no answer at all.
    Failed { outage: bool },
}

impl From<&ApiError> for Missing {
    fn from(error: &ApiError) -> Self {
        Self::Failed {
            outage: error.is_outage(),
        }
    }
}

/// The last `limit` prints of `market`, unless its venue publishes no
/// trade history. A failure is logged.
async fn snapshot(
    ferris: &Ferris,
    market: &MarketSelection,
    limit: usize,
    label: &str,
) -> Result<Value, Missing> {
    let trades = Requirement::snapshot(Operation::FetchTrades);
    let refused = ferris.refuses(trades, &market.exchange, market.kind.product());
    if refused.await {
        return Err(Missing::Denied);
    }
    let RestTarget {
        exchange,
        symbol,
        params,
    } = market.rest_target().map_err(|_| Missing::Denied)?;
    let body = json!({
        "exchange": exchange,
        "symbol": symbol,
        "params": params,
        "limit": limit,
    });
    match ferris.request::<Value>(Operation::FetchTrades, &body).await {
        Ok(payload) => Ok(payload),
        Err(error) => {
            log::warn!(
                "Trades: no snapshot for {label} ({}: {})",
                error.code,
                error.message
            );
            Err(Missing::from(&error))
        }
    }
}

impl Ferris {
    /// A lease on `market`'s trades: its shared feed (by
    /// [`MarketSelection::identity`]), started if no lease holds it.
    /// `on_change` is told each time the feed's prints or status change,
    /// until the lease drops.
    pub fn trades(&self, market: &MarketSelection, on_change: impl Fn() + 'static) -> TradeFeed {
        let lease = self.feeds.hub::<MarketKey, Prints>().lease(
            market.identity(),
            || Prints::new(self, market),
            start,
            on_change,
        );
        TradeFeed(lease)
    }
}

/// One consumer's lease on a market's trades (see [`Ferris::trades`]).
/// Dropping it stops its `on_change`, and the last lease ends the feed.
#[must_use = "dropping a trade feed releases it"]
pub struct TradeFeed(FeedLease<MarketKey, Prints>);

impl TradeFeed {
    /// The market, as the first lease selected it.
    pub fn market(&self) -> &MarketSelection {
        &self.0.state().market
    }

    /// The prints kept, oldest first.
    pub fn with_rows<R>(&self, f: impl FnOnce(&VecDeque<Rc<TradeRow>>) -> R) -> R {
        f(&self.0.state().state.borrow().rows)
    }

    /// Waiting for its first snapshot or print (at most a few seconds).
    pub fn loading(&self) -> bool {
        self.0.state().state.borrow().loading
    }

    /// The server refused its topic, or it could not be asked for.
    pub fn failed(&self) -> bool {
        self.0.state().state.borrow().failed
    }

    /// The server streams its topic, on the connection there is.
    pub fn streaming(&self) -> bool {
        self.0.state().state.borrow().streaming
    }

    /// How often its stream was cut so far: prints may be missing between
    /// what came before and after.
    pub fn cuts(&self) -> u64 {
        self.0.state().state.borrow().cuts
    }

    /// Live prints per second over the last five seconds.
    pub fn trades_per_second(&self, now: f64) -> f64 {
        let mut state = self.0.state().state.borrow_mut();
        state.prune_arrivals(now);
        state.arrivals.len() as f64 / (RATE_WINDOW_MS / 1_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(exchange: &str) -> MarketSelection {
        MarketSelection {
            exchange: exchange.into(),
            ..MarketSelection::bybit_btc_usdt()
        }
    }

    fn one(record: Value, exchange: &str) -> Trade {
        read(&json!([record]), 0.0, &on(exchange)).remove(0)
    }

    // As Ferris gave them on 2026-12-27.
    fn hyperliquid(side: &str, hash: &str) -> Value {
        json!({
            "id": "425095646788654", "side": side, "price": 49_370.0, "amount": 0.00024,
            "timestamp": 1_798_355_353_052_u64, "cost": 11.8488,
            "info": {
                "coin": "BTC", "side": if side == "buy" { "B" } else { "A" },
                "px": "49370.0", "sz": "0.00024", "hash": hash, "tid": 425_095_646_788_654_u64,
                "users": [
                    "0x01a66607e2f13f89c1af094e7bac50082f094686",
                    "0xbb160cb61e694570f9d570f9fcde7c61dd2143ad"
                ]
            }
        })
    }

    #[test]
    fn a_print_names_its_traders_and_its_takers_order_where_the_venue_does() {
        const HASH: &str = "0x4f695c18b4b6f71750e3044bde166201f10073fe4fba15e9f332076b73bad101";
        let wallet = |address: &str| Some(Party::Wallet(address.parse().unwrap()));
        let buyer = wallet("0x01a66607e2f13f89c1af094e7bac50082f094686");
        let seller = wallet("0xbb160cb61e694570f9d570f9fcde7c61dd2143ad");
        let bought = one(hyperliquid("buy", HASH), "hyperliquid");
        assert_eq!((bought.buyer, bought.seller), (buyer, seller));
        assert_eq!(bought.taker(), buyer);
        assert_eq!(
            bought.order,
            Some(OrderId::Transaction(HASH.parse().unwrap()))
        );
        assert!(!bought.twap);
        assert_eq!(
            one(hyperliquid("sell", HASH), "hyperliquid").taker(),
            seller
        );

        // An all-zero hash is no order's: a slice of a TWAP.
        let slice = one(
            hyperliquid("buy", &format!("0x{}", "0".repeat(64))),
            "hyperliquid",
        );
        assert_eq!((slice.order, slice.twap), (None, true));
        assert_eq!(slice.taker(), buyer);

        // Lighter numbers its accounts and orders; the taker's are read.
        let lighter = json!({
            "id": "43081075746", "side": "sell", "price": 49_385.2, "amount": 0.03035,
            "info": {
                "ask_id": 562_954_822_204_445_u64, "bid_id": 844_419_991_843_686_u64,
                "ask_account_id": 729_618, "bid_account_id": 772_467, "is_maker_ask": false
            }
        });
        let sold = one(lighter.clone(), "lighterxyz");
        assert_eq!(sold.buyer, Some(Party::Account(772_467)));
        assert_eq!(sold.taker(), Some(Party::Account(729_618)));
        assert_eq!(sold.order, Some(OrderId::Number(562_954_822_204_445)));

        // What is not there, or is of a venue whose record is not checked,
        // is not said.
        let bare = one(
            json!({ "id": "1", "price": 1.0, "amount": 1.0, "info": {} }),
            "lighterxyz",
        );
        for unnamed in [bare, one(hyperliquid("buy", HASH), "txflow")] {
            assert_eq!((unnamed.taker(), unnamed.order), (None, None));
            assert!(!unnamed.twap);
        }
    }
}
