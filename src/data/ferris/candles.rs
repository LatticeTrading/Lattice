//! Candles: one market's OHLCV bars at one timeframe, shared by every
//! widget charting it (the old app's `FerrisOHLCVService`,
//! `OHLCVCacheService` and `ChartFeedSession`).
//!
//! A consumer leases a market's bars at any [`Timeframe`] ([`CandleFeed`],
//! [`made`]): its exchange's own, others folded from smaller ones, or ones
//! made of its trades. This module is the bars an exchange gives, which those
//! are made of.
//!
//! A [`BarFeed`] is a lease on the feed of one market and timeframe. The
//! first lease starts it: it subscribes to the market's `ohlcv` topic (the
//! timeframe among its params), then asks `fetchOHLCV` for the timeframe's
//! lookback (subscribing first, so the bar forming while the history is in
//! flight is not lost): the newest [`RECENT`] bars first, so a chart shows
//! at once, then the rest before them. Ferris caps a reply's bars per venue
//! and fills it from the start of the range asked for (1000 for Bybit and
//! Binance, 200 for KuCoin), so a range is asked for again from where each
//! reply stopped until it reaches its end ([`fetch_range`]); one request
//! would leave hours missing before the live bar. Later leases of the same market and timeframe share
//! it: one topic, one history, one buffer. The last lease dropping ends it.
//! A consumer that reads the bar forming and nothing before it
//! ([`Ferris::live_candles`]: the Market Data's price, where its market's
//! statistics say the rest) leases the same feed without the history; the
//! history is asked for when the first lease that wants it joins.
//! The sharing, leases and listeners are the generic
//! [`FeedHub`](crate::data::net::FeedHub)'s; this module is the candle logic
//! only.
//!
//! The feed keeps the newest [`MAX_CANDLES`] bars in time order, one per
//! open time. A live bar replaces the kept bar of its time; a fetched bar
//! only fills a time nothing is kept for, since the kept one may be a newer
//! update of the bar still forming. What is older than the oldest bar is
//! asked for as far back as a lease says it has room for
//! ([`CandleFeed::want_older`], [`older`]).
//!
//! A market whose exchange streams no candles has its forming bar made of its
//! trades ([`Live`], [`prints`]).
//!
//! A stream that was cut leaves bars out: the one forming then never got its
//! last prints, and those that opened meanwhile never came. So the feed
//! notes from when on its bars may lack something ([`State::open`]), and once
//! the topic streams again it asks for them, if there can be any: the first
//! live bar being the very one that was forming says nothing was missed. The
//! same is noted of the bar still forming when a history was fetched. What
//! is fetched replaces a kept bar only where the stream has not spoken of it
//! since it came back, and never by an older picture of it
//! ([`State::fill`]); many feeds catching up go out one after another
//! ([`Turns`](crate::data::net::Turns)).
//!
//! What a feed lacks (its first history, what a cut left out) is asked for
//! by one task ([`catch_up`]) until it has it: after a failure again within
//! seconds, backing off, and at once when the stream comes back. Only an
//! exchange that publishes no history is not asked again.
//!
//! The closed bars are kept for the app's next run ([`last_run`]), whose
//! first history they shorten to what came since. Until it arrives they are
//! only there to be drawn as what they are ([`CandleFeed::with_shown`],
//! [`CandleFeed::of_last_run`]): [`CandleFeed::with_candles`], which every
//! other reader takes for the market's, does not give them.
//!
//! Each lease's `on_change` hears every change; it runs in the socket's
//! callback, so a consumer marks itself dirty there and does its work once
//! a frame.

mod last_run;
mod made;
mod older;
mod prints;
mod timeframe;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};
use serde_json::{Value, json};

pub(super) use self::older::History;
pub use self::{
    made::{CandleFeed, added_after},
    timeframe::{Timeframe, Unit},
};
use self::{
    older::{Older, Want, pursue},
    prints::Prints,
};
use super::{
    Channel, Ferris, FerrisPush, FerrisTopic, MarketKey, MarketSelection, Operation, Requirement,
    RestTarget, TradeFeed, Venue,
};
use crate::data::net::{ApiError, FeedLease, FeedNode, Keep, TaskHandle, TopicPhase, backoff};

/// The bars a feed keeps (the old chart's and cache's bound).
pub const MAX_CANDLES: usize = 25_000;
/// The newest bars a new feed asks for before the rest of its lookback.
const RECENT: u32 = 500;
/// The replies one range is asked for at most (the smallest cap seen, 200
/// bars, covers a 1600-bar lookback's rest in six).
const MAX_REPLIES: usize = 8;
/// The longest wait between two tries for what a feed lacks: while its topic
/// streams and the request got no answer (the API is there, so this is a
/// blip), and otherwise (an answer that was an error is likely to be the
/// same next time).
const RETRY_STREAMING: Duration = Duration::from_secs(30);
const RETRY_LONG: Duration = Duration::from_secs(5 * 60);
/// The failures a request with no answer counts for more while the topic
/// does not stream: the first wait is then a minute. Nobody is likely to be
/// there, and the stream coming back asks at once; this is for a network
/// that lets requests through and no socket.
const CUT_COUNTS: u32 = 6;
/// How long after a bar closes an exchange that streams no candles is asked
/// for it, and the shortest time between two such requests.
const SETTLES: f64 = 3.0;
const ASKED_EVERY: f64 = 60.0;

/// What tells a feed of the bar forming.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Live {
    /// The exchange's stream of candles.
    Candles,
    /// Its trades: it streams no candles, but has them.
    Trades,
    /// Its trades, which are all there is of these bars.
    TradesAlone,
}

/// One bar, as Ferris's unified candle shape gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candle {
    /// When the bar opened, in whole Unix seconds.
    pub time: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// What traded in it, when the venue says.
    pub volume: Option<f64>,
}

