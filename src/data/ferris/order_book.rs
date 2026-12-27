//! Order books: one market's bids and asks at a depth, shared by every
//! widget showing them (the old app's `FerrisOrderBookService` and
//! `OrderBookDataService`).
//!
//! An [`OrderBookFeed`] is a lease on the feed of one market at one depth.
//! The first lease starts it: it subscribes to the market's `orderbook`
//! topic (the depth among its params, as `levels`), then asks
//! `fetchOrderBook` for the book as it stands, so a quiet market shows at
//! once. A live frame is the whole book at that depth, or, where Ferris
//! offers it, what changed since the frame before ([`changes`]); either way
//! the newest book replaces what is kept. The snapshot only counts while no
//! live frame has come (it is the older of the two once one has). A delta
//! that does not fit the book it should apply to changes nothing: the topic
//! is asked for afresh, which starts with a whole book. A book that comes
//! seconds after the venue made it says so in the topic's status
//! ([`delay`]), since it looks as live as any. Later leases of the
//! same market and depth share it: one topic, one snapshot, one book. The
//! last lease dropping ends it. The sharing, leases and listeners are the
//! generic [`FeedHub`](crate::data::net::FeedHub)'s; this module is the
//! book logic only.
//!
//! A depth is what a consumer asks for; the levels a feed streams are what
//! its venue serves for it ([`stream_levels`]): Bybit's books come in 1,
//! 50, 200 and 1000 levels, KuCoin's and Bitfinex's hold at most 100 a
//! side. Two depths that stream the same levels share one feed.
//!
//! A venue that streams few levels may also stream them grouped to some
//! significant figures ([`Figures`], [`Ferris::grouped_order_book`]): each
//! grouping is a feed of its own, and a book goes on in one where its levels
//! end ([`OrderBook::continued`]).
//!
//! Each lease's `on_change` hears every change; it runs in the socket's
//! callback, so a consumer marks itself dirty there and does its work once
//! a frame.

mod changes;
mod delay;
#[cfg(test)]
mod feed_tests;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::time::{now, unix_ms};
use serde_json::{Map, Value, json};

use self::{
    changes::{Base, Reading},
    delay::Delay,
};
use super::{
    BookChanges, Channel, Ferris, FerrisPush, FerrisTopic, MarketKey, MarketSelection, Operation,
    Requirement, RestTarget, Venue,
};
use crate::data::net::{ApiError, FeedLease, FeedNode, TaskHandle, TopicPhase};

/// One price level of a side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BookLevel {
    pub price: f64,
    /// What rests at the price: in the base asset where Ferris converted
    /// it, else in the venue's unit ([`OrderBook::traits`] says which).
    pub amount: f64,
    /// Price times amount.
    pub total: f64,
    /// The amounts from the best price of its side through this one.
    pub cumulative: f64,
    /// How far it holds prices from its own toward the best one: a bid level
    /// holds [`Self::price`] up to that much above it, an ask level down to
    /// that much below. Zero for a price as the venue quotes it; more in a
    /// book grouped by price ([`Figures`]).
    pub width: f64,
}

/// The significant figures a venue groups its book's prices to
/// ([`Venue::book_figures`]), bids down and asks up. It then streams as many
/// groups as it streams levels otherwise, so they reach that much further.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Figures {
    Four,
    Three,
    Two,
}

impl Figures {
    /// The finest first.
    pub const ALL: [Self; 3] = [Self::Four, Self::Three, Self::Two];

    const fn count(self) -> i32 {
        match self {
            Self::Four => 4,
            Self::Three => 3,
            Self::Two => 2,
        }
    }

    /// How wide a group is in a book about `mid`.
    pub fn step(self, mid: f64) -> f64 {
        10_f64.powi(mid.log10().floor() as i32 + 1 - self.count())
    }
}

/// What a book's amounts are in, as Ferris says (`amountUnit`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmountUnit {
    Base,
    /// The venue's contracts, whose size Ferris could not verify.
    Contracts,
    Quote,
    Unknown,
}

/// What a book's levels are (`liquidityKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liquidity {
    /// Resting orders.
    OrderBook,
    /// Maker quotes, not executable depth (an Extended RFQ market's book).
    Indicative,
    /// Ferris's classification of the market is stale or missing.
    Unknown,
}

/// What Ferris says about a book beside its levels. A member it does not
/// send (a server older than its book metadata) is `None`: no claim.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BookTraits {
    pub unit: Option<AmountUnit>,
    /// The asset its amounts are in, for base or quote amounts.
    pub currency: Option<String>,
    pub liquidity: Option<Liquidity>,
}

