//! An order book feed over a scripted Ferris: how its topic is asked for,
//! what each frame makes of the book, and what its status says.
//!
//! The test and the app's root run on different threads, so the app finds
//! its [`Script`] by an id the test puts in its storage ([`RENDEZVOUS`]).

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use nsh_core::{prelude::*, storage::Storage, time::Clock};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubRoute};
use serde_json::{Value, json};

use super::OrderBook;
use crate::{
    data::{
        DataServices,
        ferris::{FerrisConfig, MarketSelection},
        net::{FeedState, ScriptedSocket},
    },
    widgets::common::ferris_bench::{FERRIS, answer},
};

const RENDEZVOUS: &str = "lattice.test.book";

/// What the app's feed showed at each change, and its topic's lateness.
type Seen = Arc<Mutex<Vec<(Option<OrderBook>, Option<Duration>)>>>;

#[derive(Clone)]
struct Script {
    id: String,
    socket: ScriptedSocket,
    seen: Seen,
}

static SCRIPTS: Mutex<Vec<Script>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

#[component]
fn Harness() -> impl IntoElement {
    let id = Storage::get_item(RENDEZVOUS).expect("the test names its script");
    let script = {
        let scripts = SCRIPTS.lock().unwrap();
        let found = scripts.iter().find(|script| script.id == id);
        found.expect("the test's script is listed").clone()
    };
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        transport: Some(script.socket.transport()),
        ..FerrisConfig::production()
    });
    let ferris = services.ferris;
    let feed = std::rc::Rc::new(std::cell::OnceCell::<super::OrderBookFeed>::new());
    let lease = {
        let (feed, sources) = (std::rc::Rc::downgrade(&feed), ferris.clone());
        ferris.order_book(&MarketSelection::bybit_btc_usdt(), 200, move || {
            let Some(feed) = feed.upgrade() else { return };
            let behind = sources.sources()[0]
                .feeds
                .iter()
                .find_map(|topic| match topic.state {
                    FeedState::Topic { behind, .. } => behind,
                    FeedState::Request { .. } => None,
                });
            let book = feed.get().and_then(super::OrderBookFeed::book);
            let book = book.map(|book| OrderBook::clone(&book));
            script.seen.lock().unwrap().push((book, behind));
        })
    };
    assert!(feed.set(lease).is_ok());
    cleanup(move || drop(feed));
    view()
}

struct Bench {
    app: Headless,
    script: Script,
}

impl Bench {
    /// The app with its feed started, over a Ferris whose capabilities say
    /// `orderbook` of Bybit's books, after `delay` of the clock, and which
    /// serves no snapshot.
    fn start(orderbook: Value, delay: Duration) -> Self {
        let none = StubRoute::Handler(Arc::new(|_, reply| {
            answer(reply, 502, &json!({ "code": "X", "message": "none" }));
        }));
        Self::over(orderbook, delay, none)
    }

