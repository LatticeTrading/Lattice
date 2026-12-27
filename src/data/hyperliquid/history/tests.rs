//! Accounts' trades kept up to date over a stubbed Hyperliquid
//! ([`Exchange`]) that trades on by the app's clock, lists fills as the real
//! one does (the latest 2000 newest first, those from a time on oldest
//! first and the oldest 2000 of them, the newest thirty to whoever
//! subscribes), and loses, holds back or lags as a test says.
//!
//! What each test ends with: the history the app holds is the one asking
//! for the whole list gives, trade for trade, member for member.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use nsh_core::{storage::Storage, time::Clock};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

use super::*;
use crate::data::{
    DataConfig, DataServices, ferris::FerrisConfig, hyperliquid::HyperliquidConfig,
    net::ScriptedSocket, portfolio::Account,
};

const HYPERLIQUID: &str = "https://hyperliquid.test";
/// The storage key a test says under how many accounts are watched.
const ACCOUNTS: &str = "lattice.test.accounts";
/// The most the histories may ask for in a minute: the polls' 600, less the
/// fifth that is left to what says how things stand now.
const HISTORIES: usize = 480;

/// The address of the account `number`.
fn address(number: usize) -> String {
    format!("0x{number:040x}")
}

/// What tells one list of trades from another, down to every member.
fn digest(fills: &Fills) -> String {
    let mut hasher = DefaultHasher::new();
    format!("{fills:?}").hash(&mut hasher);
    format!("{} trades {:016x}", fills.0.len(), hasher.finish())
}

/// A request for fills, as it came.
#[derive(Clone, Debug)]
struct Asked {
    /// How many milliseconds in.
    at: f64,
    user: String,
    /// From when it asks; `None` for the whole list.
    since: Option<u64>,
    weight: usize,
    lost: bool,
}

/// The stubbed Hyperliquid.
struct Exchange {
    clock: Clock,
    /// When the app started, by its clock.
    from: f64,
    /// Each account's fills, oldest first.
    fills: Mutex<HashMap<String, Vec<Listed>>>,
    asked: Mutex<Vec<Asked>>,
    how: Mutex<How>,
}

#[derive(Clone, Default)]
struct How {
    /// How long each answer takes. It is made as the request comes.
    delay: Duration,
    /// Whether the connection is lost before the answer.
    loses: bool,
    /// How many of the newest trades the answers leave out, as a copy that
    /// is behind does.
    behind: usize,
}

/// A fill as the exchange lists it: its JSON is made once, however often it
/// is asked for.
#[derive(Clone)]
struct Listed {
    time: u64,
    json: Arc<str>,
}

/// `fills` as one list.
fn list(fills: &[Listed]) -> String {
    let fills: Vec<&str> = fills.iter().map(|fill| &*fill.json).collect();
    format!("[{}]", fills.join(","))
}

/// The `n`th fill of an account, at `time`: every kind there is in the list.
fn fill(n: usize, time: u64) -> Listed {
    let (side, dir) = [
        ("B", "Open Long"),
        ("A", "Close Long"),
        ("A", "Long > Short"),
        ("B", "Close Short"),
    ][n % 4];
    let mut fill = json!({
        "coin": if n.is_multiple_of(3) { "ETH" } else { "@107" }, "side": side, "dir": dir,
        "px": format!("{}.5", 1_000 + n % 700), "sz": format!("0.{}", 1 + n % 97),
        "time": time, "closedPnl": format!("{}.25", n % 11), "crossed": n.is_multiple_of(2),
        "fee": "0.01", "feeToken": if n.is_multiple_of(5) { "HYPE" } else { "USDC" },
        "hash": "0x0", "oid": n, "startPosition": "0.0", "tid": 1_000_000 - n * 7 % 999_983,
    });
    if n.is_multiple_of(13) {
        fill["liquidation"] =
            json!({ "liquidatedUser": "0x1", "markPx": "1.0", "method": "market" });
        fill["dir"] = json!("Liquidated Cross Long");
    }
    Listed {
        time,
        json: fill.to_string().into(),
    }
}

