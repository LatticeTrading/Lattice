//! Liquidations: the forced executions a venue publishes, as Ferris's
//! `liquidations` channel carries them (its backend of 2026-12-10 on).
//!
//! A [`LiquidationFeed`] is a lease on one topic's feed: one market's
//! ([`Ferris::liquidations`]: Bybit, Extended, Lighter), or every market's
//! of an exchange whose source is one stream
//! ([`Ferris::exchange_liquidations`]: Binance, which refuses a topic that
//! names a market). The first lease subscribes to the topic; later leases
//! of the same topic share it: one topic, one buffer. The last lease
//! dropping ends it (the socket unsubscribes after its grace). The
//! sharing, leases and listeners are the generic
//! [`FeedHub`](crate::data::net::FeedHub)'s; this module is the
//! liquidation logic only.
//!
//! The server answers a subscription with one snapshot frame (the rows the
//! shared topic still retains: at most 100, oldest first, none when nobody
//! else was watching) and then update frames of new rows only. A feed holds
//! what the server kept and what arrived since. It keeps the newest [`MAX_ROWS`] in time order,
//! numbered in arrival order, so a consumer that remembers the last number
//! it read finds what is new.
//!
//! A snapshot comes again each time the socket subscribes again (after a
//! reconnect), holding rows the feed already keeps. Those are not kept
//! twice: a row is told by its venue's print id where it has one (Extended,
//! Lighter), else by everything it says (Binance's and Bybit's have no id),
//! counted, so two alike in a snapshot are two unless two alike are kept
//! already. An update's rows are new by the server's word, and only one
//! with an id already kept is dropped.
//!
//! What came before, or while the socket was cut, is there where Ferris
//! records the exchange
//! ([`Capabilities::records_liquidations`](super::Capabilities::records_liquidations)):
//! a page at a time ([`Ferris::recorded_liquidations`]). A feed says when it
//! began anew and when it last heard anything before that
//! ([`LiquidationFeed::began`]), which is what a consumer asks for.
//!
//! What a row is ([`Liquidation`]), with nothing made up: a price only
//! where the venue gives one (Lighter's deleverages have none), a notional
//! only where the row has one (Bybit's inverse contracts and markets not in
//! the catalog yet have none), and the kind of price it is (Bybit's is the
//! bankruptcy price of the position, not what anything traded at).
//!
//! Whether an exchange has the channel at all, and for which of the two
//! kinds of topic, is its capabilities' to say
//! ([`Capabilities::liquidations`](super::Capabilities::liquidations)): a
//! caller reads that first, since the server refuses a topic it does not
//! serve with an error that names no topic.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};
use serde_json::Value;

use super::{
    AmountUnit, Channel, Ferris, FerrisPush, FerrisTopic, Forced, MarketSelection, Side,
    reply::{number, stale},
};
use crate::data::net::{ApiError, FeedLease, FeedNode, Request, TaskHandle, TopicPhase};

/// The rows a feed keeps: five snapshots' worth, so a burst on a stream of
/// every market is read before it is gone.
pub const MAX_ROWS: usize = 500;
/// The recorded rows asked for at once: the most Ferris gives.
const PAGE: u32 = 5_000;
/// How long a feed reads as loading with no frame.
const LOADING_FOR: Duration = Duration::from_secs(5);

/// The position a forced order closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionSide {
    Long,
    Short,
}

/// What a row's price is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriceKind {
    /// What the flagged print traded at.
    Fill,
    /// The average fill price of the liquidation order.
    AverageFill,
    /// The bankruptcy price of the position closed: not a price anything
    /// traded at (Bybit).
    Bankruptcy,
    /// Something this build does not know.
    Other,
}

/// One forced execution, as a row of the channel gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Liquidation {
    pub kind: Forced,
    /// The side of the forced order.
    pub side: Side,
    /// The position it closed: a forced sell closes a long. `None` for a
    /// deleverage, which reduces both counterparties.
    pub position: Option<PositionSide>,
    /// Its price, where the venue publishes one above zero.
    pub price: Option<f64>,
    pub price_kind: PriceKind,
    /// The venue's quantity, in [`Self::unit`].
    pub amount: f64,
    pub unit: AmountUnit,
    /// The asset a base quantity is in.
    pub currency: Option<String>,
    /// What it was worth in [`Self::notional_currency`], where the row
    /// says: never worked out here.
    pub notional: Option<f64>,
    pub notional_currency: Option<String>,
    /// The exchange's time of it, in Unix milliseconds.
    pub timestamp: f64,
    /// The venue's print id, where it has one.
    pub id: Option<String>,
    /// The market's catalog id and display pair (`BTC/USDT`); `None` for a
    /// market the backend's catalog does not hold yet.
    pub market_id: Option<String>,
    pub symbol: Option<String>,
    /// The venue's own id of the market: always there.
    pub exchange_market_id: String,
}

