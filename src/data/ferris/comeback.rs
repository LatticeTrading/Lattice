//! What the streaming services do about a network that goes away and comes
//! back, over a Ferris that is not there: its HTTP is the test's stub
//! network and its WebSocket a scripted one, on a clock only the test moves.

mod launch;

use std::{
    collections::BTreeMap,
    path::Path,
    rc::Rc,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use nsh_core::{element::Root, prelude::*, storage::Storage, time::Clock};
use nsh_engine::{CacheLocation, CacheOptions, EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

mod history;

use super::{Candle, FerrisConfig, MarketSelection, Timeframe};
use crate::{
    data::{DataServices, net::ScriptedSocket},
    widgets::common::ferris_bench::{FERRIS, answer},
};

/// When every test begins: the start of a minute, in Unix seconds.
const START: i64 = 1_800_000_000;
/// The storage key an app finds its server by (the app and the test run on
/// different threads).
const RENDEZVOUS: &str = "lattice.test.comeback";

static SERVERS: Mutex<Vec<Server>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The stubbed Ferris and the network to it. Every clone is the same.
#[derive(Clone)]
struct Server {
    id: String,
    /// How many markets the app follows.
    markets: usize,
    socket: ScriptedSocket,
    api: Arc<Mutex<Api>>,
}

/// What its HTTP answers, and what it was asked.
#[derive(Default)]
struct Api {
    offline: bool,
    /// Requests are kept unanswered.
    holding: bool,
    held: Vec<(HttpRequest, StubReply)>,
    /// How many requests to come fail, by their operation.
    failing: BTreeMap<&'static str, usize>,
    /// What is supported of `fetchOHLCV`, if anything is said of it.
    ohlcv: Option<&'static str>,
    /// The perpetuals it lists, by their base; none: it says nothing of
    /// listing any.
    listed: Vec<&'static str>,
    /// Each minute's close and volume, by minutes since [`START`]; those
    /// not here closed at their number, one traded.
    bars: BTreeMap<i64, (f64, f64)>,
    /// The minute the venue's bars go to.
    newest: i64,
    /// The minute they begin at, if they do.
    oldest: Option<i64>,
    /// The bars a reply holds, if not a thousand.
    cap: Option<usize>,
    /// The prints: id, milliseconds since [`START`], price.
    prints: Vec<(String, i64, f64)>,
    /// Every request: its operation and body.
    asked: Vec<(String, Value)>,
}

impl Api {
    fn asked(&self, operation: &str) -> Vec<&Value> {
        let named = self.asked.iter().filter(|(asked, _)| asked == operation);
        named.map(|(_, body)| body).collect()
    }

    /// Answers a request as the server stands now.
    fn answer(&mut self, request: &HttpRequest, reply: StubReply) {
        let operation = request.url.rsplit('/').next().unwrap_or_default();
        let fails = self.failing.get_mut(operation).is_some_and(|left| {
            let fails = *left > 0;
            *left = left.saturating_sub(1);
            fails
        });
        let body = body_of(request);
        let ms = |name: &str| body[name].as_i64().unwrap_or(0) - START * 1_000;
        // The range's second part: it begins well after the start.
        let second = operation == "fetchOHLCV" && ms("since") > 59_000_000;
        let fails = fails
            || second
                && self.failing.get_mut("second").is_some_and(|left| {
                    let fails = *left > 0;
                    *left = left.saturating_sub(1);
                    fails
                });
        if self.offline || fails {
            let mut response = StubResponse::default();
            response.error = Some("offline".to_owned());
            return reply.send(response);
        }
        let said = match operation {
            "capabilities" => {
                let mut features = json!({});
                if let Some(state) = self.ohlcv {
                    features["fetchOhlcv"] =
                        json!({ "state": state, "supportedProducts": ["perp"] });
                }
                if !self.listed.is_empty() {
                    features["fetchMarkets"] =
                        json!({ "state": "supported", "supportedProducts": ["perp"] });
                }
                json!({ "exchanges": [{ "exchange": "bybit", "features": features }] })
            }
            "fetchMarkets" => self
                .listed
                .iter()
                .map(|base| {
                    json!({
                        "symbol": format!("{base}/USDT:USDT"), "base": base, "quote": "USDT",
                        "settle": "USDT", "type": "perp", "active": true, "marketId": base,
                        "info": { "exchangeSymbol": format!("{base}USDT") },
                    })
                })
                .collect(),
            "fetchOHLCV" => ((ms("since") + 59_999).div_euclid(60_000)
                ..=ms("until").div_euclid(60_000).min(self.newest))
                .filter(|at| self.oldest.is_none_or(|oldest| *at >= oldest))
                .take(self.cap.unwrap_or(1_000))
                .map(|at| {
                    let (close, volume) = self.bars.get(&at).copied().unwrap_or((at as f64, 1.0));
                    bar(at, close, volume)
                })
                .collect(),
            "fetchTrades" => self
                .prints
                .iter()
                .rev()
                .take(body["limit"].as_u64().unwrap_or(0) as usize)
                .map(print)
                .collect(),
            _ => json!([]),
        };
        answer(reply, 200, &said);
    }
}

fn body_of(request: &HttpRequest) -> Value {
    match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    }
}

/// The row of the bar `at` minutes after [`START`].
fn bar(at: i64, close: f64, volume: f64) -> Value {
    json!([
        (START + at * 60) * 1_000,
        close,
        close,
        close,
        close,
        volume
    ])
}

fn print((id, at, price): &(String, i64, f64)) -> Value {
    json!({ "id": id, "timestamp": START * 1_000 + at, "price": price, "amount": 1, "side": "buy" })
}

impl Server {
    fn api(&self) -> MutexGuard<'_, Api> {
        self.api.lock().expect("no test panics holding it")
    }

    /// The server of the app whose storage this is.
    fn of_this_app() -> Self {
        let id = Storage::get_item(RENDEZVOUS).expect("the test names its server");
        let servers = SERVERS.lock().unwrap();
        let found = servers.iter().find(|server| server.id == id);
        found.expect("the test's server is listed").clone()
    }

    /// Takes the network away, and what was connected with it.
    fn go_offline(&self) {
        self.api().offline = true;
        self.socket.refuse();
        self.socket.sever();
    }

    fn come_back(&self) {
        self.api().offline = false;
        self.socket.restore(true);
    }

    /// Streams the first market's bar of `at`.
    fn stream_bar(&self, at: i64, close: f64, volume: f64) {
        self.push(
            "ohlcv",
            &json!({ "timeframe": "1m" }),
            &json!([bar(at, close, volume)]),
        );
    }

    fn stream_print(&self, id: &str, at: i64, price: f64) {
        let print = print(&(id.to_owned(), at, price));
        self.push("trades", &json!({}), &json!([print]));
    }

    fn push(&self, channel: &str, more: &Value, data: &Value) {
        let mut params = json!({ "category": "linear" });
        for (name, value) in more.as_object().expect("params") {
            params[name] = value.clone();
        }
        let topic = json!({ "exchange": "bybit", "symbol": symbol(0), "params": params });
        let frame = json!({ "type": channel, "topic": topic, "data": data });
        self.socket.push(frame.to_string());
    }
}