impl Exchange {
    fn now(&self) -> u64 {
        self.clock.unix_ms() as u64
    }

    /// `count` more fills of the account `number`, `apart_ms` between one
    /// millisecond's three and the next's, the last ones now.
    fn trades(&self, number: usize, count: usize, apart_ms: u64) {
        let now = self.now();
        let mut fills = self.fills.lock().unwrap();
        let fills = fills.entry(address(number)).or_default();
        let from = fills.len();
        let new: Vec<Listed> = (0..count)
            .map(|n| fill(from + n, now - ((count - 1 - n) / 3) as u64 * apart_ms))
            .collect();
        let time = |fill: Option<&Listed>| fill.map(|fill| fill.time);
        assert!(new.is_empty() || time(new.first()) >= time(fills.last()));
        fills.extend(new);
    }

    /// The whole list of `user`, as it is asked for: the latest 2000,
    /// newest first.
    fn whole(&self, user: &str) -> Vec<Listed> {
        let fills = self.fills.lock().unwrap();
        let fills = fills.get(user).into_iter().flatten();
        fills.rev().take(MOST_FILLS).cloned().collect()
    }

    /// What the app holds of the account `number` when it holds all of it.
    fn expected(&self, number: usize) -> String {
        let whole = list(&self.whole(&address(number)));
        let fills: UserFills = serde_json::from_str(&whole).unwrap();
        digest(&fills.newest_first(&address(number)))
    }

    fn answer(&self, request: &HttpRequest, reply: StubReply) {
        let body: Value = match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            _ => Value::Null,
        };
        let user = body["user"].as_str().unwrap_or_default().to_owned();
        let how = self.how.lock().unwrap().clone();
        let since = body["startTime"].as_u64();
        let listed = |fill: &&Listed| since.is_none_or(|since| fill.time >= since);
        if body["type"] == "clearinghouseState" {
            let mut response = StubResponse::default();
            response.delay = how.delay;
            response.status = 200;
            response.body =
                br#"{"assetPositions":[],"marginSummary":{"accountValue":"1.0"}}"#.to_vec();
            return reply.send(response);
        }
        let answer: Vec<Listed> = match body["type"].as_str() {
            Some("userFills") => self.whole(&user).split_off(how.behind),
            Some("userFillsByTime") => {
                let fills = self.fills.lock().unwrap();
                let fills = fills.get(&user).map_or(&[][..], Vec::as_slice);
                let fills = &fills[..fills.len() - how.behind];
                fills
                    .iter()
                    .filter(listed)
                    .take(MOST_FILLS)
                    .cloned()
                    .collect()
            }
            _ => Vec::new(),
        };
        if !user.is_empty()
            && body["type"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("userF"))
        {
            assert_eq!(body["aggregateByTime"], json!(true));
            self.asked.lock().unwrap().push(Asked {
                at: self.clock.unix_ms() - self.from,
                user,
                since,
                weight: 20 + if how.loses { 0 } else { answer.len() / 20 },
                lost: how.loses,
            });
        }
        let mut response = StubResponse::default();
        response.delay = how.delay;
        if how.loses {
            response.error = Some("the connection was lost".to_owned());
        } else {
            response.status = 200;
            response.body = list(&answer).into_bytes();
        }
        reply.send(response);
    }

    /// What the socket answers `frame` with.
    fn socket(&self, frame: &str) -> Vec<String> {
        let frame: Value = serde_json::from_str(frame).unwrap();
        let subscription = &frame["subscription"];
        if frame["method"] != "subscribe" || subscription["type"] != "userFills" {
            return Vec::new();
        }
        vec![self.opens_with(subscription["user"].as_str().unwrap())]
    }

    /// The snapshot a subscription to `user`'s fills opens with.
    fn opens_with(&self, user: &str) -> String {
        let mut fills = self.whole(user);
        fills.truncate(30);
        fills.reverse();
        frame(user, true, &fills)
    }
}