impl Liquidation {
    /// Reads one row. A missing time is `now`; a price or a notional that
    /// is not a number above zero is none. `None` for what is no row: not
    /// an object, a kind or a side this build does not know (a newer
    /// backend's are not shown as something they may not be), or no
    /// amount.
    pub fn from_value(value: &Value, now: f64) -> Option<Self> {
        let row = value.as_object()?;
        let number = |name: &str| {
            match row.get(name)? {
                Value::Number(number) => number.as_f64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            }
            .filter(|number: &f64| number.is_finite())
        };
        let word = |name: &str| row.get(name).and_then(Value::as_str);
        let text = |name: &str| {
            word(name)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let positive = |name: &str| number(name).filter(|number| *number > 0.0);
        Some(Self {
            kind: Forced::parse(word("kind")?)?,
            side: match word("side")? {
                "buy" => Side::Buy,
                "sell" => Side::Sell,
                _ => return None,
            },
            position: match word("positionSide") {
                Some("long") => Some(PositionSide::Long),
                Some("short") => Some(PositionSide::Short),
                _ => None,
            },
            price: positive("price"),
            price_kind: match word("priceType") {
                Some("fill") => PriceKind::Fill,
                Some("averageFill") => PriceKind::AverageFill,
                Some("bankruptcy") => PriceKind::Bankruptcy,
                _ => PriceKind::Other,
            },
            amount: number("amount").filter(|amount| *amount >= 0.0)?,
            unit: match word("amountUnit") {
                Some("base") => AmountUnit::Base,
                Some("contracts") => AmountUnit::Contracts,
                Some("quote") => AmountUnit::Quote,
                _ => AmountUnit::Unknown,
            },
            currency: text("amountCurrency"),
            notional: positive("notional"),
            notional_currency: text("notionalCurrency"),
            timestamp: number("timestamp").unwrap_or(now),
            id: match row.get("id") {
                Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
                Some(Value::Number(id)) => Some(id.to_string()),
                _ => None,
            },
            market_id: text("marketId"),
            symbol: text("symbol"),
            exchange_market_id: text("exchangeMarketId").unwrap_or_default(),
        })
    }

    /// What tells it from every other row of its topic: its venue's id, or
    /// without one everything it says.
    fn identity(&self) -> String {
        match &self.id {
            Some(id) => format!("id:{id}"),
            None => format!(
                "{}|{}|{:?}|{}|{:?}|{}",
                self.exchange_market_id,
                self.timestamp,
                self.side,
                self.kind.as_str(),
                self.price,
                self.amount
            ),
        }
    }
}

/// A row a feed kept, numbered in arrival order (what keys it in a list,
/// and what a consumer reads on from).
#[derive(Debug, PartialEq)]
pub struct LiquidationRow {
    pub liquidation: Liquidation,
    pub sequence: u64,
}

/// How often a feed's topic began to stream, and what it heard before.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Began {
    /// How many times so far: the socket was cut before each but the first.
    pub times: u64,
    /// When its last frame before the latest of them came (Unix ms): what
    /// happened from then on may have been missed.
    pub heard: Option<f64>,
}

/// One page of the liquidations Ferris recorded of an exchange.
#[derive(Debug, Default, PartialEq)]
pub struct RecordedPage {
    /// Oldest first.
    pub rows: Vec<Liquidation>,
    /// The oldest of the rows' times (Unix ms), of what reads as one or not.
    pub oldest: Option<f64>,
    /// Older ones of the time asked for were cut off.
    pub more: bool,
    /// When the recording began (Unix ms).
    pub since: Option<f64>,
    /// The recording is interrupted now: the newest may be missing.
    pub stale: bool,
}

impl RecordedPage {
    fn read(reply: &Value, now: f64) -> Result<Self, ApiError> {
        let rows = reply.get("rows").and_then(Value::as_array);
        let rows = rows.ok_or_else(|| {
            ApiError::invalid_response("the recorded liquidations reply has no rows")
        })?;
        let times = rows.iter().filter_map(|row| number(row, "timestamp"));
        Ok(Self {
            oldest: times.reduce(f64::min),
            rows: rows
                .iter()
                .filter_map(|row| Liquidation::from_value(row, now))
                .collect(),
            more: reply.get("more").and_then(Value::as_bool) == Some(true),
            since: number(reply, "recordedSince"),
            stale: stale(reply),
        })
    }
}