impl Candle {
    /// Reads one bar as the old app did: `[time, open, high, low, close,
    /// volume]`, or an object with those members (`timestamp`, `time` or
    /// `t`; `open` or `o`; ...), numbers or numeric text. The time is
    /// seconds or milliseconds; the high and low are widened to hold the
    /// open and close. `None` without a time or any of the four prices.
    pub fn from_value(value: &Value) -> Option<Self> {
        let number = |value: Option<&Value>| {
            match value? {
                Value::Number(number) => number.as_f64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            }
            .filter(|number: &f64| number.is_finite())
        };
        let [time, open, high, low, close, volume] = match value {
            Value::Array(row) => [0, 1, 2, 3, 4, 5].map(|at| number(row.get(at))),
            Value::Object(bar) => [
                ["timestamp", "time", "t"].as_slice(),
                &["open", "o"],
                &["high", "h"],
                &["low", "l"],
                &["close", "c"],
                &["volume", "v"],
            ]
            .map(|names| names.iter().find_map(|name| number(bar.get(*name)))),
            _ => return None,
        };
        let (time, open, high, low, close) = (time?, open?, high?, low?, close?);
        let seconds = if time > 1e12 { time / 1_000.0 } else { time };
        Some(Self {
            time: seconds.floor(),
            open,
            high: high.max(open).max(close).max(low),
            low: low.min(open).min(close).min(high),
            close,
            volume,
        })
    }
}

/// The bars in a payload: an array, or one under `ohlcv`, `data` or
/// `result`, at the top or inside `data`.
fn bars_in(payload: &Value) -> &[Value] {
    fn list(value: &Value) -> Option<&Vec<Value>> {
        match value {
            Value::Array(list) => Some(list),
            Value::Object(record) => ["ohlcv", "data", "result"]
                .iter()
                .find_map(|name| record.get(*name)?.as_array()),
            _ => None,
        }
    }
    list(payload)
        .or_else(|| list(payload.get("data")?))
        .map_or(&[], Vec::as_slice)
}

/// A payload's bars, oldest first, one per time (the last one given).
pub fn decode(payload: &Value) -> Vec<Candle> {
    let mut bars: Vec<Candle> = bars_in(payload)
        .iter()
        .filter_map(Candle::from_value)
        .collect();
    bars.sort_by(|a, b| a.time.total_cmp(&b.time));
    bars.dedup_by(|later, kept| {
        let repeat = later.time == kept.time;
        if repeat {
            *kept = *later;
        }
        repeat
    });
    bars
}

/// Which bars a feed is asking for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lack {
    /// Every bar from here (Unix seconds) to now.
    Since(f64),
    /// The rest of its lookback, between these.
    Between(f64, f64),
}

/// A feed's buffer and status.
#[derive(Default)]
struct State {
    /// The newest bars, oldest first, one per time.
    candles: Vec<Candle>,
    /// How many bars were added after the newest one so far.
    appended: u64,
    /// The first history has not answered yet.
    loading: bool,
    /// The first history could not be fetched yet.
    history_failed: bool,
    /// The market's exchange publishes no history: it is not asked for.
    denied: bool,
    /// The server refused the topic, or it could not be made.
    failed: bool,
    older: Older,
    /// A lease reads the history (not only the bar forming).
    wanted: bool,
    /// The first history's newest bars are still to come, from here.
    recent: Option<f64>,
    /// The rest of the lookback is still to come, between these.
    rest: Option<(f64, f64)>,
    /// The app's last run's bars, until the first history says whether they
    /// are the same series.
    last_run: Vec<Candle>,
    /// The bars that opened from here on may be missing or lack their last
    /// prints: when the newest one opened as the stream was cut, or as its
    /// history was asked for.
    open: Option<f64>,
    /// The topic streams: the server took it, on the connection there is.
    streaming: bool,
    /// The oldest bar the stream has sent since it last began.
    live_from: Option<f64>,
    /// How often the stream was cut so far.
    cuts: u64,
    /// The stream is one of trades, which make its live bars; what it knows
    /// of them.
    by_trades: bool,
    prints: Prints,
}

impl State {
    /// Sets out for the first history at `now` (Unix seconds), `lookback`
    /// bars `step` long, given the `last_run`'s: the newest bars, or only
    /// those since the last run's when they are fewer, then the rest.
    fn begin(&mut self, last_run: Vec<Candle>, now: f64, step: f64, lookback: u32) {
        let back = |bars: u32| now - step * f64::from(bars);
        let (oldest, newest) = (back(lookback), back(lookback.min(RECENT)));
        let since = last_run.last().map_or(newest, |last| {
            newest.max(last.time - step * f64::from(last_run::OVERLAP))
        });
        self.recent = Some(since);
        self.rest = (oldest < since).then_some((oldest, since - 1.0));
        self.last_run = last_run;
    }

    /// The first history's newest `bars`, asked for from `since` on, are
    /// there: the last run's before them are kept if they are the same
    /// series, and let go if not.
    fn join(&mut self, since: f64, bars: &[Candle], step: f64) {
        let mut older = std::mem::take(&mut self.last_run);
        let Some(last) = older.last().map(|bar| bar.time) else {
            return;
        };
        let joins = last_run::joins(&older, bars);
        // The API's say of every bar asked for, and of one it leaves out.
        older.truncate(older.partition_point(|bar| bar.time < since));
        if let Some(first) = older.first().map(|bar| bar.time).filter(|_| joins) {
            self.rest = self
                .rest
                .map(|(oldest, _)| (oldest, first - 1.0))
                .filter(|(oldest, until)| until - oldest >= step);
            self.fill(older, false);
        }
        // A view was looking at the last run's.
        let before = self.candles.partition_point(|bar| bar.time <= last);
        self.appended = (self.candles.len() - before) as u64;
    }

    /// Whether the last run's bars are what there is to see: until the first
    /// history, unless that failed and there are live ones.
    fn shows_last_run(&self) -> bool {
        !self.last_run.is_empty() && (self.candles.is_empty() || !self.history_failed)
    }