/// A frame of `user`'s fills.
fn frame(user: &str, snapshot: bool, fills: &[Listed]) -> String {
    let snapshot = if snapshot {
        r#","isSnapshot":true"#
    } else {
        ""
    };
    let fills = list(fills);
    format!(r#"{{"channel":"userFills","data":{{"user":"{user}","fills":{fills}{snapshot}}}}}"#)
}

/// The exchanges of the tests that run, by the address their app was given.
static SOCKETS: Mutex<Vec<(String, ScriptedSocket)>> = Mutex::new(Vec::new());

/// As many accounts' trades as the test says watched, each with a line
/// saying what is held of it, then their positions, with a line saying of
/// how many they are held; and a control that follows the first live.
#[component]
fn Desk() -> impl IntoElement {
    let stored = |key: &str| Storage::get_item(key).unwrap();
    let id = stored("lattice.test.id");
    let socket = SOCKETS
        .lock()
        .unwrap()
        .iter()
        .find(|(of, _)| *of == id)
        .unwrap()
        .1
        .clone();
    let services = DataServices::provide_with(DataConfig {
        ferris: FerrisConfig {
            http_base: "https://ferris.test".to_owned(),
            ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
            ..FerrisConfig::production()
        },
        hyperliquid: HyperliquidConfig {
            http_base: HYPERLIQUID.to_owned(),
            transport: Some(socket.transport()),
            ..HyperliquidConfig::production()
        },
        ..DataConfig::default()
    });
    let account = |number: usize| Account {
        venue: "hyperliquid".to_owned(),
        address: address(number),
    };
    let lines = (0..stored(ACCOUNTS).parse().unwrap()).map(|number| {
        let watch = services.portfolio.watch_fills(&account(number)).unwrap();
        let state = watch.state();
        watch.release_on_cleanup();
        text(move || {
            state.with(|state| {
                let part = if state.partial { "part of " } else { "" };
                let held = state.data.as_deref().map_or("nothing".to_owned(), digest);
                format!("{number}: {part}{held}")
            })
        })
    });
    let lines: Vec<_> = lines.collect();
    let margins: Vec<_> = (0..lines.len())
        .map(|number| {
            let watch = services.portfolio.watch_margin(&account(number)).unwrap();
            let state = watch.state();
            watch.release_on_cleanup();
            state
        })
        .collect();
    let positions = move || {
        let held = margins
            .iter()
            .filter(|state| state.with(|state| state.data.is_some()));
        format!("positions of {}", held.count())
    };
    let (trading, hold) = (services.trading.clone(), Rc::new(Cell::new(None)));
    {
        let hold = hold.clone();
        cleanup(move || drop(hold.take()));
    }
    view()
        .flex_col()
        .child(
            view()
                .role(AccessibilityRole::Button)
                .label("follow")
                .on_press(move || {
                    hold.set(trading.follow(&account(0), |_| ()).ok());
                })
                .child(text("follow")),
        )
        .child(text(positions))
        .children(lines)
}

struct Bench {
    app: Headless,
    exchange: Arc<Exchange>,
    socket: ScriptedSocket,
}

impl Bench {
    /// The app watching `accounts` accounts, each with `fills` trades spread
    /// `apart_ms` apart.
    fn start(accounts: usize, fills: usize, apart_ms: u64, delay_ms: u64) -> Self {
        let clock = Clock::manual(SystemTime::now());
        let exchange = Arc::new(Exchange {
            from: clock.unix_ms(),
            clock: clock.clone(),
            fills: Mutex::default(),
            asked: Mutex::default(),
            how: Mutex::new(How {
                delay: Duration::from_millis(delay_ms),
                ..How::default()
            }),
        });
        for number in 0..accounts {
            exchange.trades(number, fills, apart_ms);
        }
        let script = exchange.clone();
        let socket = ScriptedSocket::new(move |frame| script.socket(frame));
        let id = format!("{:p}", Arc::as_ptr(&exchange));
        SOCKETS.lock().unwrap().push((id.clone(), socket.clone()));
        let served = exchange.clone();
        let network = StubNetwork::new([(
            format!("POST {HYPERLIQUID}/info"),
            StubRoute::Handler(Arc::new(move |request: HttpRequest, reply: StubReply| {
                served.answer(&request, reply);
            })),
        )]);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Desk>());
        config.storage = Some(MemoryStorage::new([
            (ACCOUNTS.to_owned(), accounts.to_string()),
            ("lattice.test.id".to_owned(), id),
        ]));
        // Every line is on screen.
        config.viewport = Size::new(px(1280.0), px(1600.0));
        config.network = Some(Arc::new(network.with_clock(clock.clone())));
        config.clock = clock;
        let app = Headless::start(config).expect("the app starts");
        Self {
            app,
            exchange,
            socket,
        }
    }

    fn run(&mut self, ms: u64) {
        self.app.run_for(Duration::from_millis(ms)).unwrap();
    }

    /// What is held of the account `number`.
    fn held(&self, number: usize) -> String {
        let prefix = format!("{number}: ");
        let texts = self.app.screen().texts().into_iter();
        let mut held = texts.filter_map(|text| text.strip_prefix(&prefix).map(str::to_owned));
        held.next().expect("every account has its line")
    }

    /// That all there is of the account `number` is held.
    #[track_caller]
    fn holds_all(&self, number: usize) {
        assert_eq!(self.held(number), self.exchange.expected(number));
    }

    fn how(&self, change: impl FnOnce(&mut How)) {
        change(&mut self.exchange.how.lock().unwrap());
    }

    /// The requests for fills since the last time this was called.
    fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.exchange.asked.lock().unwrap())
    }

    /// Tells the stream of the first account its newest `count` trades.
    fn streams(&self, count: usize) {
        let user = address(0);
        let mut fills = self.exchange.whole(&user);
        fills.truncate(count);
        fills.reverse();
        self.socket.push(frame(&user, false, &fills));
    }
}