/// What the app calls market number `at`: the first is Bitcoin.
fn symbol(at: usize) -> String {
    match at {
        0 => "BTC/USDT:USDT".to_owned(),
        _ => format!("C{at}/USDT:USDT"),
    }
}

fn market(at: usize) -> MarketSelection {
    MarketSelection {
        request_symbol: symbol(at),
        market_id: None,
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// Acknowledges what the app subscribes.
fn acknowledged(frame: &str) -> Vec<String> {
    let frame: Value = serde_json::from_str(frame).unwrap_or_default();
    if frame["op"] == "ping" {
        return vec![json!({ "type": "pong" }).to_string()];
    }
    let topic = json!({
        "exchange": frame["exchange"], "symbol": frame["symbol"], "params": frame["params"],
    });
    let kind = format!("{}d", frame["op"].as_str().unwrap_or_default());
    vec![
        json!({
            "type": kind, "op": frame["op"], "channel": frame["channel"], "topic": topic,
        })
        .to_string(),
    ]
}

/// The first market's candles, twice (as two widgets lease them), the other
/// markets' once, and the first one's trades: what they hold, in text.
#[component]
fn Following() -> impl IntoElement {
    let server = Server::of_this_app();
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "wss://ferris.test/v1/ws".to_owned(),
        transport: Some(server.socket.transport()),
        ..FerrisConfig::production()
    });
    let told = signal(0_u64);
    let tell = move || told.update(|told| *told += 1);
    let ferris = services.ferris.clone();
    // Watched, as the market directory does.
    let capabilities = ferris.watch_capabilities().release_on_cleanup();
    let first = Rc::new(ferris.candles(&market(0), Timeframe::M1, tell));
    let others: Vec<_> = std::iter::once(0)
        .chain(1..server.markets)
        .map(|at| ferris.candles(&market(at), Timeframe::M1, tell))
        .collect();
    let trades = ferris.trades(&market(0), tell);
    let read = first.clone();
    let bars = move || {
        told.get();
        let newest = read.with_candles(|bars| {
            let last = &bars[bars.len().saturating_sub(8)..];
            last.iter().map(shown).collect::<Vec<_>>().join(" ")
        });
        format!("bars {newest}.")
    };
    let prints = move || {
        told.get();
        let ids = trades.with_rows(|rows| {
            rows.iter()
                .map(|row| format!("{}{}", row.trade.id, if row.live { "" } else { "*" }))
                .collect::<Vec<_>>()
        });
        format!("prints {}.", ids.join(" "))
    };
    let status = {
        let first = first.clone();
        move || {
            told.get();
            let known = capabilities.with(|state| state.data.is_some());
            let whole = others
                .iter()
                .filter(|feed| feed.with_candles(|bars| !bars.is_empty()));
            format!(
                "loading {} failed {} denied {} catching up {} known {known} charts {}",
                first.loading(),
                first.history_failed(),
                first.history_denied(),
                first.catching_up(),
                whole.count(),
            )
        }
    };
    let kept = first.clone();
    let count = move || {
        told.get();
        let older = if kept.loading_older() {
            ", asking for older"
        } else {
            ""
        };
        // After the newest: what a view on older bars moves by.
        let after = kept.appended();
        format!(
            "{} kept{older}, {after} after.",
            kept.with_candles(<[Candle]>::len)
        )
    };
    let wanting = first.clone();
    let want = move |slots: usize| {
        let first = wanting.clone();
        view()
            .test_id(&format!("want-{slots}"))
            .on_press(move || {
                first.want_older(slots);
                tell();
            })
            .child(text(format!("want {slots}")))
    };
    view()
        .child(text(bars))
        .child(text(prints))
        .child(text(status))
        .child(text(count))
        .child(
            view()
                .test_id("older")
                .on_press(move || {
                    first.want_older(500);
                })
                .child(text("older")),
        )
        .children([0, 3_000, 4_000, 30_000].map(want))
}