    /// The newest bars, `most` at most, that had closed by `now` (Unix
    /// seconds) and lack nothing; none before the first history. The newest
    /// of all is not among them, whatever its time: this machine's clock may
    /// be ahead of the venue's, and only a later bar says that it closed.
    fn closed(&self, now: f64, step: f64, most: usize) -> &[Candle] {
        if !self.wanted || self.loading || self.recent.is_some() {
            return &[];
        }
        let doubt = self.open.unwrap_or(f64::INFINITY);
        let end = self
            .candles
            .partition_point(|bar| bar.time < doubt && bar.time + step <= now);
        let end = end.min(self.candles.len().saturating_sub(1));
        &self.candles[end.saturating_sub(most)..end]
    }

    /// The stream was cut: what comes after the newest bar is not heard.
    fn cut(&mut self) {
        self.streaming = false;
        self.live_from = None;
        self.cuts += 1;
        if let Some(newest) = self.candles.last().map(|bar| bar.time) {
            self.open = Some(self.open.map_or(newest, |open| open.min(newest)));
        }
    }

    /// The stream sent `bars` (oldest first). True when they are its first
    /// since it began: they say whether anything was missed before them.
    fn heard(&mut self, bars: &[Candle]) -> bool {
        let Some(oldest) = bars.first().map(|bar| bar.time) else {
            return false;
        };
        let first = self.live_from.is_none();
        self.live_from = Some(self.live_from.map_or(oldest, |from| from.min(oldest)));
        // Still the bar in doubt, whole: a live bar is all of it so far.
        if self.open.is_some_and(|open| open >= oldest) {
            self.open = None;
        }
        first
    }

    /// What to ask for next at `now` (Unix seconds), bars being `step` long:
    /// the newest bars first.
    fn lack(&self, now: f64, step: f64) -> Option<Lack> {
        if !self.wanted || self.denied {
            return None;
        }
        if let Some(recent) = self.recent {
            return Some(Lack::Since(
                self.open.map_or(recent, |open| open.min(recent)),
            ));
        }
        // Not before the stream is back: until then the hole still grows.
        let missed = self.open.filter(|open| {
            if self.by_trades {
                return self.prints.due;
            }
            let later = match self.live_from {
                Some(live) => live > *open,
                None => now >= open + step,
            };
            self.streaming && later
        });
        missed
            .map(Lack::Since)
            .or_else(|| self.rest.map(|(from, to)| Lack::Between(from, to)))
    }

    /// Takes the `bars` fetched for `lack`, asked for as `asked` says;
    /// `whole`: all of them, else there are more after the newest.
    fn fetched(&mut self, lack: Lack, bars: Vec<Candle>, whole: bool, asked: Asked, step: f64) {
        let newest = bars.last().map(|bar| bar.time);
        let forming = bars
            .iter()
            .map(|bar| bar.time)
            .find(|at| at + step > asked.at);
        match lack {
            Lack::Between(..) => {
                self.fill(bars, false);
                self.rest = self
                    .rest
                    .filter(|_| !whole)
                    .zip(newest)
                    .map(|((_, to), newest)| (newest + step, to));
            }
            Lack::Since(_) => {
                // Cut since it was asked: what it brings may be older than
                // what the stream said last, and what is in doubt stays so.
                let current = asked.cuts == self.cuts || self.by_trades;
                let since = self.recent.take();
                let joining = since.filter(|_| !self.last_run.is_empty());
                let said = joining.map(|since| (since, bars.clone()));
                self.fill(bars, current);
                if let Some((since, bars)) = said {
                    self.join(since, &bars, step);
                }
                self.loading = false;
                self.history_failed = false;
                if self.by_trades {
                    // The newest one given is asked for again: it may not
                    // have closed.
                    self.open = newest.or(self.open).or(Some(asked.at));
                    self.prints
                        .given(newest, asked.traded.unwrap_or(asked.at), whole);
                    return;
                }
                if !current {
                    let reached = newest.unwrap_or(asked.at);
                    self.open = Some(self.open.map_or(reached, |open| open.min(reached)));
                    return;
                }
                let doubt = match (whole, forming) {
                    (false, _) => newest,
                    (true, Some(forming)) => Some(forming),
                    // Quiet since: the stream says what came after, unless
                    // it did not stream yet.
                    (true, None) => (!asked.streamed).then_some(asked.at),
                };
                self.open = doubt.filter(|at| self.live_from.is_none_or(|live| *at < live));
            }
        }
    }

    /// Takes a live bar: it replaces the kept bar of its time, else goes in
    /// time order. True when anything changed.
    fn upsert(&mut self, candle: Candle) -> bool {
        let at = self.candles.partition_point(|kept| kept.time < candle.time);
        match self.candles.get_mut(at) {
            Some(kept) if kept.time == candle.time => {
                if *kept == candle {
                    return false;
                }
                *kept = candle;
            }
            _ => {
                if at == self.candles.len() {
                    self.appended += 1;
                }
                self.candles.insert(at, candle);
                self.trim();
            }
        }
        true
    }

    /// Takes fetched bars (oldest first, one per time): each fills a time
    /// nothing is kept for. Where one is kept already it stays, unless the
    /// fetched ones are `newer` than what the stream said before it was cut:
    /// then only what it has sent since is, and a bar that holds less volume
    /// than the kept one (it only grows) is an older picture of it, unless
    /// trades made that one. True when any bar was added or replaced.
    fn fill(&mut self, fetched: Vec<Candle>, newer: bool) -> bool {
        let before = self.candles.len();
        let mut kept = std::mem::take(&mut self.candles).into_iter().peekable();
        let mut fetched = fetched.into_iter().peekable();
        let mut merged = Vec::with_capacity(before + fetched.len());
        let (mut replaced, mut older) = (false, 0);
        loop {
            match (kept.peek(), fetched.peek()) {
                (Some(bar), Some(new)) if new.time == bar.time => {
                    let live = self.live_from.is_some_and(|from| bar.time >= from);
                    let shrunk = !self.by_trades
                        && matches!((new.volume, bar.volume), (Some(a), Some(b)) if a < b);
                    let better = newer && !live && !shrunk && new != bar;
                    replaced |= better;
                    let (old, new) = (kept.next(), fetched.next());
                    merged.extend(if better { new } else { old });
                }
                (Some(bar), Some(new)) if new.time < bar.time => {
                    // In front of every kept bar: a view looking at one
                    // stays where it is.
                    older += u64::from(kept.len() == before);
                    merged.extend(fetched.next());
                }
                (Some(_), _) => merged.extend(kept.next()),
                (None, Some(_)) => merged.extend(fetched.next()),
                (None, None) => break,
            }
        }
        let added = merged.len() - before;
        if before > 0 {
            self.appended += added as u64 - older;
        }
        self.candles = merged;
        self.trim();
        replaced || added > 0
    }