/// Five minutes, and a moment for the answer.
const A_REFRESH: u64 = 5 * 60 * 1_000 + 1_000;

#[test]
fn a_refresh_asks_for_what_is_new_and_holds_what_the_whole_list_says() {
    let mut bench = Bench::start(1, 1_990, 10_000, 100);
    bench.run(1_000);
    bench.holds_all(0);
    assert!(matches!(&bench.asked()[..], [Asked { since: None, .. }]));

    // Nothing new, a few, enough to push old ones off the list.
    for new in [0, 1, 7, 150] {
        let newest = bench.exchange.whole(&address(0))[0].time;
        bench.run(20_000);
        bench.exchange.trades(0, new, 1_000);
        bench.run(A_REFRESH - 20_000);
        bench.holds_all(0);
        let asked = bench.asked();
        assert_eq!(asked.len(), 1, "{asked:?}");
        // The same millisecond's and late ones with them.
        assert_eq!(asked[0].since, Some(newest - 60_000));
        assert!(asked[0].weight < 40, "{asked:?}");
    }
}

#[test]
fn a_trade_listed_late_and_an_answer_that_is_behind_end_as_the_whole_list() {
    let mut bench = Bench::start(1, 300, 10_000, 100);
    bench.run(1_000);
    // One that happened before the newest, listed after it.
    {
        let mut fills = bench.exchange.fills.lock().unwrap();
        let fills = fills.get_mut(&address(0)).unwrap();
        let late = fills[295].time + 1;
        let at = fills.iter().rposition(|fill| fill.time < late).unwrap();
        fills.insert(at + 1, fill(9_999, late));
    }
    bench.run(A_REFRESH);
    bench.holds_all(0);

    // An answer from a copy that is behind takes nothing back, and what it
    // left out comes with the next.
    let held = bench.held(0);
    bench.how(|how| how.behind = 5);
    bench.run(A_REFRESH);
    assert_eq!(bench.held(0), held);
    bench.exchange.trades(0, 4, 1_000);
    bench.how(|how| how.behind = 2);
    bench.run(A_REFRESH);
    assert_ne!(bench.held(0), bench.exchange.expected(0));
    bench.how(|how| how.behind = 0);
    bench.run(A_REFRESH);
    bench.holds_all(0);
}