/// A bar as minutes since [`START`] and its close.
fn shown(bar: &Candle) -> String {
    format!("{}:{}", (bar.time as i64 - START) / 60, bar.close)
}

/// The app over a server that `arrange` sets up, following `markets`.
fn start(markets: usize, arrange: impl FnOnce(&Server)) -> (Headless, Server) {
    let server = Server::new(markets);
    arrange(&server);
    let app = run(&server, nsh_testing::windowed_root::<Following>(), 30, None);
    (app, server)
}

impl Server {
    /// A server an app that follows `markets` can find.
    fn new(markets: usize) -> Self {
        let server = Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed).to_string(),
            markets,
            socket: ScriptedSocket::new(acknowledged),
            api: Arc::default(),
        };
        SERVERS.lock().unwrap().push(server.clone());
        server
    }
}

/// The app at `root` over `server`, started `at` seconds after [`START`],
/// with its caches in `cache` if anywhere.
fn run(server: &Server, root: Root, at: u64, cache: Option<&Path>) -> Headless {
    let clock = Clock::manual(SystemTime::UNIX_EPOCH + Duration::from_secs(START as u64 + at));
    let api = server.api.clone();
    let route = StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
        let mut api = api.lock().expect("no test panics holding it");
        let operation = request
            .url
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        api.asked.push((operation, body_of(&request)));
        if api.holding {
            api.held.push((request, reply));
        } else {
            api.answer(&request, reply);
        }
    }));
    let network = StubNetwork::new([
        (format!("GET {FERRIS}/v1/*"), route.clone()),
        (format!("POST {FERRIS}/v1/*"), route),
    ])
    .with_clock(clock.clone());
    let mut config = EngineConfig::new(root);
    if let Some(cache) = cache {
        config.cache = CacheOptions::at(CacheLocation::Dir(cache.to_owned()));
    }
    config.storage = Some(MemoryStorage::new([(
        RENDEZVOUS.to_owned(),
        server.id.clone(),
    )]));
    config.network = Some(Arc::new(network));
    config.clock = clock;
    Headless::start(config).expect("the app starts")
}