    /// [`Self::start`] over a Ferris that answers `snapshot`.
    fn over(orderbook: Value, delay: Duration, snapshot: StubRoute) -> Self {
        let script = Script {
            id: NEXT.fetch_add(1, Ordering::Relaxed).to_string(),
            // It answers a ping and nothing else: a book is quiet for as
            // long as a test says.
            socket: ScriptedSocket::new(|frame| {
                let ping = serde_json::from_str::<Value>(frame).is_ok_and(|f| f["op"] == "ping");
                let pong = || json!({ "type": "pong" }).to_string();
                ping.then(pong).into_iter().collect()
            }),
            seen: Arc::default(),
        };
        SCRIPTS.lock().unwrap().push(script.clone());
        let clock = Clock::manual(SystemTime::now());
        let capabilities = json!({ "exchanges": [{ "exchange": "bybit", "features": {
            "realtime": { "orderbook": orderbook },
        } }] });
        let mut said = nsh_testing::StubResponse::default();
        said.status = 200;
        said.delay = delay;
        said.body = serde_json::to_vec(&capabilities).unwrap();
        let network = StubNetwork::new([
            (
                format!("GET {FERRIS}/v1/capabilities"),
                StubRoute::Response(said),
            ),
            (format!("POST {FERRIS}/v1/fetchOrderBook"), snapshot),
        ])
        .with_clock(clock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.storage = Some(MemoryStorage::new([(
            RENDEZVOUS.to_owned(),
            script.id.clone(),
        )]));
        config.network = Some(Arc::new(network));
        config.clock = clock;
        let mut app = Headless::start(config).expect("the app starts");
        app.settle();
        Self { app, script }
    }

    /// Pushes a frame of the topic with `members` beside its `data`.
    fn push(&mut self, members: Value, data: Value) {
        let mut frame = json!({
            "type": "orderbook",
            "topic": { "exchange": "bybit", "symbol": "BTC/USDT:USDT",
                       "params": { "category": "linear", "amountUnit": "base", "levels": 200 } },
            "data": data,
        });
        let members = members.as_object().unwrap().clone();
        frame.as_object_mut().unwrap().extend(members);
        self.script.socket.push(frame.to_string());
        self.app.settle();
    }

    fn whole(&mut self, revision: u64, bid: f64) {
        self.push(
            json!({ "mode": "snapshot", "revision": revision }),
            json!({ "bids": [[bid, 1]], "asks": [[200, 1]] }),
        );
    }

    /// The best bid's amount becomes `amount`.
    fn delta(&mut self, revision: u64, bid: f64, amount: f64) {
        self.push(
            json!({ "mode": "delta", "previousRevision": revision - 1, "revision": revision }),
            json!({ "bids": [[bid, amount]], "asks": [] }),
        );
    }

    /// The operations sent for the book so far, a subscribe with its mode.
    fn sent(&self) -> Vec<String> {
        self.script
            .socket
            .sent()
            .iter()
            .filter_map(|frame| {
                let frame: Value = serde_json::from_str(frame).unwrap();
                (frame["channel"] == "orderbook").then(|| {
                    let op = frame["op"].as_str().unwrap();
                    match frame["mode"].as_str() {
                        Some(mode) => format!("{op} {mode}"),
                        None => op.to_owned(),
                    }
                })
            })
            .collect()
    }

    /// The best bid's price and amount as last shown.
    fn bid(&self) -> Option<(f64, f64)> {
        let seen = self.script.seen.lock().unwrap();
        let (book, _) = seen.last()?;
        let level = book.as_ref()?.bids.first()?;
        Some((level.price, level.amount))
    }

    fn changes(&self) -> usize {
        self.script.seen.lock().unwrap().len()
    }
}

/// What a Ferris that sends changes says of its books.
fn offered() -> Value {
    json!({ "state": "supported", "supportedProducts": ["perp"],
            "updateModes": ["snapshot", "delta"] })
}

const SOON: Duration = Duration::from_millis(400);

/// What today's Ferris says of its books.
fn whole_only() -> Value {
    json!({ "state": "supported", "supportedProducts": ["perp"] })
}

#[test]
fn a_ferris_that_sends_whole_books_is_asked_as_ever_once_it_said_so() {
    let mut bench = Bench::start(whole_only(), Duration::ZERO);
    // It had not when the feed started, and ignores what it does not know.
    assert_eq!(bench.sent(), ["subscribe delta"]);
    for amount in [1, 2, 3] {
        bench.push(json!({}), json!({ "bids": [[100, amount]], "asks": [] }));
        assert_eq!(bench.bid(), Some((100.0, f64::from(amount))));
    }
    bench.script.socket.sever();
    bench.app.settle();
    bench.app.run_for(Duration::from_secs(2)).unwrap();
    assert_eq!(bench.sent(), ["subscribe delta", "subscribe"]);
    bench.push(json!({}), json!({ "bids": [[100, 9]], "asks": [] }));
    assert_eq!(bench.bid(), Some((100.0, 9.0)));
    assert_eq!(bench.sent().len(), 2);
}

/// The refusal of the bench's topic.
fn refusal(code: &str) -> String {
    json!({
        "type": "error", "code": code, "message": "no", "channel": "orderbook",
        "topic": { "exchange": "bybit", "symbol": "BTC/USDT:USDT",
                   "params": { "category": "linear", "amountUnit": "base", "levels": 200 } },
    })
    .to_string()
}

#[test]
fn a_ferris_that_refuses_a_book_as_changes_is_asked_once_more_without() {
    // The capabilities do not answer while this runs.
    let mut bench = Bench::start(whole_only(), Duration::from_secs(3_600));
    assert_eq!(bench.sent(), ["subscribe delta"]);
    bench.script.socket.push(refusal("INVALID_COMMAND"));
    bench.app.settle();
    let asked = ["subscribe delta", "unsubscribe", "subscribe"];
    assert_eq!(bench.sent(), asked);
    // The topic was never subscribed, so its unsubscribe is refused too.
    bench.script.socket.push(refusal("NOT_SUBSCRIBED"));
    bench.app.settle();
    bench.push(json!({}), json!({ "bids": [[100, 5]], "asks": [] }));
    assert_eq!(bench.bid(), Some((100.0, 5.0)));
    assert_eq!(bench.sent(), asked);
}

#[test]
fn a_refused_books_snapshot_does_not_pass_for_the_live_book() {
    // It comes before the refusal, then after it.
    for delay in [Duration::ZERO, SOON] {
        let mut snapshot = nsh_testing::StubResponse::default();
        snapshot.status = 200;
        snapshot.delay = delay;
        snapshot.body = serde_json::to_vec(&json!({ "bids": [[99, 1]], "asks": [] })).unwrap();
        let snapshot = StubRoute::Response(snapshot);
        let mut bench = Bench::over(offered(), Duration::ZERO, snapshot);
        assert_eq!(bench.bid(), delay.is_zero().then_some((99.0, 1.0)));
        bench.script.socket.push(refusal("INVALID_TOPIC"));
        bench.app.settle();
        bench.app.run_for(SOON * 2).unwrap();
        assert_eq!(bench.bid(), None, "{delay:?}");
    }
}

#[test]
fn a_book_asked_for_whole_is_asked_for_again_once_changes_are_offered() {
    let mut bench = Bench::start(offered(), SOON);
    let before = bench.app.clock().now();
    bench.script.socket.push(refusal("UPSTREAM_ERROR"));
    bench.app.settle();
    let plain = json!({ "bids": [[100, 1]], "asks": [] });
    bench.push(json!({}), plain.clone());
    assert_eq!(bench.bid(), Some((100.0, 1.0)));
    assert_eq!(bench.sent().last().unwrap(), "subscribe");
    let sent = bench.sent().len();
    let left = SOON.saturating_sub(bench.app.clock().now() - before);
    bench.app.run_for(left + SOON).unwrap();
    bench.push(json!({}), plain.clone());
    assert_eq!(bench.sent()[sent..], ["unsubscribe", "subscribe delta"]);
    // The book stays while the first of the new topic is on its way, and
    // one that comes whole again asks nothing more.
    bench.push(json!({}), plain);
    assert_eq!(bench.bid(), Some((100.0, 1.0)));
    bench.whole(1, 101.0);
    bench.delta(2, 101.0, 7.0);
    assert_eq!(bench.bid(), Some((101.0, 7.0)));
    assert_eq!(bench.sent().len(), sent + 2);
}

/// A bench whose topic streams changes.
fn streaming() -> Bench {
    let mut bench = Bench::start(offered(), Duration::ZERO);
    assert_eq!(bench.sent(), ["subscribe delta"]);
    bench.whole(1, 100.0);
    bench.delta(2, 100.0, 2.0);
    assert_eq!(bench.bid(), Some((100.0, 2.0)));
    bench
}

#[test]
fn a_change_that_does_not_fit_asks_once_for_the_book_afresh_and_shows_nothing() {
    let mut bench = streaming();
    let (sent, changes) = (bench.sent().len(), bench.changes());
    // One is missing; the rest of the old topic is still on its way.
    bench.delta(4, 100.0, 40.0);
    bench.delta(5, 100.0, 50.0);
    bench.delta(3, 100.0, 30.0);
    assert_eq!(bench.sent()[sent..], ["unsubscribe", "subscribe delta"]);
    assert_eq!(bench.bid(), Some((100.0, 2.0)));
    assert_eq!(bench.changes(), changes);
    // The new topic counts from one again.
    bench.whole(1, 102.0);
    bench.delta(2, 102.0, 9.0);
    assert_eq!(bench.bid(), Some((102.0, 9.0)));
    assert_eq!(bench.sent().len(), sent + 2);
}

#[test]
fn a_new_connection_starts_with_a_whole_book() {
    let mut bench = streaming();
    bench.script.socket.sever();
    bench.app.settle();
    bench.app.run_for(Duration::from_secs(2)).unwrap();
    assert_eq!(bench.script.socket.connections(), 2);
    assert_eq!(bench.sent().last().unwrap(), "subscribe delta");
    let sent = bench.sent().len();
    // The old connection's revisions mean nothing here.
    bench.delta(3, 100.0, 33.0);
    assert_eq!(bench.bid(), Some((100.0, 2.0)));
    bench.whole(1, 103.0);
    bench.delta(2, 103.0, 4.0);
    assert_eq!(bench.bid(), Some((103.0, 4.0)));
    assert_eq!(bench.sent().len(), sent);
}

#[test]
fn a_book_that_comes_seconds_late_says_so_in_its_topics_status() {
    let mut bench = streaming();
    let made = 1_700_000_000_000_u64;
    let behind = |bench: &Bench| {
        let seen = bench.script.seen.lock().unwrap();
        seen.last().unwrap().1.map(|behind| behind.as_secs())
    };
    let from = bench.app.clock().now();
    let mut show = |revision: u64, made_s: u64, came_s: u64| {
        let gone = bench.app.clock().now() - from;
        let left = Duration::from_secs(came_s).saturating_sub(gone);
        bench.app.run_for(left).unwrap();
        bench.push(
            json!({ "mode": "delta", "previousRevision": revision - 1, "revision": revision }),
            json!({ "bids": [], "asks": [], "timestamp": made + made_s * 1_000 }),
        );
        behind(&bench)
    };
    assert_eq!(show(3, 0, 1), None);
    assert_eq!(show(4, 5, 6), None);
    assert!(matches!(show(5, 6, 20), Some(12..=13)));
    assert_eq!(show(6, 21, 22), None);
}