/// A feed's buffer and status.
struct State {
    /// The newest rows, oldest first.
    rows: VecDeque<Rc<LiquidationRow>>,
    sequence: u64,
    /// No frame yet, for at most [`LOADING_FOR`].
    loading: bool,
    /// The server ended the topic, or it could not be made.
    failed: bool,
    began: Began,
    /// When its last frame came (Unix ms).
    heard: Option<f64>,
}

impl State {
    /// Keeps `liquidation`, in time order.
    fn keep(&mut self, liquidation: Liquidation) {
        let row = Rc::new(LiquidationRow {
            liquidation,
            sequence: self.sequence,
        });
        self.sequence += 1;
        // A new row almost always goes at the end.
        let at = self
            .rows
            .iter()
            .rposition(|kept| kept.liquidation.timestamp <= row.liquidation.timestamp)
            .map_or(0, |before| before + 1);
        self.rows.insert(at, row);
        if self.rows.len() > MAX_ROWS {
            self.rows.pop_front();
        }
    }

    /// Takes in a frame's rows; true when any was kept.
    fn take(&mut self, rows: Vec<Liquidation>, snapshot: bool) -> bool {
        let before = self.sequence;
        if snapshot {
            // What the feed keeps of what the server retained, by how many
            // times: each kept row answers for one of the snapshot's.
            let mut kept: HashMap<String, usize> = HashMap::new();
            for row in &self.rows {
                *kept.entry(row.liquidation.identity()).or_default() += 1;
            }
            for row in rows {
                match kept.get_mut(&row.identity()) {
                    Some(held) if *held > 0 => *held -= 1,
                    _ => self.keep(row),
                }
            }
        } else {
            for row in rows {
                let repeated =
                    row.id.is_some() && self.rows.iter().any(|kept| kept.liquidation.id == row.id);
                if !repeated {
                    self.keep(row);
                }
            }
        }
        self.sequence != before
    }
}

/// A topic's feed, shared by its leases.
type Feed = FeedNode<String, Rows>;

/// What a topic's feed keeps: the topic, its buffer and status, and what
/// streams into them.
struct Rows {
    /// The topic, or why there is none to subscribe to.
    topic: Result<FerrisTopic, ApiError>,
    /// What the log calls it.
    label: String,
    state: RefCell<State>,
    subscription: RefCell<Option<super::Subscription>>,
    /// The loading deadline.
    deadline: RefCell<Option<TaskHandle>>,
}

impl Rows {
    fn new(topic: Result<FerrisTopic, ApiError>, label: String) -> Self {
        Self {
            topic,
            label,
            state: RefCell::new(State {
                rows: VecDeque::new(),
                sequence: 0,
                loading: true,
                failed: false,
                began: Began::default(),
                heard: None,
            }),
            subscription: RefCell::new(None),
            deadline: RefCell::new(None),
        }
    }
}

/// Starts a new feed: subscribes to its topic, and sets the loading
/// deadline.
fn start(ferris: &Ferris, feed: &Rc<Feed>) {
    let rows = feed.state();
    match &rows.topic {
        Ok(topic) => {
            let (on_data, on_phase) = (Rc::downgrade(feed), Rc::downgrade(feed));
            let subscription = ferris.subscribe_with_phase(
                topic.clone(),
                move |push: &FerrisPush| {
                    if let Some(feed) = on_data.upgrade() {
                        receive(&feed, push);
                    }
                },
                move |phase| {
                    if let Some(feed) = on_phase.upgrade() {
                        phase_changed(&feed, phase);
                    }
                },
            );
            *rows.subscription.borrow_mut() = Some(subscription);
        }
        Err(error) => {
            log::error!(
                "Liquidations: cannot stream {}: {}",
                rows.label,
                error.message
            );
            let mut state = rows.state.borrow_mut();
            state.loading = false;
            state.failed = true;
            return;
        }
    }
    let weak = Rc::downgrade(feed);
    let deadline = TaskHandle::spawn(async move {
        timer(LOADING_FOR).await;
        let Some(feed) = weak.upgrade() else {
            return;
        };
        let waited = std::mem::replace(&mut feed.state().state.borrow_mut().loading, false);
        if waited {
            feed.notify();
        }
    });
    *rows.deadline.borrow_mut() = Some(deadline);
}