fn secs(app: &mut Headless, secs: u64) {
    app.run_for(Duration::from_secs(secs)).unwrap();
}

/// Checks that a text on screen has `text` in it.
#[track_caller]
fn shows(app: &Headless, text: &str) {
    let screen = app.screen();
    let texts = screen.texts();
    let found = texts.iter().any(|shown| shown.contains(text));
    assert!(found, "no `{text}` in {texts:#?}");
}

/// The bars from `from` to `to` minutes after [`START`], each closing at its
/// number but those `but` names.
fn bars(from: i64, to: i64, but: &[(i64, f64)]) -> String {
    let close = |at: i64| {
        let named = but.iter().find(|(bar, _)| *bar == at);
        named.map_or(at as f64, |(_, close)| *close)
    };
    let shown: Vec<String> = (from..=to)
        .map(|at| format!("{at}:{}", close(at)))
        .collect();
    format!("bars {}.", shown.join(" "))
}

#[test]
fn an_app_started_offline_is_whole_soon_after_the_network_is_back() {
    let (mut app, server) = start(1, Server::go_offline);
    secs(&mut app, 150);
    // Asked again and again meanwhile whether it is there, and not often;
    // a chart asks hardly at all, for the stream tells it when to.
    let asked = server.api().asked("capabilities").len();
    assert!((15..=35).contains(&asked), "{asked} times");
    let asked = server.api().asked("fetchOHLCV").len();
    assert!((2..=3).contains(&asked), "{asked} times");
    assert_eq!(server.api().asked("fetchTrades").len(), 1);
    shows(
        &app,
        "loading false failed true denied false catching up false known false charts 0",
    );

    server.api().newest = 3;
    server.come_back();
    secs(&mut app, 10);
    shows(
        &app,
        "loading false failed false denied false catching up false known true charts 1",
    );
    shows(&app, &bars(-4, 3, &[]));
}

#[test]
fn a_history_that_failed_once_is_asked_for_again() {
    let (mut app, server) = start(1, |server| {
        server.api().failing.insert("fetchOHLCV", 1);
    });
    secs(&mut app, 2);
    shows(&app, &bars(-7, 0, &[]));
    shows(
        &app,
        "loading false failed false denied false catching up false known true charts 1",
    );
    // The newest bars twice, and the rest of the lookback before them in
    // two replies.
    assert_eq!(server.api().asked("fetchOHLCV").len(), 4);
    shows(&app, "1600 kept");
}

#[test]
fn an_exchange_without_history_is_not_asked_for_it() {
    let (mut app, server) = start(1, |server| {
        server.api().ohlcv = Some("unsupported");
    });
    secs(&mut app, 60);
    server.stream_bar(1, 5.0, 1.0);
    server.socket.sever();
    secs(&mut app, 600);
    server.stream_bar(11, 6.0, 1.0);
    secs(&mut app, 60);
    assert_eq!(server.api().asked("fetchOHLCV").len(), 0);
    shows(
        &app,
        "loading false failed true denied true catching up false known true charts 1",
    );
}

#[test]
fn the_bars_a_cut_left_out_are_fetched_once_for_every_chart() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_bar(0, 0.5, 3.0);
    secs(&mut app, 1);
    shows(&app, &bars(-7, 0, &[(0, 0.5)]));
    let before = server.api().asked("fetchOHLCV").len();

    server.go_offline();
    secs(&mut app, 300);
    assert_eq!(server.api().asked("fetchOHLCV").len(), before);
    {
        // The bar forming at the cut closed elsewhere since.
        let mut api = server.api();
        api.bars.insert(0, (0.75, 9.0));
        api.bars.insert(5, (4.0, 1.0));
        api.newest = 5;
        api.holding = true;
    }
    server.come_back();
    secs(&mut app, 9);
    shows(
        &app,
        "loading false failed false denied false catching up true known true charts 1",
    );
    // The stream speaks of the bar forming while the fetch is out, whose
    // picture of it is older.
    server.stream_bar(5, 5.5, 2.0);
    secs(&mut app, 1);
    {
        let mut api = server.api();
        api.holding = false;
        for (request, reply) in std::mem::take(&mut api.held) {
            api.answer(&request, reply);
        }
    }
    secs(&mut app, 1);
    shows(&app, &bars(-2, 5, &[(0, 0.75), (5, 5.5)]));
    shows(
        &app,
        "loading false failed false denied false catching up false known true charts 1",
    );
    assert_eq!(server.api().asked("fetchOHLCV").len(), before + 1);
}