#[test]
fn a_gap_no_reply_covers_is_filled_from_the_whole_list() {
    let mut bench = Bench::start(1, 500, 60_000, 100);
    bench.run(1_000);
    bench.asked();
    // The connection is gone for longer than a list of trades reaches back,
    // and the account trades on: what was held stays, and is not taken for
    // more than it is.
    bench.how(|how| how.loses = true);
    let held = bench.held(0);
    bench.run(15 * 60 * 1_000);
    assert_eq!(bench.held(0), held);
    let start = bench.asked()[0].since;
    bench.exchange.trades(0, 2_600, 1_000);
    bench.how(|how| how.loses = false);
    bench.run(A_REFRESH);
    bench.holds_all(0);
    // The first try covers all that was missed, and is seen to be full.
    let asked: Vec<_> = bench.asked().iter().map(|asked| asked.since).collect();
    assert_eq!(asked[..2], [start, None], "{asked:?}");
}

#[test]
fn an_account_that_trades_a_list_s_worth_between_refreshes_is_asked_for_it_whole() {
    // 2000 trades in under three minutes.
    let mut bench = Bench::start(1, 2_000, 250, 100);
    bench.run(1_000);
    for _ in 0..3 {
        bench.asked();
        bench.run(A_REFRESH - 1_000);
        bench.exchange.trades(0, 2_100, 250);
        bench.run(1_000);
        let asked = bench.asked();
        assert!(asked.iter().all(|asked| asked.since.is_none()), "{asked:?}");
        assert!(asked.len() <= 1);
    }
    bench.run(A_REFRESH);
    bench.holds_all(0);
}

#[test]
fn every_account_of_many_shows_its_newest_at_once_and_the_rest_at_the_budget_s_pace() {
    let mut bench = Bench::start(50, 2_000, 10_000, 150);
    bench.run(2_000);
    let held: Vec<String> = (0..50).map(|number| bench.held(number)).collect();
    // The positions are not behind the histories, which were asked for first.
    assert!(bench.app.shows("positions of 50"));
    // Four go out whole; the others show their newest thirty, as a part.
    let part = |held: &&String| held.starts_with("part of 30 trades");
    assert_eq!(held.iter().filter(part).count(), 46, "{held:?}");
    assert_eq!(
        held.iter().filter(|held| held.starts_with("2000 ")).count(),
        4
    );

    // No more accounts were followed at once than Hyperliquid takes, with
    // one left for the account that trades.
    let (mut followed, mut most) = (0, 0);
    for sent in bench.socket.sent() {
        let sent: Value = serde_json::from_str(&sent).unwrap();
        match sent["method"].as_str() {
            Some("subscribe") => followed += 1,
            Some("unsubscribe") => followed -= 1,
            _ => {}
        }
        most = most.max(followed);
    }
    assert!(most <= 9, "{most}");
    assert_eq!(followed, 0);

    // Losing the connection in the middle costs a retry and nothing held.
    bench.run(60_000);
    bench.how(|how| how.loses = true);
    bench.run(61_000);
    assert!((0..50).all(|number| bench.held(number) != "nothing"));
    bench.how(|how| how.loses = false);
    bench.run(18 * 60_000);
    for number in 0..50 {
        bench.holds_all(number);
    }
    // Each whole once, but for those the lost connection took.
    let asked = bench.asked();
    let whole = asked
        .iter()
        .filter(|asked| asked.since.is_none() && !asked.lost);
    assert_eq!(whole.count(), 50);
    let accounts: std::collections::HashSet<_> = asked.iter().map(|asked| &asked.user).collect();
    assert_eq!(accounts.len(), 50);
    let within = |from: f64| {
        let minute = asked
            .iter()
            .filter(|asked| (from..from + 60_000.0).contains(&asked.at));
        minute.map(|asked| asked.weight).sum::<usize>()
    };
    let most = asked.iter().map(|asked| within(asked.at)).max();
    assert!(most <= Some(HISTORIES), "{most:?}");
}