    /// Drops the oldest bars beyond [`MAX_CANDLES`].
    fn trim(&mut self) {
        let extra = self.candles.len().saturating_sub(MAX_CANDLES);
        self.candles.drain(..extra);
        if extra > 0 {
            self.older.abandon();
        }
    }
}

/// What tells a feed from another: its market, its timeframe, and what tells
/// of its forming bar.
type Key = (MarketKey, Timeframe, Live);
/// A market and timeframe's feed, shared by its leases.
type Feed = FeedNode<Key, Bars>;

/// What a feed keeps: its market and timeframe, its buffer and status, and
/// what streams into them.
struct Bars {
    ferris: Ferris,
    market: MarketSelection,
    timeframe: Timeframe,
    live: Live,
    state: RefCell<State>,
    subscription: RefCell<Option<super::Subscription>>,
    /// The trades its live bars are made of, where they are, and the newest
    /// one taken in, by its arrival number.
    trades: RefCell<Option<TradeFeed>>,
    taken: Cell<Option<u64>>,
    /// The task that asks for each bar those made once it closed.
    closing: RefCell<Option<TaskHandle>>,
    /// The task that asks for what the feed lacks, and what it is at.
    asking: RefCell<Option<TaskHandle>>,
    work: Cell<Work>,
    /// How far back each lease wants its bars.
    wants: RefCell<Vec<Weak<Cell<f64>>>>,
    /// The task that reads what the last run kept.
    recalling: RefCell<Option<TaskHandle>>,
}

/// What the task that asks for what a feed lacks is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Idle,
    /// A request is out, or waits its turn; the stream had been cut so many
    /// times when it was made.
    Asking(u64),
    /// It failed, and waits to ask again.
    Waiting,
}

impl Bars {
    fn new(ferris: &Ferris, market: &MarketSelection, timeframe: Timeframe, live: Live) -> Self {
        Self {
            ferris: ferris.clone(),
            market: market.clone(),
            timeframe,
            live,
            state: RefCell::new(State {
                by_trades: live != Live::Candles,
                denied: live == Live::TradesAlone,
                ..State::default()
            }),
            subscription: RefCell::new(None),
            trades: RefCell::new(None),
            taken: Cell::new(None),
            closing: RefCell::new(None),
            asking: RefCell::new(None),
            work: Cell::new(Work::Idle),
            wants: RefCell::default(),
            recalling: RefCell::new(None),
        }
    }

    /// What its bars go by on the shelf.
    fn shelved(&self) -> String {
        let name = format!(
            "candles {} {}",
            self.timeframe,
            self.market.identity().as_str()
        );
        self.ferris.shelved(&name)
    }

    fn label(&self) -> String {
        format!(
            "{} {} {}",
            self.market.exchange, self.market.request_symbol, self.timeframe
        )
    }
}

/// The market's `ohlcv` topic at `timeframe`.
fn topic(
    market: &MarketSelection,
    timeframe: Timeframe,
) -> Result<FerrisTopic, crate::data::net::ApiError> {
    let mut topic = market.topic(Channel::Ohlcv)?;
    if let FerrisTopic::Market { params, .. } = &mut topic {
        params.insert("timeframe".to_owned(), json!(timeframe.to_string()));
    }
    Ok(topic)
}