#[test]
fn a_cut_within_one_bar_asks_for_nothing() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_bar(0, 0.5, 3.0);
    let before = server.api().asked("fetchOHLCV").len();
    server.go_offline();
    secs(&mut app, 5);
    server.come_back();
    secs(&mut app, 8);
    server.stream_bar(0, 0.6, 4.0);
    secs(&mut app, 60);
    shows(&app, &bars(-7, 0, &[(0, 0.6)]));
    assert_eq!(server.api().asked("fetchOHLCV").len(), before);
}

#[test]
fn a_bar_that_closed_as_the_stream_came_back_gets_its_end() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_bar(0, 0.5, 3.0);
    let before = server.api().asked("fetchOHLCV").len();
    // Back before the minute is over, and the stream speaks after it.
    server.socket.sever();
    secs(&mut app, 10);
    {
        let mut api = server.api();
        api.bars.insert(0, (0.75, 9.0));
        api.newest = 1;
    }
    secs(&mut app, 20);
    server.stream_bar(1, 1.5, 1.0);
    secs(&mut app, 2);
    shows(&app, &bars(-6, 1, &[(0, 0.75), (1, 1.5)]));
    assert_eq!(server.api().asked("fetchOHLCV").len(), before + 1);
}

#[test]
fn a_machine_whose_clock_is_behind_asks_no_more_often() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.api().newest = 9;
    server.stream_bar(5, 5.5, 3.0);
    secs(&mut app, 1);
    let before = server.api().asked("fetchOHLCV").len();
    // The venue is minutes ahead of this machine.
    server.socket.sever();
    secs(&mut app, 3);
    server.api().bars.insert(5, (5.75, 4.0));
    server.stream_bar(9, 9.5, 2.0);
    secs(&mut app, 20);
    shows(&app, &bars(2, 9, &[(5, 5.75), (9, 9.5)]));
    assert_eq!(server.api().asked("fetchOHLCV").len(), before + 1);
}

#[test]
fn what_came_of_a_long_gap_is_kept_and_the_rest_asked_for_again() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_bar(0, 0.5, 3.0);
    let before = server.api().asked("fetchOHLCV").len();
    server.go_offline();
    app.fast_forward(Duration::from_secs(1_500 * 60)).unwrap();
    {
        let mut api = server.api();
        api.newest = 1_500;
        api.bars.insert(0, (0.75, 9.0));
        // A reply holds a thousand bars: the second one fails.
        api.failing.insert("second", 1);
    }
    server.come_back();
    secs(&mut app, 12);
    shows(&app, &bars(1_493, 1_500, &[]));
    // The history's 1600, and every bar of the gap.
    shows(&app, "3100 kept");
    assert_eq!(server.api().asked("fetchOHLCV").len(), before + 3);
}

#[test]
fn a_second_cut_while_the_bars_are_fetched_loses_none() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_bar(0, 0.5, 3.0);
    server.go_offline();
    secs(&mut app, 180);
    {
        let mut api = server.api();
        api.newest = 3;
        api.holding = true;
    }
    server.come_back();
    secs(&mut app, 9);
    server.stream_bar(3, 3.5, 1.0);
    secs(&mut app, 1);
    // Gone again, with the request unanswered.
    server.go_offline();
    secs(&mut app, 120);
    {
        let mut api = server.api();
        api.held.clear();
        api.holding = false;
        api.bars.insert(0, (0.75, 9.0));
        api.bars.insert(3, (3.75, 5.0));
        api.newest = 5;
    }
    server.come_back();
    secs(&mut app, 10);
    shows(&app, &bars(-2, 5, &[(0, 0.75), (3, 3.75)]));
}