#[test]
fn a_history_whose_rest_is_lost_stays_a_part_until_it_comes() {
    let mut bench = Bench::start(6, 2_000, 10_000, 150);
    bench.run(2_000);
    let part = bench.held(5);
    assert!(part.starts_with("part of 30 trades"), "{part}");
    bench.how(|how| how.loses = true);
    bench.run(62_000);
    assert_eq!(bench.held(5), part);
    bench.how(|how| how.loses = false);
    bench.run(120_000);
    bench.holds_all(5);
}

#[test]
fn what_a_stream_brings_meanwhile_is_taken_in() {
    let mut bench = Bench::start(1, 1_000, 10_000, 100);
    bench.run(1_000);
    bench.app.press("follow").unwrap();
    bench.run(1_000);
    bench.asked();
    // Trades come with the refresh's answer on its way, older than the
    // answer, in one millisecond with its newest, and newer.
    bench.how(|how| how.delay = Duration::from_secs(10));
    while bench.exchange.asked.lock().unwrap().is_empty() {
        bench.run(1_000);
    }
    bench.exchange.trades(0, 4, 1);
    bench.streams(4);
    bench.run(100);
    bench.holds_all(0);
    bench.run(25_000);
    bench.holds_all(0);
    assert_eq!(bench.asked().len(), 1);
}

#[test]
fn trades_a_stream_missed_are_asked_for_when_it_is_back() {
    let mut bench = Bench::start(1, 1_000, 10_000, 100);
    bench.run(1_000);
    bench.app.press("follow").unwrap();
    bench.run(1_000);
    bench.holds_all(0);
    let connections = bench.socket.connections();
    bench.asked();

    // A few missed are among those it opens with: nothing is asked.
    bench.exchange.trades(0, 12, 100);
    bench.socket.sever();
    bench.run(3_000);
    assert!(bench.socket.connections() > connections);
    bench.holds_all(0);
    assert!(bench.asked().is_empty());

    // More are not. Until they come the history says it is a part.
    bench.exchange.trades(0, 200, 10);
    bench.how(|how| how.delay = Duration::from_secs(5));
    bench.socket.sever();
    bench.run(4_000);
    let part = bench.held(0);
    assert!(part.starts_with("part of 1042 trades"), "{part}");
    // The stream goes on meanwhile.
    bench.exchange.trades(0, 2, 1_000);
    bench.streams(2);
    bench.run(8_000);
    bench.holds_all(0);
    let asked = bench.asked();
    assert!(
        matches!(&asked[..], [Asked { since: Some(_), .. }]),
        "{asked:?}"
    );
}

#[test]
fn a_reply_from_before_the_stream_began_is_followed_by_another() {
    // The whole list is asked for, and is a while on its way.
    let mut bench = Bench::start(1, 1_000, 10_000, 5_000);
    bench.run(1_000);
    bench.exchange.trades(0, 90, 10);
    bench.app.press("follow").unwrap();
    bench.run(500);
    let part = bench.held(0);
    assert!(part.starts_with("part of 30 trades"), "{part}");
    bench.run(5_000);
    let part = bench.held(0);
    assert!(part.starts_with("part of 1030 trades"), "{part}");
    bench.run(6_000);
    bench.holds_all(0);
    assert_eq!(bench.asked().len(), 2);
}