/// Starts a new feed: subscribes to its topic, or to its market's trades. Its
/// history is another matter ([`history`]), which a lease of the bar forming
/// never asks for.
fn start(feed: &Rc<Feed>) {
    let bars = feed.state();
    if bars.live != Live::Candles {
        return follow_trades(feed);
    }
    match topic(&bars.market, bars.timeframe) {
        Ok(topic) => {
            let (on_data, on_phase) = (Rc::downgrade(feed), Rc::downgrade(feed));
            let subscription = bars.ferris.subscribe_with_phase(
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
            *bars.subscription.borrow_mut() = Some(subscription);
        }
        Err(error) => {
            log::error!("Candles: cannot stream {}: {}", bars.label(), error.message);
            bars.state.borrow_mut().failed = true;
        }
    }
}

/// Leases the trades `feed`'s live bars are made of. Where the exchange has
/// the bars too, each is asked for once it closed.
fn follow_trades(feed: &Rc<Feed>) {
    let bars = feed.state();
    let weak = Rc::downgrade(feed);
    let trades = bars.ferris.trades(&bars.market, move || {
        if let Some(feed) = weak.upgrade() {
            take(&feed);
        }
    });
    // What was cut before it began is not missing from it.
    bars.state.borrow_mut().cuts = trades.cuts();
    *bars.trades.borrow_mut() = Some(trades);
    take(feed);
    if bars.live == Live::TradesAlone {
        return;
    }
    let (weak, timeframe) = (Rc::downgrade(feed), bars.timeframe);
    let skipped = (ASKED_EVERY - timeframe.seconds()).max(0.0);
    let closing = TaskHandle::spawn(async move {
        loop {
            let now = unix_ms() / 1_000.0;
            let wait = timeframe.closes(now + skipped) - now + SETTLES;
            timer(Duration::from_secs_f64(wait)).await;
            let Some(feed) = weak.upgrade() else {
                return;
            };
            feed.state().state.borrow_mut().prints.due = true;
            catch_up(&feed);
        }
    });
    *bars.closing.borrow_mut() = Some(closing);
}

/// Takes in the prints that arrived since the last call, and whether they
/// still do.
fn take(feed: &Rc<Feed>) {
    let bars = feed.state();
    let (changed, back) = {
        let trades = bars.trades.borrow();
        let Some(trades) = trades.as_ref() else {
            return;
        };
        let mut state = bars.state.borrow_mut();
        let mut changed = std::mem::replace(&mut state.failed, trades.failed()) != trades.failed();
        state.streaming = trades.streaming();
        let cuts = trades.cuts();
        state.prints.missed |= std::mem::replace(&mut state.cuts, cuts) != cuts;
        // Back after a cut: the exchange has what they missed.
        let back = state.streaming && state.prints.missed && !state.prints.due;
        state.prints.due |= back;
        let taken = bars.taken.get();
        trades.with_rows(|rows| {
            let mut newest = taken;
            for row in rows.iter().filter(|row| Some(row.sequence) > taken) {
                newest = newest.max(Some(row.sequence));
                if let Some(price) = row.trade.candle_price() {
                    let at = row.trade.timestamp / 1_000.0;
                    changed |= state.print(bars.timeframe, at, price, row.trade.amount);
                }
            }
            bars.taken.set(newest);
        });
        (changed, back)
    };
    if back {
        catch_up(feed);
    }
    if changed || back {
        feed.notify();
    }
}

impl Bars {
    /// When the newest print there is printed (Unix seconds).
    fn traded(&self) -> Option<f64> {
        let trades = self.trades.borrow();
        let newest = |rows: &std::collections::VecDeque<Rc<super::TradeRow>>| {
            rows.back().map(|row| row.trade.timestamp / 1_000.0)
        };
        trades.as_ref()?.with_rows(newest)
    }

    /// The exchange gave the bar still forming in place of the one made of
    /// prints: those that came while it was asked are added to it again.
    fn resume_prints(&self, state: &mut State) {
        let (trades, resumes) = (self.trades.borrow(), state.prints.resumes());
        let (Some(trades), Some(bar)) = (trades.as_ref(), resumes) else {
            return;
        };
        trades.with_rows(|rows| {
            for row in rows {
                let at = row.trade.timestamp / 1_000.0;
                if self.timeframe.opens(at) != bar {
                    continue;
                }
                // Taken in already: what is new is for [`take`].
                let known = Some(row.sequence) <= self.taken.get();
                if let Some(price) = row.trade.candle_price().filter(|_| known) {
                    state.print(self.timeframe, at, price, row.trade.amount);
                }
            }
        });
    }
}

/// Now, in whole Unix seconds.
fn now_secs() -> f64 {
    (unix_ms() / 1_000.0).floor()
}

/// Asks for `feed`'s history, unless a lease before this one did: the
/// newest bars, then the rest of the lookback before them, less what the
/// app's last run kept. Run after the feed has subscribed, so the bar
/// forming meanwhile is not lost.
fn history(feed: &Rc<Feed>) {
    let bars = feed.state();
    if bars.live == Live::TradesAlone {
        return;
    }
    {
        let mut state = bars.state.borrow_mut();
        if std::mem::replace(&mut state.wanted, true) {
            return;
        }
        state.loading = true;
    }
    let (step, lookback) = (bars.timeframe.seconds(), bars.timeframe.lookback());
    let (shelf, name) = (bars.ferris.shelf.clone(), bars.shelved());
    let weak = Rc::downgrade(feed);
    let recalling = TaskHandle::spawn(async move {
        let oldest = now_secs() - step * f64::from(lookback);
        let kept = shelf.read(&name, move |kept_at_ms, bytes| {
            last_run::read(bytes, kept_at_ms / 1_000.0, oldest, step)
        });
        let kept = kept.await.unwrap_or_default();
        let Some(feed) = weak.upgrade() else {
            return;
        };
        let draws = !kept.is_empty();
        let mut state = feed.state().state.borrow_mut();
        state.begin(kept, now_secs(), step, lookback);
        drop(state);
        catch_up(&feed);
        if draws {
            feed.notify();
        }
    });
    *bars.recalling.borrow_mut() = Some(recalling);
}

/// Has `feed`'s closed bars kept for the app's next run, as they are when
/// the shelf is written.
fn keep(feed: &Rc<Feed>) {
    let bars = feed.state();
    let weak = Rc::downgrade(feed);
    bars.ferris.shelf.keep(bars.shelved(), move || {
        let feed = weak.upgrade()?;
        let (state, timeframe) = (feed.state().state.borrow(), feed.state().timeframe);
        let most = timeframe.lookback() as usize;
        let closed = state.closed(now_secs(), timeframe.seconds(), most);
        (!closed.is_empty()).then(|| Keep {
            at_ms: unix_ms(),
            bytes: last_run::write(closed),
        })
    });
}

/// Asks for what `feed` lacks until it has it ([`State::lack`]), unless a
/// task does or it lacks nothing.
fn catch_up(feed: &Rc<Feed>) {
    let bars = feed.state();
    let step = bars.timeframe.seconds();
    let lacks = bars.state.borrow().lack(now_secs(), step).is_some();
    if bars.work.get() != Work::Idle || !lacks {
        return;
    }
    bars.work.set(Work::Asking(bars.state.borrow().cuts));
    let weak = Rc::downgrade(feed);
    let (ferris, market) = (bars.ferris.clone(), bars.market.clone());
    let (timeframe, label) = (bars.timeframe, bars.label());
    let task = TaskHandle::spawn(async move {
        let mut failures = 0;
        loop {
            let first = {
                let Some(feed) = weak.upgrade() else {
                    return;
                };
                let state = feed.state().state.borrow();
                state.recent.is_some() && failures == 0
            };
            // A chart just opened is not kept waiting; what many feeds
            // missed at once is asked for one after another.
            if !first {
                ferris.catching_up.turn().await;
            }
            let (lack, asked) = {
                let Some(feed) = weak.upgrade() else {
                    return;
                };
                let bars = feed.state();
                let state = bars.state.borrow();
                // A bar the stream has sent has opened, whatever this
                // machine's clock says.
                let newest = state.candles.last().map_or(0.0, |bar| bar.time);
                let at = now_secs().max(newest);
                let Some(lack) = state.lack(at, step) else {
                    bars.work.set(Work::Idle);
                    return;
                };
                bars.work.set(Work::Asking(state.cuts));
                let asked = Asked {
                    at,
                    cuts: state.cuts,
                    streamed: state.streaming,
                    traded: bars.traded(),
                };
                (lack, asked)
            };
            let (since, until) = match lack {
                // A bar more than is in doubt: a venue may leave out the one
                // that opened just then.
                Lack::Since(since) => (since - step, asked.at + step),
                Lack::Between(since, until) => (since, until),
            };
            let fetched = {
                // Older bars wait for these.
                let _urgent = ferris.history.lanes.urgent(&market.exchange);
                fetch_range(&ferris, &market, timeframe, since, until, &label).await
            };
            let Some(feed) = weak.upgrade() else {
                return;
            };
            let bars = feed.state();
            let (wait, done) = {
                let mut state = bars.state.borrow_mut();
                if fetched.bars.is_empty() && fetched.missing.is_some() {
                    // Only the newest bars' failure is the chart's to say.
                    state.history_failed |= state.recent.is_some();
                    state.loading = false;
                } else {
                    let whole = fetched.missing.is_none() && !fetched.capped;
                    state.fetched(lack, fetched.bars, whole, asked, step);
                    if matches!(lack, Lack::Since(_)) {
                        bars.resume_prints(&mut state);
                    }
                    failures = 0;
                }
                let wait = fetched.missing.map(|missing| {
                    failures += 1;
                    if matches!(missing, Missing::Denied) {
                        state.denied = true;
                        state.last_run.clear();
                    }
                    missing.wait(failures, state.streaming)
                });
                (wait, state.lack(now_secs(), step).is_none())
            };
            if wait.is_none() {
                keep(&feed);
            }
            if done {
                bars.work.set(Work::Idle);
            } else if wait.is_some() {
                bars.work.set(Work::Waiting);
            }
            pursue(&feed);
            feed.notify();
            if done {
                return;
            }
            drop(feed);
            if let Some(wait) = wait {
                timer(wait).await;
            }
        }
    });
    let ended = bars.asking.borrow_mut().replace(task);
    drop(ended);
}

/// The stream speaks: [`catch_up`], and a task that waits to ask again asks
/// now, as does one whose request was made before a cut (its connection may
/// be gone with the socket's).
fn resume(feed: &Rc<Feed>) {
    let bars = feed.state();
    let stale = match bars.work.get() {
        Work::Idle => false,
        Work::Waiting => true,
        Work::Asking(cuts) => cuts != bars.state.borrow().cuts,
    };
    if stale {
        let ended = bars.asking.borrow_mut().take();
        drop(ended);
        bars.work.set(Work::Idle);
    }
    catch_up(feed);
    older::resume(feed);
}

/// Takes in a live frame's bars.
fn receive(feed: &Rc<Feed>, payload: &Value) {
    let (changed, first, closed) = {
        let mut state = feed.state().state.borrow_mut();
        let appended = state.appended;
        // Live data says the topic streams.
        let mut changed = std::mem::replace(&mut state.failed, false);
        let bars = decode(payload);
        let first = state.heard(&bars);
        for candle in bars {
            changed |= state.upsert(candle);
        }
        (changed, first, state.wanted && state.appended != appended)
    };
    // A bar began, so the one before it closed.
    if closed {
        keep(feed);
    }
    // The first bar since a cut says whether there is a hole before it.
    if first {
        resume(feed);
    }
    if changed || first {
        feed.notify();
    }
}

fn phase_changed(feed: &Rc<Feed>, phase: TopicPhase) {
    let bars = feed.state();
    let (changed, back) = {
        let mut state = bars.state.borrow_mut();
        let streamed = state.streaming;
        let failed = match phase {
            TopicPhase::Failed => true,
            TopicPhase::Subscribed | TopicPhase::Live => {
                state.streaming = true;
                false
            }
            _ => state.failed,
        };
        let cut = matches!(
            phase,
            TopicPhase::Connecting | TopicPhase::Subscribing | TopicPhase::Failed
        );
        if cut && streamed {
            state.cut();
        }
        let changed = std::mem::replace(&mut state.failed, failed) != failed;
        (changed, state.streaming && !streamed)
    };
    if back {
        resume(feed);
    }
    if changed || back {
        feed.notify();
    }
}

/// What a `fetchOHLCV` for `market` names: its REST target, except on
/// venues whose candles are told apart by catalog id and product type
/// ([`Venue::candles_by_type`]).
fn rest_target(market: &MarketSelection) -> Option<RestTarget> {
    let mut target = market.rest_target().ok()?;
    if Venue::of(&market.exchange).candles_by_type {
        target.symbol = market
            .market_id
            .clone()
            .unwrap_or_else(|| market.symbol.clone());
        target.params = [("type".to_owned(), json!(market.kind.as_str()))]
            .into_iter()
            .collect();
    }
    Some(target)
}

/// When and how a request for bars was made: at `at` (Unix seconds), the
/// stream having been cut `cuts` times, and streaming or not; where trades
/// are the stream, the newest of them having printed at `traded`.
#[derive(Clone, Copy, Debug)]
struct Asked {
    at: f64,
    cuts: u64,
    streamed: bool,
    traded: Option<f64>,
}

/// A range's bars, oldest first: all of them, unless `missing` or `capped`.
struct Fetched {
    bars: Vec<Candle>,
    /// Why those after the newest did not come.
    missing: Option<Missing>,
    /// There are more than [`MAX_REPLIES`] replies hold.
    capped: bool,
}

/// Why a range's bars did not come.
#[derive(Debug)]
enum Missing {
    /// Its venue publishes no candle history.
    Denied,
    /// The request failed; `outage`: with no answer at all.
    Failed { outage: bool },
}

impl Missing {
    /// How long after its `failures`th failure in a row to ask again, while
    /// the feed's topic streams or not.
    fn wait(&self, failures: u32, streaming: bool) -> Duration {
        match (self, streaming) {
            (Self::Failed { outage: true }, true) => backoff(failures, RETRY_STREAMING),
            (Self::Failed { outage: true }, false) => backoff(failures + CUT_COUNTS, RETRY_LONG),
            _ => backoff(failures, RETRY_LONG),
        }
    }
}

impl From<&ApiError> for Missing {
    fn from(error: &ApiError) -> Self {
        Self::Failed {
            outage: error.is_outage(),
        }
    }
}

/// `market`'s bars that opened from `since` to `until` (Unix seconds),
/// oldest first, whatever a reply's cap: while a reply stops short of
/// `until`, the range is asked for again from the bar after its newest (at
/// most [`MAX_REPLIES`] times). A failure keeps what came before it.
async fn fetch_range(
    ferris: &Ferris,
    market: &MarketSelection,
    timeframe: Timeframe,
    since: f64,
    until: f64,
    label: &str,
) -> Fetched {
    let step = timeframe.seconds();
    let mut bars: Vec<Candle> = Vec::new();
    let (mut missing, mut capped) = (None, true);
    let (mut from, mut held) = (since, None);
    for _ in 0..MAX_REPLIES {
        let reply = fetch(ferris, market, timeframe, from, until, label)
            .await
            .unwrap_or_else(|why| {
                missing = Some(why);
                Vec::new()
            });
        let newest = reply.last().map(|bar| bar.time);
        // More came after the reply before it: that was all one holds.
        if let Some(held) = held.replace(reply.len()).filter(|_| !reply.is_empty()) {
            ferris.history.held(&market.exchange, held);
        }
        bars.extend(reply);
        // The forming bar may not be served yet, nor a quiet minute's.
        match newest.filter(|newest| *newest < until - 3.0 * step) {
            Some(newest) => from = newest + step,
            None => {
                capped = false;
                break;
            }
        }
    }
    Fetched {
        bars,
        missing,
        capped,
    }
}

/// One reply's bars of `market` that opened from `since` to `until` (Unix
/// seconds), oldest first. A failed request is logged.
async fn fetch(
    ferris: &Ferris,
    market: &MarketSelection,
    timeframe: Timeframe,
    since: f64,
    until: f64,
    label: &str,
) -> Result<Vec<Candle>, Missing> {
    let candles = Requirement::snapshot(Operation::FetchOhlcv);
    let refused = ferris.refuses(candles, &market.exchange, market.kind.product());
    if refused.await {
        return Err(Missing::Denied);
    }
    let RestTarget {
        exchange,
        symbol,
        params,
    } = rest_target(market).ok_or(Missing::Denied)?;
    // `since` and `until` are request bounds, not market params: venues
    // such as Phoenix reject them inside `params`.
    let wanted = ((until - since) / timeframe.seconds()).ceil() + 10.0;
    let body = json!({
        "exchange": exchange,
        "symbol": symbol,
        "timeframe": timeframe.to_string(),
        "since": (since * 1_000.0) as i64,
        "until": (until * 1_000.0) as i64,
        "limit": wanted.clamp(50.0, 5_000.0) as u32,
        "params": params,
    });
    match ferris.request::<Value>(Operation::FetchOhlcv, &body).await {
        Ok(payload) => Ok(decode(&payload)
            .into_iter()
            .filter(|bar| bar.time >= since && bar.time <= until)
            .collect()),
        Err(error) => {
            log::warn!(
                "Candles: no history for {label} ({}: {})",
                error.code,
                error.message
            );
            Err(Missing::from(&error))
        }
    }
}

/// A lease on the bars an exchange gives of a market at one timeframe, or its
/// trades make, which a [`CandleFeed`]'s are made of. The last lease dropping
/// ends the feed.
struct BarFeed {
    lease: FeedLease<Key, Bars>,
    want: Want,
}

impl BarFeed {
    /// A lease on `market`'s shared feed at `timeframe` with its forming bar
    /// from `live`, started if no lease holds it. No history is asked for
    /// until [`Self::want_history`].
    fn lease(
        ferris: &Ferris,
        market: &MarketSelection,
        timeframe: Timeframe,
        live: Live,
        on_change: impl Fn() + 'static,
    ) -> Self {
        let lease = ferris.feeds.hub::<Key, Bars>().lease(
            (market.identity(), timeframe, live),
            || Bars::new(ferris, market, timeframe, live),
            start,
            on_change,
        );
        let want: Want = Rc::new(Cell::new(f64::INFINITY));
        let wants = &lease.state().wants;
        wants.borrow_mut().push(Rc::downgrade(&want));
        Self { lease, want }
    }

    /// Asks for its history, if no lease before did.
    fn want_history(&self) {
        history(self.lease.node());
    }

    /// Whether no bar older than its oldest will come: the venue has none, or
    /// none is asked for.
    fn whole(&self) -> bool {
        let state = self.state();
        !state.wanted || state.denied || state.history_failed || state.older.exhausted()
    }

    fn state(&self) -> std::cell::Ref<'_, State> {
        self.lease.state().state.borrow()
    }

    /// The bars kept, oldest first.
    pub fn with_candles<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        f(&self.state().candles)
    }

    /// The bars to draw, oldest first: [`Self::with_candles`]'s, or the app's
    /// last run's while they are all there is ([`Self::of_last_run`]).
    pub fn with_shown<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        let state = self.state();
        f(if state.shows_last_run() {
            &state.last_run
        } else {
            &state.candles
        })
    }

    /// The bars to draw are the app's last run's, which closed before it
    /// ended: nothing of them is the market now, and whoever draws them says
    /// so.
    pub fn of_last_run(&self) -> bool {
        self.state().shows_last_run()
    }

    /// How many bars were ever added after the newest: what a view looking
    /// at older bars moves by to stay on them.
    pub fn appended(&self) -> u64 {
        let state = self.state();
        if state.shows_last_run() {
            0
        } else {
            state.appended
        }
    }

    /// Waiting for its first history.
    pub fn loading(&self) -> bool {
        self.state().loading
    }

    /// Its first history could not be fetched; live bars still arrive.
    /// Unless [`Self::history_denied`], it is asked for again until it comes.
    pub fn history_failed(&self) -> bool {
        self.state().history_failed
    }

    /// Its exchange publishes no history of the market.
    pub fn history_denied(&self) -> bool {
        self.state().denied
    }

    /// It streams again after a cut, and the bars it missed are still being
    /// fetched: there may be a hole among those kept.
    pub fn catching_up(&self) -> bool {
        let state = self.state();
        let bars = self.lease.state();
        // A bar asked for because it closed is no hole.
        state.recent.is_none()
            && (!state.by_trades || state.prints.missed)
            && bars.work.get() != Work::Idle
            && matches!(
                state.lack(now_secs(), bars.timeframe.seconds()),
                Some(Lack::Since(_))
            )
    }

    /// The server refused its topic, or it could not be asked for.
    pub fn failed(&self) -> bool {
        self.state().failed
    }

    /// Older bars are on their way.
    pub fn loading_older(&self) -> bool {
        self.state().older.asking()
    }

    /// Wants the bars from `goal` (Unix seconds) on, infinity for none,
    /// instead of those it wanted before ([`CandleFeed::want_older`]).
    fn want_since(&self, goal: f64) {
        self.want.set(goal);
        pursue(self.lease.node());
    }
}