/// Takes in a frame: the snapshot (`"mode":"snapshot"`) or an update.
fn receive(feed: &Feed, push: &FerrisPush) {
    let now = unix_ms();
    let snapshot = push.envelope().get("mode").and_then(Value::as_str) == Some("snapshot");
    let rows: Vec<Liquidation> = push
        .data()
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|row| Liquidation::from_value(row, now))
        .collect();
    let changed = {
        let mut state = feed.state().state.borrow_mut();
        // A frame says the topic streams, with or without rows.
        let settled = state.loading || state.failed;
        state.loading = false;
        state.failed = false;
        let heard = state.heard.replace(now);
        if snapshot {
            state.began = Began {
                times: state.began.times + 1,
                heard,
            };
        }
        state.take(rows, snapshot) || settled || snapshot
    };
    if changed {
        feed.notify();
    }
}

fn phase_changed(feed: &Feed, phase: TopicPhase) {
    let changed = {
        let mut state = feed.state().state.borrow_mut();
        match phase {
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
        }
    };
    if changed {
        feed.notify();
    }
}

impl Ferris {
    /// A lease on `market`'s liquidations: the shared feed of its
    /// `liquidations` topic, started if no lease holds it. For a market of
    /// an exchange whose channel is per market (see the module's notes).
    /// `on_change` is told each time the feed's rows or status change,
    /// until the lease drops.
    pub fn liquidations(
        &self,
        market: &MarketSelection,
        on_change: impl Fn() + 'static,
    ) -> LiquidationFeed {
        let label = format!("{} {}", market.exchange, market.request_symbol);
        self.liquidation_feed(market.topic(Channel::Liquidations), label, on_change)
    }

    /// A lease on the liquidations of every market of `exchange`: the
    /// shared feed of its one all-market topic, for an exchange whose
    /// channel is one stream (Binance). Each row names its market
    /// ([`Liquidation::market_id`]).
    pub fn exchange_liquidations(
        &self,
        exchange: &str,
        on_change: impl Fn() + 'static,
    ) -> LiquidationFeed {
        let topic = FerrisTopic::all_markets(Channel::Liquidations, exchange, Value::Null);
        let label = format!("{} (all markets)", exchange.trim());
        self.liquidation_feed(topic, label, on_change)
    }

    /// The newest [`PAGE`] liquidations Ferris recorded of `exchange` from
    /// `since` on, or of the one market its catalog calls `market_id`:
    /// those before `until` (none: up to now), times in Unix milliseconds.
    /// To page back, `until` is the page's oldest time and one more, for
    /// others may have the same time: what comes twice is the caller's to
    /// tell.
    pub async fn recorded_liquidations(
        &self,
        exchange: &str,
        market_id: Option<&str>,
        since: f64,
        until: Option<f64>,
    ) -> Result<RecordedPage, ApiError> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("exchange", exchange);
        if let Some(market_id) = market_id {
            query.append_pair("marketId", market_id);
        }
        query.append_pair("since", &format!("{since:.0}"));
        if let Some(until) = until {
            query.append_pair("until", &format!("{until:.0}"));
        }
        query.append_pair("limit", &PAGE.to_string());
        let path = format!("/v1/liquidations?{}", query.finish());
        let request = Request::get(path).can_wait(Duration::ZERO);
        let reply = self.http.send::<Value>(request).await?;
        RecordedPage::read(&reply, unix_ms())
    }

    fn liquidation_feed(
        &self,
        topic: Result<FerrisTopic, ApiError>,
        label: String,
        on_change: impl Fn() + 'static,
    ) -> LiquidationFeed {
        // A topic that cannot be made is a feed of its own, failed.
        let key = match &topic {
            Ok(topic) => topic.key(),
            Err(_) => format!("unroutable:{label}"),
        };
        let lease = self.feeds.hub::<String, Rows>().lease(
            key,
            || Rows::new(topic, label),
            |feed| start(self, feed),
            on_change,
        );
        LiquidationFeed(lease)
    }
}

/// One consumer's lease on a topic's liquidations (see
/// [`Ferris::liquidations`]). Dropping it stops its `on_change`, and the
/// last lease ends the feed.
#[must_use = "dropping a liquidation feed releases it"]
pub struct LiquidationFeed(FeedLease<String, Rows>);

impl LiquidationFeed {
    /// The rows kept, oldest first.
    pub fn with_rows<R>(&self, f: impl FnOnce(&VecDeque<Rc<LiquidationRow>>) -> R) -> R {
        f(&self.0.state().state.borrow().rows)
    }