impl BookTraits {
    fn from_record(record: &Map<String, Value>) -> Self {
        let text = |name: &str| record.get(name).and_then(Value::as_str);
        Self {
            unit: text("amountUnit").map(|unit| match unit {
                "base" => AmountUnit::Base,
                "contracts" => AmountUnit::Contracts,
                "quote" => AmountUnit::Quote,
                _ => AmountUnit::Unknown,
            }),
            currency: text("amountCurrency").map(str::to_owned),
            liquidity: text("liquidityKind").map(|kind| match kind {
                "orderBook" => Liquidity::OrderBook,
                "indicative" => Liquidity::Indicative,
                _ => Liquidity::Unknown,
            }),
        }
    }
}

/// One market's book: both sides from their best price outward.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OrderBook {
    /// Highest price first.
    pub bids: Vec<BookLevel>,
    /// Lowest price first.
    pub asks: Vec<BookLevel>,
    /// When the venue made it, in Unix milliseconds.
    pub timestamp: f64,
    /// Its amounts' unit and its liquidity.
    pub traits: BookTraits,
}

impl OrderBook {
    /// A book of `bids` and `asks` given as price and amount, in any
    /// order: each side sorted from its best price, with its totals and
    /// running amounts.
    pub fn of(bids: &[(f64, f64)], asks: &[(f64, f64)], timestamp: f64) -> Self {
        Self {
            bids: side(bids.to_vec(), true),
            asks: side(asks.to_vec(), false),
            timestamp,
            traits: BookTraits::default(),
        }
    }

    /// Reads Ferris's unified book as the old app did: the payload itself,
    /// or the one under its `data` or `orderBook`; levels as `[price,
    /// amount]` pairs or objects (`price` or `px`; `amount`, `size` or
    /// `sz`), numbers or decimal text, and its [`BookTraits`]. A level
    /// without a positive price and amount is left out; a missing or
    /// unreadable time is `now`. `None` when the payload has neither side,
    /// so a frame that is no book never empties the one kept.
    pub fn from_value(payload: &Value, now: f64) -> Option<Self> {
        let record = record_of(payload)?;
        let levels = |name: &str| record.get(name).and_then(Value::as_array);
        let (bids, asks) = (levels("bids"), levels("asks"));
        if bids.is_none() && asks.is_none() {
            return None;
        }
        let read = |levels: Option<&Vec<Value>>| -> Vec<(f64, f64)> {
            levels
                .map(|levels| levels.iter().filter_map(level).collect())
                .unwrap_or_default()
        };
        let timestamp = stamped(record).unwrap_or(now);
        Some(Self {
            bids: side(read(bids), true),
            asks: side(read(asks), false),
            timestamp,
            traits: BookTraits::from_record(record),
        })
    }

    /// This book, going on in `coarse` where its levels end: the same
    /// market's in groups of `figures`. The group its last level is in is
    /// split there, less what it has of it already.
    #[must_use]
    pub fn continued(&self, coarse: &Self, figures: Figures) -> Self {
        let Some(step) = coarse.midpoint().map(|mid| figures.step(mid)) else {
            return self.clone();
        };
        Self {
            bids: past(&self.bids, &coarse.bids, step, true),
            asks: past(&self.asks, &coarse.asks, step, false),
            timestamp: self.timestamp,
            traits: self.traits.clone(),
        }
    }

    /// The price halfway between the best bid and the best ask; none while
    /// either side is empty (the old `deriveOrderBookStats`' midpoint).
    pub fn midpoint(&self) -> Option<f64> {
        let (bid, ask) = (self.bids.first()?.price, self.asks.first()?.price);
        let midpoint = (bid + ask) / 2.0;
        (bid.is_finite() && ask.is_finite() && midpoint.is_finite()).then_some(midpoint)
    }

    /// Its mid price: halfway between its best bid and its best ask, or
    /// the one it has while a side is empty; none for an empty book (the
    /// old `getMidPrice`, which the Premium/Arb Chart and the Price Delta
    /// Monitor read a market's price with).
    pub fn mid_price(&self) -> Option<f64> {
        let best = |levels: &[BookLevel]| levels.first().map(|level| level.price);
        match (best(&self.bids), best(&self.asks)) {
            (Some(bid), Some(ask)) => Some((bid + ask) / 2.0),
            (bid, ask) => bid.or(ask),
        }
    }
}

/// The book in `payload`: itself, or what is under its `data` or `orderBook`.
fn record_of(payload: &Value) -> Option<&Map<String, Value>> {
    let record = payload.as_object()?;
    ["data", "orderBook"]
        .into_iter()
        .find_map(|name| record.get(name).and_then(Value::as_object))
        .or(Some(record))
}

/// When the venue made the book in `record`; none when it does not say.
fn stamped(record: &Map<String, Value>) -> Option<f64> {
    number(record.get("timestamp")).filter(|at| *at != 0.0)
}

/// A finite number from a JSON number or decimal text.
fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|number: &f64| number.is_finite())
}