impl Drop for BarFeed {
    /// What it alone wanted is not asked for any further.
    fn drop(&mut self) {
        self.want.set(f64::INFINITY);
        pursue(self.lease.node());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(time: f64, close: f64) -> Candle {
        Candle {
            time,
            open: close,
            high: close,
            low: close,
            close,
            volume: None,
        }
    }

    fn state(candles: Vec<Candle>) -> State {
        State {
            candles,
            ..State::default()
        }
    }

    #[test]
    fn bars_read_from_rows_and_objects() {
        let row = json!([
            1_794_626_580_000_i64,
            "67405.9",
            67400.0,
            67353.7,
            67359.6,
            21.7
        ]);
        let candle = Candle::from_value(&row).expect("a row is a bar");
        assert_eq!(candle.time, 1_794_626_580.0);
        // The high is widened to hold the open.
        assert_eq!((candle.open, candle.high), (67405.9, 67405.9));
        assert_eq!(candle.volume, Some(21.7));

        let object = json!({"t": 1_794_626_580, "o": 1, "h": 3, "l": 0.5, "c": 2});
        let candle = Candle::from_value(&object).expect("an object is a bar");
        assert_eq!(
            (candle.time, candle.low, candle.close),
            (1_794_626_580.0, 0.5, 2.0)
        );
        assert_eq!(candle.volume, None);

        assert_eq!(Candle::from_value(&json!([1, 2, 3, 4])), None);
        assert_eq!(Candle::from_value(&json!([1, 2, "", 4, 5])), None);
    }

    #[test]
    fn payloads_decode_sorted_one_bar_per_time() {
        let payload =
            json!({"data": {"ohlcv": [[120, 1, 1, 1, 1], [60, 2, 2, 2, 2], [120, 3, 3, 3, 3]]}});
        let bars = decode(&payload);
        assert_eq!(bars.len(), 2);
        assert_eq!((bars[0].time, bars[0].close), (60.0, 2.0));
        assert_eq!((bars[1].time, bars[1].close), (120.0, 3.0));
        assert!(decode(&json!({"data": "none"})).is_empty());
    }

    #[test]
    fn live_bars_replace_their_time_and_history_only_fills() {
        let mut state = state(vec![bar(120.0, 5.0)]);
        // The forming bar updates in place; a new bar is appended.
        assert!(state.upsert(bar(120.0, 6.0)));
        assert!(!state.upsert(bar(120.0, 6.0)));
        assert!(state.upsert(bar(180.0, 7.0)));
        assert_eq!(state.appended, 1);
        // History fills the times before and between, never a kept one.
        assert!(state.fill(
            vec![bar(60.0, 1.0), bar(120.0, 1.0), bar(150.0, 2.0)],
            false
        ));
        let closes: Vec<_> = state
            .candles
            .iter()
            .map(|bar| (bar.time, bar.close))
            .collect();
        assert_eq!(
            closes,
            [(60.0, 1.0), (120.0, 6.0), (150.0, 2.0), (180.0, 7.0)]
        );
        // One among the kept bars moves those before it further from the
        // newest; one in front of them all moves none.
        assert_eq!(state.appended, 2);
        assert!(!state.fill(vec![bar(60.0, 9.0)], false));
        // A bar after the newest counts as appended.
        assert!(state.fill(vec![bar(240.0, 8.0)], false));
        assert_eq!(state.appended, 3);
    }

    #[test]
    fn a_newer_fetch_replaces_only_what_the_stream_has_not_said_since() {
        let sized = |time: f64, close: f64, volume: f64| Candle {
            volume: Some(volume),
            ..bar(time, close)
        };
        let mut state = state(vec![
            sized(60.0, 1.0, 9.0),
            sized(120.0, 2.0, 5.0),
            sized(240.0, 4.0, 1.0),
        ]);
        state.live_from = Some(240.0);
        let fetched = vec![
            // An older picture of a bar kept whole.
            sized(60.0, 1.5, 8.0),
            // The bar the cut left unfinished, finished.
            sized(120.0, 2.5, 7.0),
            sized(180.0, 3.0, 6.0),
            // The bar forming, which the stream has spoken of since.
            sized(240.0, 3.5, 2.0),
        ];
        assert!(state.fill(fetched, true));
        let closes: Vec<_> = state.candles.iter().map(|bar| bar.close).collect();
        assert_eq!(closes, [1.0, 2.5, 3.0, 4.0]);
    }

    #[test]
    fn the_oldest_bars_go_beyond_the_bound() {
        let mut state = state((0..MAX_CANDLES).map(|at| bar(at as f64, 1.0)).collect());
        assert!(state.upsert(bar(MAX_CANDLES as f64, 2.0)));
        assert_eq!(state.candles.len(), MAX_CANDLES);
        assert_eq!(state.candles[0].time, 1.0);
    }
}