#[test]
fn a_page_of_older_bars_on_its_way_survives_a_cut() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_bar(0, 0.5, 3.0);
    secs(&mut app, 1);
    server.api().holding = true;
    app.press("id:older").unwrap();
    secs(&mut app, 1);
    let page = std::mem::take(&mut server.api().held);
    assert_eq!(page.len(), 1);
    server.api().holding = false;
    server.socket.sever();
    secs(&mut app, 3);
    for (request, reply) in page {
        server.api().answer(&request, reply);
    }
    secs(&mut app, 1);
    shows(&app, "2100 kept");
}

#[test]
fn many_charts_catch_up_one_after_another() {
    let (mut app, server) = start(12, |_| ());
    secs(&mut app, 2);
    shows(&app, "charts 12");
    let before = server.api().asked("fetchOHLCV").len();
    server.go_offline();
    secs(&mut app, 300);
    server.api().newest = 5;
    server.come_back();
    // Never many of them within one frame.
    let (mut asked, mut most) = (before, 0);
    for _ in 0..600 {
        app.run_for(Duration::from_millis(16)).unwrap();
        let now = server.api().asked("fetchOHLCV").len();
        (asked, most) = (now, most.max(now - asked));
    }
    assert_eq!(asked, before + 12);
    assert!(most <= 2, "{most} at once");
    shows(&app, &bars(-2, 5, &[]));
}

#[test]
fn the_prints_a_cut_left_out_are_put_where_they_printed() {
    let of = |id: &str, at: i64| (id.to_owned(), at, 10.0);
    let (mut app, server) = start(1, |server| {
        server.api().prints = vec![of("a", 1_000), of("b", 2_000)];
    });
    secs(&mut app, 1);
    server.stream_print("c", 31_000, 10.0);
    secs(&mut app, 1);
    shows(&app, "prints a* b* c.");

    server.go_offline();
    secs(&mut app, 30);
    // Three printed meanwhile, one of them in the millisecond the last live
    // one did.
    let printed = [
        of("a", 1_000),
        of("b", 2_000),
        of("c", 31_000),
        of("d", 31_000),
        of("e", 40_000),
        of("f", 50_000),
        of("g", 70_000),
        of("h", 71_000),
    ];
    {
        let mut api = server.api();
        api.prints = printed.to_vec();
        api.holding = true;
    }
    server.come_back();
    secs(&mut app, 9);
    server.stream_print("g", 70_000, 10.0);
    server.stream_print("h", 71_000, 10.0);
    {
        let mut api = server.api();
        api.holding = false;
        for (request, reply) in std::mem::take(&mut api.held) {
            api.answer(&request, reply);
        }
    }
    secs(&mut app, 1);
    shows(&app, "prints a* b* c d* e* f* g h.");
    // One request at the start and one for the cut.
    assert_eq!(server.api().asked("fetchTrades").len(), 2);
}

#[test]
fn a_venue_that_numbers_its_snapshot_otherwise_repeats_no_print() {
    let (mut app, server) = start(1, |_| ());
    secs(&mut app, 1);
    server.stream_print("live1", 31_000, 10.0);
    server.socket.sever();
    secs(&mut app, 3);
    server.api().holding = true;
    server.stream_print("live2", 40_000, 10.0);
    server.socket.sever();
    server.api().prints = [
        ("s1", 31_000),
        ("s2", 35_000),
        ("s3", 40_000),
        ("s4", 45_000),
    ]
    .map(|(id, at)| (id.to_owned(), at, 10.0))
    .to_vec();
    server.api().holding = false;
    secs(&mut app, 3);
    // The stream's first print after the snapshot, and one it brought.
    server.stream_print("live4", 45_000, 10.0);
    server.stream_print("live5", 46_000, 10.0);
    secs(&mut app, 1);
    shows(&app, "prints live1 live2 s4* live5.");
}

#[test]
fn a_server_that_is_down_is_not_hammered() {
    let (mut app, server) = start(12, |_| ());
    secs(&mut app, 2);
    server.go_offline();
    let before = server.api().asked.len();
    secs(&mut app, 600);
    let asked = server.api().asked.len() - before;
    assert!(asked <= 80, "{asked} requests in ten minutes");
}