/// One level's price and amount, both positive; `None` for anything else.
fn level(value: &Value) -> Option<(f64, f64)> {
    let (price, amount) = match value {
        Value::Array(pair) => (number(pair.first()), number(pair.get(1))),
        Value::Object(level) => (
            number(level.get("price").or_else(|| level.get("px"))),
            number(
                level
                    .get("amount")
                    .or_else(|| level.get("size"))
                    .or_else(|| level.get("sz")),
            ),
        ),
        _ => (None, None),
    };
    let (price, amount) = (price?, amount?);
    (price > 0.0 && amount > 0.0).then_some((price, amount))
}

/// The levels of a side, then what `coarse`, the same side in groups of
/// `step`, has past the last of them.
fn past(fine: &[BookLevel], coarse: &[BookLevel], step: f64, bids: bool) -> Vec<BookLevel> {
    let mut levels = fine.to_vec();
    let Some(last) = fine.last() else {
        return levels;
    };
    // As if both sides were asks: outward is up.
    let out = |price: f64| if bids { -price } else { price };
    let end = out(last.price);
    // What rounding takes off a price on a group's edge.
    let same = step * 1e-6;
    let mut cumulative = last.cumulative;
    for group in coarse {
        let far = out(group.price);
        if far <= end + same {
            continue;
        }
        let near = far - step;
        let known = fine.iter().rev();
        let known = known.take_while(|level| out(level.price) > near + same);
        let amount = group.amount - known.map(|level| level.amount).sum::<f64>();
        if amount <= 0.0 {
            continue;
        }
        cumulative += amount;
        levels.push(BookLevel {
            price: group.price,
            amount,
            total: group.price * amount,
            cumulative,
            width: far - near.max(end),
        });
    }
    levels
}