    /// Waiting for its first frame (at most a few seconds).
    pub fn loading(&self) -> bool {
        self.0.state().state.borrow().loading
    }

    /// How often its topic began to stream.
    pub fn began(&self) -> Began {
        self.0.state().state.borrow().began
    }

    /// The server ended its topic, or it could not be asked for.
    pub fn failed(&self) -> bool {
        self.0.state().state.borrow().failed
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A Bybit row as production sent one on 2026-12-09.
    fn bybit_row() -> Value {
        json!({
            "exchange": "bybit",
            "marketId": "[\"bybit\",\"perp\",\"linear\",null,\"HYPEUSDT\"]",
            "exchangeMarketId": "HYPEUSDT",
            "symbol": "HYPE/USDT",
            "kind": "liquidation",
            "side": "buy",
            "positionSide": "short",
            "price": 64.488,
            "priceType": "bankruptcy",
            "amount": 1.0,
            "amountUnit": "base",
            "amountCurrency": "HYPE",
            "notional": 64.488,
            "notionalCurrency": "USDT",
            "timestamp": 1_796_856_313_889.0,
            "datetime": "2026-12-09T22:45:13.889Z",
            "id": null,
            "info": { "T": 1_796_856_313_889_u64, "s": "HYPEUSDT", "S": "Sell", "v": "1.00", "p": "64.488" },
        })
    }

    fn read(row: &Value) -> Option<Liquidation> {
        Liquidation::from_value(row, 5.0)
    }

    fn state() -> State {
        State {
            rows: VecDeque::new(),
            sequence: 0,
            loading: true,
            failed: false,
            began: Began::default(),
            heard: None,
        }
    }

    #[test]
    fn a_recorded_page_says_how_far_it_goes() {
        let mut strange = bybit_row();
        strange["kind"] = json!("someday");
        strange["timestamp"] = json!(1_796_856_000_000.0);
        let reply = json!({
            "source": "bybit", "stale": true, "recordedSince": 1_796_000_000_000_u64,
            "partial": false, "more": true, "rows": [strange, bybit_row()],
        });
        let page = RecordedPage::read(&reply, 5.0).unwrap();
        assert_eq!(page.rows, [read(&bybit_row()).unwrap()]);
        // Paged back from the oldest there is, read or not.
        assert_eq!(page.oldest, Some(1_796_856_000_000.0));
        assert_eq!(page.since, Some(1_796_000_000_000.0));
        assert!(page.more && page.stale);
        assert!(RecordedPage::read(&json!({ "more": false }), 5.0).is_err());
    }

    #[test]
    fn a_row_reads_as_its_venue_gave_it_with_nothing_made_up() {
        let row = read(&bybit_row()).expect("a row");
        assert_eq!(
            (row.kind, row.side, row.position),
            (Forced::Liquidation, Side::Buy, Some(PositionSide::Short))
        );
        assert_eq!(
            (row.price, row.price_kind),
            (Some(64.488), PriceKind::Bankruptcy)
        );
        assert_eq!(
            (row.amount, row.unit, row.currency.as_deref()),
            (1.0, AmountUnit::Base, Some("HYPE"))
        );
        assert_eq!(
            (row.notional, row.notional_currency.as_deref()),
            (Some(64.488), Some("USDT"))
        );
        assert_eq!(
            (row.timestamp, row.id.as_deref()),
            (1_796_856_313_889.0, None)
        );
        assert_eq!(
            (row.symbol.as_deref(), row.exchange_market_id.as_str()),
            (Some("HYPE/USDT"), "HYPEUSDT")
        );

        // Lighter's deleverage: no price, no position, the venue's own
        // notional. The price is not worked out from it.
        let mut deleverage = bybit_row();
        for (name, value) in [
            ("kind", json!("deleverage")),
            ("positionSide", Value::Null),
            ("price", Value::Null),
            ("priceType", json!("fill")),
            ("notional", json!(1_250.5)),
            ("id", json!(42)),
        ] {
            deleverage[name] = value;
        }
        let row = read(&deleverage).expect("a row");
        assert_eq!((row.kind, row.position), (Forced::Deleverage, None));
        assert_eq!((row.price, row.notional), (None, Some(1_250.5)));
        assert_eq!(row.id.as_deref(), Some("42"));

        // A market not in the catalog yet, and Bybit's inverse contracts:
        // no symbol, an amount in an unknown unit or in contracts, and no
        // notional, which is not worked out either.
        let mut unlisted = bybit_row();
        for (name, value) in [
            ("marketId", Value::Null),
            ("symbol", Value::Null),
            ("amountUnit", json!("unknown")),
            ("amountCurrency", Value::Null),
            ("notional", Value::Null),
            ("notionalCurrency", Value::Null),
        ] {
            unlisted[name] = value;
        }
        let row = read(&unlisted).expect("a row");
        assert_eq!((row.market_id, row.symbol), (None, None));
        assert_eq!((row.unit, row.notional), (AmountUnit::Unknown, None));
        assert_eq!(row.price, Some(64.488));
        let mut inverse = bybit_row();
        inverse["amountUnit"] = json!("contracts");
        inverse["notional"] = Value::Null;
        let row = read(&inverse).expect("a row");
        assert_eq!((row.unit, row.notional), (AmountUnit::Contracts, None));

        // A price of zero is none; a missing time is now.
        let mut zero = bybit_row();
        zero["price"] = json!(0);
        zero["timestamp"] = Value::Null;
        let row = read(&zero).expect("a row");
        assert_eq!((row.price, row.timestamp), (None, 5.0));

        // What is no row of this channel is left out, not guessed at.
        for (name, value) in [
            ("kind", json!("bankruptcy")),
            ("side", json!("both")),
            ("amount", Value::Null),
        ] {
            let mut odd = bybit_row();
            odd[name] = value;
            assert_eq!(read(&odd), None, "{name}");
        }
        assert_eq!(read(&json!("row")), None);
    }

    #[test]
    fn a_snapshot_sent_again_adds_only_what_is_not_kept() {
        let row = |id: Value, at: f64, amount: f64| {
            let mut row = bybit_row();
            row["id"] = id;
            row["timestamp"] = json!(at);
            row["amount"] = json!(amount);
            read(&row).expect("a row")
        };
        let anonymous = |at: f64, amount: f64| row(Value::Null, at, amount);
        let times = |state: &State| -> Vec<f64> {
            let rows = state.rows.iter();
            rows.map(|row| row.liquidation.timestamp).collect()
        };

        // The snapshot, then updates: every row kept, in time order,
        // numbered as it came.
        let mut state = state();
        assert!(state.take(vec![anonymous(10.0, 1.0), anonymous(20.0, 1.0)], true));
        assert!(state.take(vec![anonymous(40.0, 1.0)], false));
        assert!(state.take(vec![anonymous(30.0, 2.0)], false));
        assert_eq!(times(&state), [10.0, 20.0, 30.0, 40.0]);
        let numbered: Vec<u64> = state.rows.iter().map(|row| row.sequence).collect();
        assert_eq!(numbered, [0, 1, 3, 2]);

        // Subscribed again: the snapshot holds what is kept and one row
        // more. Only that one is new.
        let again = vec![
            anonymous(20.0, 1.0),
            anonymous(30.0, 2.0),
            anonymous(40.0, 1.0),
            anonymous(50.0, 1.0),
        ];
        assert!(state.take(again.clone(), true));
        assert_eq!(times(&state), [10.0, 20.0, 30.0, 40.0, 50.0]);
        assert!(!state.take(again, true));
        // Two alike are two: a snapshot with both adds the one not kept.
        assert!(state.take(vec![anonymous(50.0, 1.0), anonymous(50.0, 1.0)], true));
        assert_eq!(times(&state), [10.0, 20.0, 30.0, 40.0, 50.0, 50.0]);
        // An update's rows are new by the server's word, alike or not.
        assert!(state.take(vec![anonymous(50.0, 1.0)], false));
        assert_eq!(state.rows.len(), 7);

        // A row with its venue's id is told by it, in a snapshot and in an
        // update, whatever else it says.
        let mut state = self::state();
        assert!(state.take(vec![row(json!("a"), 10.0, 1.0)], true));
        assert!(!state.take(vec![row(json!("a"), 10.0, 1.0)], false));
        assert!(!state.take(vec![row(json!("a"), 11.0, 3.0)], true));
        assert!(state.take(vec![row(json!("b"), 10.0, 1.0)], false));
        assert_eq!(state.rows.len(), 2);

        // The oldest go first past the bound.
        let mut state = self::state();
        let burst = (0..MAX_ROWS + 5)
            .map(|at| anonymous(at as f64, 1.0))
            .collect();
        assert!(state.take(burst, false));
        assert_eq!(state.rows.len(), MAX_ROWS);
        assert_eq!(state.rows.front().map(|row| row.sequence), Some(5));
    }
}