/// One side from its best price outward (`bids`: highest first), each
/// level with its total and the running amount through it.
fn side(mut levels: Vec<(f64, f64)>, bids: bool) -> Vec<BookLevel> {
    if bids {
        levels.sort_by(|a, b| b.0.total_cmp(&a.0));
    } else {
        levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    summed(levels)
}

/// Levels given from their side's best price outward, each with its total
/// and the running amount through it.
fn summed(levels: Vec<(f64, f64)>) -> Vec<BookLevel> {
    let mut cumulative = 0.0;
    levels
        .into_iter()
        .map(|(price, amount)| {
            cumulative += amount;
            BookLevel {
                price,
                amount,
                total: price * amount,
                cumulative,
                width: 0.0,
            }
        })
        .collect()
}

/// The levels `exchange` streams for a book of `depth` levels a side (the
/// old `resolveOrderBookStreamLevels`): the depth itself, held to the most
/// the venue's public book has ([`Venue::book_level_cap`]), then the
/// smallest depth its topics come in that holds it
/// ([`Venue::book_levels`]).
pub fn stream_levels(exchange: &str, depth: u32) -> u32 {
    let venue = Venue::of(exchange);
    let wanted = venue
        .book_level_cap
        .map_or(depth, |cap| depth.min(cap))
        .max(1);
    venue
        .book_levels
        .iter()
        .copied()
        .find(|levels| *levels >= wanted)
        .or(venue.book_levels.last().copied())
        .unwrap_or(wanted)
}

/// What a book asks Ferris for its amounts in: the base asset, which it
/// converts contracts to where it can verify their size.
const BASE_AMOUNTS: (&str, &str) = ("amountUnit", "base");
/// What Ferris's error says when it cannot convert a market's amounts
/// (Bybit's inverse contracts): the book is then asked for as the venue
/// sends it.
const UNCONVERTED: &str = "AMOUNT_NORMALIZATION_UNAVAILABLE";

/// What asks for a book grouped to some significant figures, in a topic and
/// in a request.
const FIGURES: &str = "nSigFigs";

/// `market`'s `orderbook` topic at `levels`, grouped to `figures` if any, its
/// amounts in the base asset unless `native`.
fn topic(
    market: &MarketSelection,
    levels: u32,
    figures: Option<Figures>,
    native: bool,
) -> Result<FerrisTopic, ApiError> {
    let mut topic = market.topic(Channel::OrderBook)?;
    if let FerrisTopic::Market { params, .. } = &mut topic {
        params.insert("levels".to_owned(), json!(levels));
        if let Some(figures) = figures {
            params.insert(FIGURES.to_owned(), json!(figures.count()));
        }
        if !native {
            params.insert(BASE_AMOUNTS.0.to_owned(), json!(BASE_AMOUNTS.1));
        }
    }
    Ok(topic)
}

/// What tells apart the books two selections stream at `depth` (the old
/// `createOrderBookStreamKey`): their topic's key, levels included. Two
/// selections saved differently that stream one topic are one book. `None`
/// for a selection that has no topic.
pub fn stream_key(market: &MarketSelection, depth: u32) -> Option<String> {
    topic(market, stream_levels(&market.exchange, depth), None, false)
        .ok()
        .map(|topic| topic.key())
}

/// A feed's book and status.
struct State {
    /// The newest book; none until a snapshot or a frame brings one.
    book: Option<Rc<OrderBook>>,
    /// A live frame was taken in: a snapshot arriving now is older.
    live: bool,
    /// The server refused the topic, or it could not be made.
    failed: bool,
    /// The last liquidity a book of this feed was known to have. Ferris
    /// calls it unknown while its classification of the market is stale
    /// (as live frames of Extended's markets often are); a book that says
    /// so keeps this one.
    liquidity: Option<Liquidity>,
    /// What the next delta applies to; none before a whole live book, and
    /// from a server that sends whole books only.
    base: Option<Base>,
    /// A whole book is on its way (the topic was asked for afresh, by this
    /// feed or another, or on a new connection): the deltas before it belong
    /// to a book that is gone.
    restarting: bool,
    /// The topic was asked for again as changes, once Ferris was known to
    /// offer them.
    upgraded: bool,
    delay: Delay,
    /// How far the newest live book is behind, as the topic's status has it.
    behind: Option<Duration>,
}

/// What tells feeds apart: the market, the levels a side, and what they are
/// grouped to.
type Key = (MarketKey, u32, Option<Figures>);

/// A market's feed at one depth, shared by its leases.
type Feed = FeedNode<Key, Book>;

/// What a feed keeps: its market and levels, its book and status, and what
/// streams into them.
struct Book {
    market: MarketSelection,
    levels: u32,
    figures: Option<Figures>,
    /// Ferris cannot give this market's amounts in the base asset: the
    /// feed asks for them as the venue sends them.
    native: Cell<bool>,
    state: RefCell<State>,
    subscription: RefCell<Option<super::Subscription>>,
    snapshot: RefCell<Option<TaskHandle>>,
}

impl Book {
    fn new(market: &MarketSelection, levels: u32, figures: Option<Figures>) -> Self {
        Self {
            market: market.clone(),
            levels,
            figures,
            native: Cell::new(false),
            state: RefCell::new(State {
                book: None,
                live: false,
                failed: false,
                liquidity: None,
                base: None,
                restarting: false,
                upgraded: false,
                delay: Delay::default(),
                behind: None,
            }),
            subscription: RefCell::new(None),
            snapshot: RefCell::new(None),
        }
    }

    fn label(&self) -> String {
        let grouped = self.figures.map_or_else(String::new, |figures| {
            format!(" of {} figures", figures.count())
        });
        format!(
            "{} {} ({} levels{grouped})",
            self.market.exchange, self.market.request_symbol, self.levels
        )
    }
}

/// Starts a new feed: subscribes to its topic, then asks for the book as
/// it stands. Both ask for base amounts; a snapshot refused because
/// Ferris cannot convert them ([`UNCONVERTED`]) makes the feed ask for both
/// again as the venue sends them.
fn start(ferris: &Ferris, feed: &Rc<Feed>) {
    subscribe(ferris, feed);
    let book = feed.state();
    let label = book.label();
    let (ferris, weak) = (ferris.clone(), Rc::downgrade(feed));
    let (market, cut) = (book.market.clone(), (book.levels, book.figures));
    let task = TaskHandle::spawn(async move {
        let payload = match snapshot(&ferris, &market, cut, false, &label).await {
            Snapshot::Book(payload) => payload,
            Snapshot::None => return,
            Snapshot::Unconverted => {
                let Some(feed) = weak.upgrade() else {
                    return;
                };
                log::info!("Order book: {label} has no base amounts; streaming native ones");
                feed.state().native.set(true);
                subscribe(&ferris, &feed);
                drop(feed);
                match snapshot(&ferris, &market, cut, true, &label).await {
                    Snapshot::Book(payload) => payload,
                    Snapshot::None | Snapshot::Unconverted => return,
                }
            }
        };
        if let Some(feed) = weak.upgrade() {
            take_snapshot(&feed, &payload);
        }
    });
    *book.snapshot.borrow_mut() = Some(task);
}

/// Subscribes the feed to its topic (in the unit [`Book::native`] says),
/// in place of the one it had.
fn subscribe(ferris: &Ferris, feed: &Rc<Feed>) {
    let book = feed.state();
    let label = book.label();
    match topic(&book.market, book.levels, book.figures, book.native.get()) {
        Ok(topic) => {
            {
                let mut state = book.state.borrow_mut();
                state.failed = false;
                // Another topic's.
                state.base = None;
            }
            let changes = ferris.book_changes().clone();
            let (on_data, on_phase) = (Rc::downgrade(feed), Rc::downgrade(feed));
            let known = Rc::new((topic.clone(), changes));
            let heard = known.clone();
            let subscription = ferris.subscribe_with_phase(
                topic,
                move |push: &FerrisPush| {
                    if let Some(feed) = on_data.upgrade() {
                        receive(&feed, push, &known.0, &known.1);
                    }
                },
                move |phase| {
                    if let Some(feed) = on_phase.upgrade() {
                        phase_changed(&feed, phase, &heard.0, &heard.1);
                    }
                },
            );
            drop(book.subscription.replace(Some(subscription)));
        }
        Err(error) => {
            log::error!("Order book: cannot stream {label}: {}", error.message);
            book.state.borrow_mut().failed = true;
        }
    }
}

/// Takes in a live frame of `topic`: a whole book, or what changed in the one
/// kept.
fn receive(feed: &Feed, push: &FerrisPush, topic: &FerrisTopic, changes: &BookChanges) {
    let envelope = push.envelope();
    let mode = envelope.get("mode").and_then(Value::as_str);
    let restart = {
        let mut state = feed.state().state.borrow_mut();
        let state = &mut *state;
        let reading = if mode == Some("delta") {
            let changed = state
                .base
                .as_ref()
                .and_then(|base| Reading::changed(envelope, push.data(), base, unix_ms()));
            if changed.is_none() {
                if state.restarting {
                    return;
                }
                log::warn!(
                    "Order book: {} got changes to a book it does not have; asking for it afresh",
                    feed.state().label()
                );
            }
            changed
        } else {
            match Reading::whole(envelope, push.data(), unix_ms()) {
                None => return,
                whole => whole,
            }
        };
        match reading {
            None => true,
            Some(reading) => {
                state.take(reading);
                // Asked for while Ferris was known not to offer changes. Once:
                // a server that offers them and sends none is taken as it is.
                let upgrade = mode.is_none() && !state.upgraded && changes.offered(topic);
                state.upgraded |= upgrade;
                upgrade
            }
        }
    };
    if restart {
        // Outside the borrow: it tells the topic's subscribers its phase.
        if let Some(subscription) = &*feed.state().subscription.borrow() {
            subscription.resubscribe();
        }
        // The subscribe that made it may still be running.
        feed.state().state.borrow_mut().restarting = true;
    }
    if let Some(subscription) = &*feed.state().subscription.borrow() {
        subscription.set_behind(feed.state().state.borrow().behind);
    }
    if !(restart && mode == Some("delta")) {
        feed.notify();
    }
}

impl State {
    /// Keeps a live frame's book.
    fn take(&mut self, reading: Reading) {
        let said = reading.said();
        let timestamp = reading.timestamp;
        let mut book = reading.book;
        self.note_liquidity(&mut book);
        let book = Rc::new(book);
        self.base = Reading::base(&book, said);
        self.book = Some(book);
        self.restarting = false;
        self.behind = timestamp.and_then(|at| self.delay.behind(at, now()));
        // Only live data says the topic streams; a snapshot does not.
        self.live = true;
        self.failed = false;
    }

    /// Remembers what `book` says its liquidity is, or gives it the last
    /// that was known. Says what it said, if it knew.
    fn note_liquidity(&mut self, book: &mut OrderBook) -> Option<Liquidity> {
        let known = book
            .traits
            .liquidity
            .filter(|kind| *kind != Liquidity::Unknown);
        if known.is_some() {
            self.liquidity = known;
        } else if book.traits.liquidity.is_some() {
            book.traits.liquidity = self.liquidity.or(book.traits.liquidity);
        }
        known
    }
}

/// Takes in the snapshot, while no live frame has come and the topic is not
/// refused. Either way it says what the market's liquidity is.
fn take_snapshot(feed: &Feed, payload: &Value) {
    {
        let mut state = feed.state().state.borrow_mut();
        let Some(mut book) = OrderBook::from_value(payload, unix_ms()) else {
            return;
        };
        let known = state.note_liquidity(&mut book);
        if state.live {
            let Some(kept) = state.book.as_mut() else {
                return;
            };
            if known.is_none() || kept.traits.liquidity == known {
                return;
            }
            Rc::make_mut(kept).traits.liquidity = known;
        } else if state.failed {
            return;
        } else {
            state.book = Some(Rc::new(book));
        }
    }
    feed.notify();
}

/// Hears the phase of `topic`. One refused before any frame of it came may
/// have been refused for being asked for as changes, by a server that does not
/// know them: it is asked for once more without.
fn phase_changed(feed: &Feed, phase: TopicPhase, topic: &FerrisTopic, changes: &BookChanges) {
    if phase == TopicPhase::Failed && feed.state().state.borrow().restarting {
        // None while the subscribe that says so is still running.
        if let Some(subscription) = &*feed.state().subscription.borrow()
            && changes.refuse(topic)
        {
            subscription.resubscribe();
            return;
        }
    }
    let changed = {
        let mut state = feed.state().state.borrow_mut();
        let failed = match phase {
            TopicPhase::Failed => true,
            TopicPhase::Subscribed | TopicPhase::Live => false,
            _ => state.failed,
        };
        if matches!(phase, TopicPhase::Connecting | TopicPhase::Subscribing) {
            // What comes next starts with a whole book.
            state.base = None;
            state.restarting = true;
            state.behind = None;
        }
        if phase == TopicPhase::Connecting {
            state.delay.reset();
        }
        if failed && !state.live {
            // A snapshot nothing will change would pass for the live book.
            state.book = None;
        }
        std::mem::replace(&mut state.failed, failed) != failed
    };
    if changed {
        feed.notify();
    }
}

/// What asking for a book as it stands brought.
enum Snapshot {
    Book(Value),
    /// None: the venue serves no book over REST, or the request failed.
    None,
    /// Ferris cannot give the market's amounts in the base asset.
    Unconverted,
}

/// `market`'s book as it stands, `levels` a side (grouped to `figures`) or the most its venue
/// serves over REST ([`Venue::rest_book_level_cap`]), its amounts in the
/// base asset unless `native`, unless its venue serves no book over REST. A
/// failure is logged and the feed goes on live only, as the old app's did.
async fn snapshot(
    ferris: &Ferris,
    market: &MarketSelection,
    (levels, figures): (u32, Option<Figures>),
    native: bool,
    label: &str,
) -> Snapshot {
    let book = Requirement::snapshot(Operation::FetchOrderBook);
    let refused = ferris.refuses(book, &market.exchange, market.kind.product());
    if refused.await {
        return Snapshot::None;
    }
    let Ok(RestTarget {
        exchange,
        symbol,
        mut params,
    }) = market.rest_target()
    else {
        return Snapshot::None;
    };
    let venue = Venue::of(&market.exchange);
    let levels = venue
        .rest_book_level_cap
        .map_or(levels, |cap| levels.min(cap));
    if !venue.book_depth_by_limit {
        params.insert("levels".to_owned(), json!(levels));
    }
    if let Some(figures) = figures {
        params.insert(FIGURES.to_owned(), json!(figures.count()));
    }
    if !native {
        params.insert(BASE_AMOUNTS.0.to_owned(), json!(BASE_AMOUNTS.1));
    }
    let body = json!({
        "exchange": exchange,
        "symbol": symbol,
        "params": params,
        "limit": levels,
    });
    match ferris
        .request::<Value>(Operation::FetchOrderBook, &body)
        .await
    {
        Ok(payload) => Snapshot::Book(payload),
        Err(error) if !native && error.message.contains(UNCONVERTED) => Snapshot::Unconverted,
        Err(error) => {
            log::warn!(
                "Order book: no snapshot for {label} ({}: {}); streaming only",
                error.code,
                error.message
            );
            Snapshot::None
        }
    }
}

impl Ferris {
    /// A lease on `market`'s book of `depth` levels a side: its shared
    /// feed (by [`MarketSelection::identity`] and the levels the venue
    /// streams for the depth, [`stream_levels`]), started if no lease holds
    /// it. `on_change` is told each time the feed's book or status changes,
    /// until the lease drops.
    pub fn order_book(
        &self,
        market: &MarketSelection,
        depth: u32,
        on_change: impl Fn() + 'static,
    ) -> OrderBookFeed {
        self.book_cut_to(market, depth, None, on_change)
    }

    /// [`Self::order_book`] in groups of `figures`, as many a side as its
    /// venue streams: a feed of its own, beside the market's others.
    pub fn grouped_order_book(
        &self,
        market: &MarketSelection,
        figures: Figures,
        on_change: impl Fn() + 'static,
    ) -> OrderBookFeed {
        self.book_cut_to(market, u32::MAX, Some(figures), on_change)
    }

    fn book_cut_to(
        &self,
        market: &MarketSelection,
        depth: u32,
        figures: Option<Figures>,
        on_change: impl Fn() + 'static,
    ) -> OrderBookFeed {
        let levels = stream_levels(&market.exchange, depth);
        let lease = self.feeds.hub::<Key, Book>().lease(
            (market.identity(), levels, figures),
            || Book::new(market, levels, figures),
            |feed| start(self, feed),
            on_change,
        );
        OrderBookFeed(lease)
    }
}

/// One consumer's lease on a market's book (see [`Ferris::order_book`]).
/// Dropping it stops its `on_change`, and the last lease ends the feed.
#[must_use = "dropping an order book feed releases it"]
pub struct OrderBookFeed(FeedLease<Key, Book>);

impl OrderBookFeed {
    /// The market, as the first lease selected it.
    pub fn market(&self) -> &MarketSelection {
        &self.0.state().market
    }

    /// The levels a side it streams.
    pub fn levels(&self) -> u32 {
        self.0.state().levels
    }

    /// The newest book; none until a snapshot or a frame brought one.
    pub fn book(&self) -> Option<Rc<OrderBook>> {
        self.0.state().state.borrow().book.clone()
    }

    /// The server refused its topic, or it could not be asked for.
    pub fn failed(&self) -> bool {
        self.0.state().state.borrow().failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_book_reads_pairs_and_objects_and_orders_its_sides() {
        let payload = json!({
            "bids": [[99.5, 2], ["100", "1.5"], [98, 0], [0, 4], ["x", 1]],
            "asks": [
                { "price": 101.5, "amount": 3 },
                { "px": "101", "sz": "0.5" },
                { "price": 102, "size": 1 },
                { "price": 103 },
            ],
            "timestamp": 1_700_000_000_000_i64,
            "nonce": null,
            "symbol": "BTC/USDT:USDT",
        });
        let book = OrderBook::from_value(&payload, 5.0).expect("it has both sides");
        // Best first, levels without a positive price and amount left out.
        let prices = |levels: &[BookLevel]| levels.iter().map(|l| l.price).collect::<Vec<_>>();
        assert_eq!(prices(&book.bids), [100.0, 99.5]);
        assert_eq!(prices(&book.asks), [101.0, 101.5, 102.0]);
        assert_eq!(book.bids[1].cumulative, 3.5);
        assert_eq!(book.bids[1].total, 199.0);
        assert_eq!(book.asks[2].cumulative, 4.5);
        assert_eq!(book.timestamp, 1_700_000_000_000.0);
        assert_eq!(book.midpoint(), Some(100.5));
        assert_eq!(
            book,
            OrderBook::of(
                &[(99.5, 2.0), (100.0, 1.5)],
                &[(101.5, 3.0), (101.0, 0.5), (102.0, 1.0)],
                1_700_000_000_000.0,
            )
        );

        // The old app's envelopes, and a time it could not read.
        for wrapped in [json!({ "data": payload }), json!({ "orderBook": payload })] {
            assert_eq!(OrderBook::from_value(&wrapped, 5.0).as_ref(), Some(&book));
        }
        let untimed = OrderBook::from_value(&json!({ "bids": [[1, 1]] }), 5.0).unwrap();
        assert_eq!((untimed.timestamp, untimed.asks.len()), (5.0, 0));
        // One side has no midpoint; no side is no book.
        assert_eq!(untimed.midpoint(), None);
        for other in [json!(null), json!([]), json!({ "code": "UPSTREAM_ERROR" })] {
            assert_eq!(OrderBook::from_value(&other, 5.0), None);
        }
    }

    #[test]
    fn a_book_says_what_its_amounts_are_in_and_what_its_levels_are() {
        let traits = |extra: Value| {
            let mut payload = json!({ "bids": [[1, 1]], "asks": [] });
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            OrderBook::from_value(&payload, 5.0).unwrap().traits
        };
        // KuCoin's contracts, converted.
        assert_eq!(
            traits(json!({
                "amountUnit": "base",
                "amountCurrency": "BTC",
                "sourceAmountUnit": "contracts",
                "liquidityKind": "orderBook",
            })),
            BookTraits {
                unit: Some(AmountUnit::Base),
                currency: Some("BTC".into()),
                liquidity: Some(Liquidity::OrderBook),
            }
        );
        // Extended's RFQ markets, and what Ferris could not classify.
        let rfq = traits(json!({ "amountUnit": "contracts", "liquidityKind": "indicative" }));
        assert_eq!(
            (rfq.unit, rfq.currency, rfq.liquidity),
            (
                Some(AmountUnit::Contracts),
                None,
                Some(Liquidity::Indicative)
            )
        );
        let odd = traits(json!({ "amountUnit": "lots", "liquidityKind": "unknown" }));
        assert_eq!(
            (odd.unit, odd.liquidity),
            (Some(AmountUnit::Unknown), Some(Liquidity::Unknown))
        );
        // A server that says nothing claims nothing.
        assert_eq!(traits(json!({})), BookTraits::default());
    }

    #[test]
    fn a_depth_streams_the_levels_its_venue_serves() {
        // Bybit's topics come in four depths.
        for (depth, levels) in [
            (1, 1),
            (10, 50),
            (50, 50),
            (51, 200),
            (200, 200),
            (201, 1000),
        ] {
            assert_eq!(stream_levels("bybit", depth), levels, "bybit {depth}");
        }
        assert_eq!(stream_levels("Bybit", 5_000), 1000);
        // The most Ferris streams of each: it refuses a topic that asks for
        // more, and the widgets ask for 200 and 1,000.
        for (exchange, most) in [
            ("hyperliquid", 20),
            ("aster", 1_000),
            ("kucoin", 100),
            ("bitfinex", 100),
            ("nado", 100),
            ("apex", 200),
            ("txflow", 200),
        ] {
            assert_eq!(stream_levels(exchange, 1_000), most, "{exchange}");
            assert_eq!(stream_levels(exchange, 10), 10, "{exchange}");
        }
        // Elsewhere, the depth itself.
        assert_eq!(stream_levels("lighterxyz", 137), 137);
        assert_eq!(stream_levels("nowhere", 0), 1);
    }

    #[test]
    fn selections_that_stream_one_topic_are_one_book() {
        let market = MarketSelection::bybit_btc_usdt();
        let key = stream_key(&market, 200).expect("it has a topic");
        assert_eq!(
            key,
            r#"orderbook:bybit:BTC/USDT:USDT:{"amountUnit":"base","category":"linear","levels":200}"#
        );
        // A depth that streams the same levels, and a selection saved with
        // more metadata.
        assert_eq!(stream_key(&market, 60).as_ref(), Some(&key));
        let saved_again = MarketSelection {
            market_id: Some("BTCUSDT".into()),
            ..market.clone()
        };
        assert_eq!(stream_key(&saved_again, 200).as_ref(), Some(&key));
        // Other levels, another exchange.
        assert_ne!(stream_key(&market, 201).as_ref(), Some(&key));
        let elsewhere = MarketSelection {
            exchange: "binance".into(),
            ..market
        };
        assert_ne!(stream_key(&elsewhere, 200).as_ref(), Some(&key));
    }

    #[test]
    fn a_book_goes_on_where_its_levels_end() {
        // Ten wide groups: the fine book ends inside the second bid group and
        // at the far edge of the first ask group.
        let fine = OrderBook::of(
            &[(10_008.0, 1.0), (9_999.0, 2.0), (9_996.0, 3.0)],
            &[(10_009.0, 1.0), (10_010.0, 4.0)],
            7.0,
        );
        let coarse = OrderBook::of(
            &[(10_000.0, 1.5), (9_990.0, 9.0), (9_980.0, 6.0)],
            &[(10_010.0, 5.5), (10_020.0, 8.0)],
            9.0,
        );
        // About 10,000 a group of four figures is ten wide.
        assert_eq!(Figures::Four.step(10_005.0), 10.0);
        assert_eq!(Figures::Two.step(1_598.0), 100.0);
        assert_eq!(Figures::Three.step(0.011_1), 0.000_1);
        let book = fine.continued(&coarse, Figures::Four);
        let rows = |levels: &[BookLevel]| -> Vec<[f64; 4]> {
            let row =
                |level: &BookLevel| [level.price, level.amount, level.cumulative, level.width];
            levels.iter().map(row).collect()
        };
        assert_eq!(
            rows(&book.bids),
            [
                [10_008.0, 1.0, 1.0, 0.0],
                [9_999.0, 2.0, 3.0, 0.0],
                [9_996.0, 3.0, 6.0, 0.0],
                // What the group has besides the five above it, from 9,996
                // down.
                [9_990.0, 4.0, 10.0, 6.0],
                [9_980.0, 6.0, 16.0, 10.0],
            ]
        );
        assert_eq!(rows(&book.asks)[2..], [[10_020.0, 8.0, 13.0, 10.0]]);
        // What it says itself is as exact as it was.
        assert_eq!(book.midpoint(), fine.midpoint());
        assert_eq!(book.timestamp, 7.0);
        // One moment later the group may hold less than the fine book did.
        let moved = OrderBook::of(&[(10_000.0, 1.0), (9_990.0, 2.0)], &[(10_010.0, 1.0)], 9.0);
        assert_eq!(fine.continued(&moved, Figures::Four).bids, fine.bids);
        // It goes on in a coarser one again.
        let coarser = OrderBook::of(
            &[(10_000.0, 2.0), (9_900.0, 30.0)],
            &[(10_100.0, 20.0)],
            9.0,
        );
        let further = book.continued(&coarser, Figures::Three);
        assert_eq!(
            rows(&further.bids)[5..],
            // 15 of the 30 are known: all from 9,999 down.
            [[9_900.0, 15.0, 31.0, 80.0]]
        );
        assert_eq!(rows(&further.asks)[3..], [[10_100.0, 7.0, 20.0, 80.0]]);
    }

    #[test]
    fn each_grouping_is_a_topic_of_its_own() {
        let market = MarketSelection {
            exchange: "hyperliquid".into(),
            ..MarketSelection::bybit_btc_usdt()
        };
        let key = |figures| topic(&market, 20, figures, false).unwrap().key();
        assert!(!key(None).contains("nSigFigs"));
        assert!(key(Some(Figures::Four)).contains(r#""levels":20,"nSigFigs":4"#));
        assert_ne!(key(Some(Figures::Four)), key(Some(Figures::Three)));
        // The one Lattice shares with every other book of the market.
        assert_eq!(stream_key(&market, 200), Some(key(None)));
    }
}
