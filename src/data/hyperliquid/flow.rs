//! Trading on Hyperliquid while the app's own polls have spent the minute's
//! weight: the app's trading ([`Trading`](crate::data::Trading), as the
//! widgets ask it) beside the full histories of several accounts being
//! watched, over a stand-in wallet and a stubbed Hyperliquid ([`Served`])
//! that says when each request came by the app's clock, counts what
//! Hyperliquid would, and answers late, refuses or loses what a test says.
//!
//! What it shows: what the user does leaves at once or fails, and is never
//! sent later or again; what it changed is read ahead of the histories;
//! and the polls and trading together stay under Hyperliquid's limit.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, SystemTime},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    storage::Storage,
    time::Clock,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

use super::{HyperliquidConfig, WEIGHT_LIMIT};
use crate::data::{
    DataConfig, DataServices,
    ferris::FerrisConfig,
    net::{ApiError, ScriptedSocket},
    portfolio::{Account, Direction, Leverage, MarginMode},
    trading::{CancelRequest, Doing, Exits, OrderKind, OrderRequest, Side, TimeInForce},
    wallet::{Reach, WalletConfig, testing::StandIn},
};

/// A Hyperliquid no test reaches: its HTTP is the test's stub network.
const HYPERLIQUID: &str = "https://hyperliquid.test";
/// The exchange's id, as trading knows it.
const VENUE: &str = "hyperliquid";
/// The storage key a test says under how many histories are watched.
const HISTORIES: &str = "lattice.test.histories";
/// The first of the orders that rest; the others follow it.
const FIRST_ORDER: u64 = 7_001;
/// Longer than anything that leaves at once takes, in milliseconds.
const AT_ONCE: f64 = 500.0;

/// What acts, by its control's name, with the type of the action it posts.
const ACTS: [(&str, &str); 6] = [
    ("place a limit order", "order"),
    ("place a market order", "order"),
    ("close the position", "order"),
    ("protect the position", "order"),
    ("set the leverage", "updateLeverage"),
    ("cancel an order", "cancel"),
];

/// The stubbed Hyperliquid.
struct Served {
    clock: Clock,
    /// When the app started, by its clock.
    from: f64,
    /// Every request: how many milliseconds in it came, what it asked (its
    /// action's type for one that acts), and what it weighs.
    came: Mutex<Vec<(f64, String, u64)>>,
    how: Mutex<How>,
}

/// How requests are answered.
#[derive(Clone, Default)]
struct How {
    /// How long each answer takes, and how long the answers to one kind of
    /// request do.
    delay: Duration,
    slow: Option<(&'static str, Duration)>,
    /// Whether requests that read are refused for the address's limit, and
    /// whether those that act are.
    refuses_reads: bool,
    refuses_acts: bool,
    /// Whether the connection is lost before an action's answer.
    loses_acts: bool,
}

/// A full history: as many trades as Hyperliquid answers with, 1 of weight
/// for every 20. Made once: a test asks for it a hundred times.
static HISTORY: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let fill = |n: u64| {
        json!({ "coin": "ETH", "px": "1891.4", "sz": "1", "side": "B",
                "time": 1_700_000_000_000_u64 - n, "dir": "Open Long", "tid": n })
    };
    let history: Value = (0..2000).map(fill).collect();
    serde_json::to_vec(&history).expect("the history is JSON")
});

/// What a request of `kind` is answered with.
fn answer_to(kind: &str) -> Value {
    match kind {
        "meta" => json!({ "universe": [{ "szDecimals": 5, "name": "BTC", "maxLeverage": 40 }] }),
        "allMids" => json!({ "BTC": "61000.0" }),
        "extraAgents" | "userVaultEquities" => json!([]),
        "frontendOpenOrders" => json!([
            { "coin": "BTC", "side": "B", "limitPx": "50000.0", "sz": "0.01", "oid": FIRST_ORDER },
        ]),
        "clearinghouseState" => json!({
            "assetPositions": [{ "type": "oneWay", "position": {
                "coin": "BTC", "szi": "0.01", "entryPx": "60000.0", "positionValue": "610.0",
                "leverage": { "type": "cross", "value": 5 }, "unrealizedPnl": "10.0",
            } }],
            "marginSummary": { "accountValue": "1234.5" },
        }),
        "order" => json!({ "type": "order", "data": { "statuses": [
            { "resting": { "oid": 9_001 } },
        ] } }),
        "cancel" => json!({ "type": "cancel", "data": { "statuses": ["success"] } }),
        _ => json!({ "type": "default" }),
    }
}

impl Served {
    fn answer(&self, request: &HttpRequest, reply: StubReply) {
        let body: Value = match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            _ => Value::Null,
        };
        let acts = request.url.ends_with("/exchange");
        let kind = if acts {
            &body["action"]["type"]
        } else {
            &body["type"]
        };
        let kind = kind.as_str().unwrap_or_default();
        let weight = match kind {
            _ if acts => 1,
            // Its 2000 trades with it.
            "userFills" => 120,
            "clearinghouseState" | "allMids" => 2,
            _ => 20,
        };
        let at = self.clock.unix_ms() - self.from;
        self.came
            .lock()
            .unwrap()
            .push((at, kind.to_owned(), weight));

        let how = self.how.lock().unwrap().clone();
        let mut response = StubResponse::default();
        response.delay = match how.slow {
            Some((slow, delay)) if slow == kind => delay,
            _ => how.delay,
        };
        if acts && how.loses_acts {
            response.error = Some("the connection was lost".to_owned());
        } else if (acts && how.refuses_acts) || (!acts && how.refuses_reads) {
            response.status = 429;
            response.body = b"null".to_vec();
        } else if kind == "userFills" {
            response.status = 200;
            response.body = HISTORY.clone();
        } else {
            let answer = answer_to(kind);
            let answer = if acts {
                json!({ "status": "ok", "response": answer })
            } else {
                answer
            };
            response.status = 200;
            response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
        }
        reply.send(response);
    }
}

/// What a press of an act's control asks of trading.
type Act = Rc<dyn Fn() -> Doing<()>>;

/// The app's trading with a control for each of [`ACTS`], the latest trades
/// and the vaults of as many accounts as the test says watched beside it, the connected
/// account's open orders watched as a widget that trades watches them, a
/// line saying where the account stands with Hyperliquid, and a line saying
/// what the last act came to.
#[component]
fn Desk() -> impl IntoElement {
    let services = DataServices::provide_with(DataConfig {
        ferris: FerrisConfig {
            http_base: "https://ferris.test".to_owned(),
            ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
            ..FerrisConfig::production()
        },
        hyperliquid: HyperliquidConfig {
            http_base: HYPERLIQUID.to_owned(),
            transport: Some(ScriptedSocket::new(|_| Vec::new()).transport()),
            ..HyperliquidConfig::production()
        },
        wallet: WalletConfig {
            connector: Some(Rc::new(StandIn::new(Reach::Page, &["Rabby Wallet"]))),
        },
        ..DataConfig::default()
    });
    let histories = Storage::get_item(HISTORIES).and_then(|count| count.parse::<u64>().ok());
    for number in 0..histories.unwrap_or(0) {
        let account = Account {
            venue: VENUE.to_owned(),
            address: format!("0x{number:040x}"),
        };
        let watch = services.portfolio.watch_fills(&account);
        watch.expect("it reports trades").release_on_cleanup();
        let watch = services.portfolio.watch_vaults(&account);
        watch.expect("it reports vaults").release_on_cleanup();
    }
    let trading = services.trading.clone();
    {
        let trading = trading.clone();
        effect(move || {
            if let Some(account) = trading.account(VENUE) {
                let watch = untracked(|| trading.watch_open_orders(&account));
                watch.expect("it is traded on").release_on_cleanup();
            }
        });
    }

    let place = |order: OrderRequest| -> Act {
        let trading = trading.clone();
        Rc::new(move || {
            let placing = trading.place(VENUE, order.clone());
            Box::pin(async move { placing.await.map(|_| ()) })
        })
    };
    let order = |kind: OrderKind| OrderRequest {
        instrument: "BTC".to_owned(),
        side: Side::Buy,
        size: 0.01,
        kind,
        reduce_only: false,
        exits: Exits::default(),
    };
    let limit = OrderKind::Limit {
        price: 60_000.0,
        time_in_force: TimeInForce::GoodTilCancelled,
    };
    let market = OrderKind::Market { slippage: 0.05 };
    let (protects, sets, cancels) = (trading.clone(), trading.clone(), trading.clone());
    let next = Cell::new(FIRST_ORDER);
    let acts: [Act; 6] = [
        place(order(limit)),
        place(order(market)),
        place(OrderRequest::closing("BTC", Direction::Long, 0.01)),
        Rc::new(move || {
            let stop = Exits {
                take_profit: None,
                stop_loss: Some(50_000.0),
            };
            protects.protect(VENUE, "BTC", stop)
        }),
        Rc::new(move || {
            let leverage = Leverage {
                value: 10.0,
                mode: MarginMode::Cross,
            };
            sets.set_leverage(VENUE, "BTC", leverage)
        }),
        Rc::new(move || {
            let id = next.replace(next.get() + 1).to_string();
            let instrument = "BTC".to_owned();
            cancels.cancel(VENUE, CancelRequest { instrument, id })
        }),
    ];

    let said = signal(String::new());
    let control = |label: &'static str, act: Rc<dyn Fn()>| {
        view()
            .role(AccessibilityRole::Button)
            .label(label)
            .on_press(move || act())
            .child(text(label))
    };
    let controls = ACTS.into_iter().zip(acts).map(|((name, _), act)| {
        control(
            name,
            Rc::new(move || {
                said.set(String::new());
                let doing = act();
                spawn(async move {
                    said.try_set(match doing.await {
                        Ok(()) => format!("{name}: done"),
                        Err(ApiError { message, .. }) => format!("{name}: {message}"),
                    });
                });
            }),
        )
    });
    let (wallet, enables, stands) = (services.wallet.clone(), trading.clone(), trading.clone());
    view()
        .flex_col()
        .child(control(
            "the wallet connects",
            Rc::new(move || wallet.connect()),
        ))
        .child(control(
            "enable trading",
            Rc::new(move || enables.enable(VENUE)),
        ))
        .children(controls)
        .child(text(move || {
            format!("trading is {:?}", stands.access(VENUE))
        }))
        .child(text(move || format!("said {}", said.get())))
}

/// A started app, on a clock that moves only as the test moves it.
struct Bench {
    app: Headless,
    served: Arc<Served>,
}

impl Bench {
    /// The app, watching `histories` accounts' trades, answered as `how`
    /// says.
    fn start(histories: usize, how: How) -> Self {
        let clock = Clock::manual(SystemTime::now());
        let served = Arc::new(Served {
            from: clock.unix_ms(),
            clock: clock.clone(),
            came: Mutex::default(),
            how: Mutex::new(how),
        });
        let route = |path: &str| {
            let served = served.clone();
            let handler =
                move |request: HttpRequest, reply: StubReply| served.answer(&request, reply);
            (
                format!("POST {HYPERLIQUID}{path}"),
                StubRoute::Handler(Arc::new(handler)),
            )
        };
        let network = StubNetwork::new([route("/info"), route("/exchange")]);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Desk>());
        config.viewport = Size::new(px(1280.0), px(800.0));
        config.storage = Some(MemoryStorage::new([(
            HISTORIES.to_owned(),
            histories.to_string(),
        )]));
        config.network = Some(Arc::new(network.with_clock(clock.clone())));
        config.clock = clock;
        config.environment.os = Os::Windows;
        config.environment.idiom = Idiom::Desktop;
        let app = Headless::start(config).expect("the app starts");
        Self { app, served }
    }

    /// Connects the wallet and enables trading.
    fn enable(&mut self) {
        self.app.wait_for("trading is Locked").unwrap();
        self.app.press("the wallet connects").unwrap();
        self.app.press("enable trading").unwrap();
        self.app.wait_for("trading is Ready").unwrap();
    }

    /// Changes how requests are answered from now on.
    fn answers(&self, change: impl FnOnce(&mut How)) {
        change(&mut self.served.how.lock().unwrap());
    }

    /// How many milliseconds in it is now.
    fn now(&self) -> f64 {
        self.served.clock.unix_ms() - self.served.from
    }

    /// When each request of `kind` came, in milliseconds.
    fn came(&self, kind: &str) -> Vec<f64> {
        let came = self.served.came.lock().unwrap();
        let of_kind = came.iter().filter(|(_, asked, _)| asked == kind);
        of_kind.map(|(at, ..)| *at).collect()
    }

    /// Everything asked so far but what posted an action.
    fn reads(&self) -> usize {
        let came = self.served.came.lock().unwrap();
        let acts = |kind: &str| kind == "approveAgent" || ACTS.iter().any(|(_, act)| *act == kind);
        came.iter().filter(|(_, kind, _)| !acts(kind)).count()
    }

    /// Presses `act` and gives what it came to, which it waits five
    /// seconds for at most.
    fn ask(&mut self, act: &str) -> String {
        self.app.press(act).unwrap();
        let prefix = format!("said {act}: ");
        let mut answered = None;
        for _ in 0..50 {
            let texts = self.app.screen().texts().into_iter();
            answered = texts
                .filter_map(|text| text.strip_prefix(&prefix).map(str::to_owned))
                .next();
            if answered.is_some() {
                break;
            }
            self.app.run_for(Duration::from_millis(100)).unwrap();
        }
        answered.unwrap_or_else(|| "no answer in five seconds".to_owned())
    }

    fn run(&mut self, seconds: u64) {
        self.app.run_for(Duration::from_secs(seconds)).unwrap();
    }
}

#[test]
fn what_the_user_does_leaves_at_once_with_the_minute_spent() {
    // Eight full histories weigh 960: four go at once, which is all
    // histories may spend of the minute's 600, and four wait. The vaults
    // take the rest of it.
    let mut bench = Bench::start(8, How::default());
    bench.app.wait_for("trading is Locked").unwrap();
    assert_eq!(bench.came("userFills").len(), 4);
    assert_eq!(bench.came("userVaultEquities").len(), 6);

    // Enabling, with the agent looked for and approved; then the open
    // orders, ahead of the histories that wait.
    bench.enable();
    assert!(bench.now() < AT_ONCE, "enabled at {}", bench.now());
    for kind in ["approveAgent", "frontendOpenOrders"] {
        assert_eq!(bench.came(kind).len(), 1, "{kind}");
    }

    // Every act, with what each is read from (the listing, the mid price,
    // the position) and what each changed.
    for (act, posts) in ACTS {
        let (sent, pressed) = (bench.came(posts).len(), bench.now());
        assert_eq!(bench.ask(act), "done", "{act}");
        let came = bench.came(posts);
        assert_eq!(came.len(), sent + 1, "{act} is sent once");
        assert!(came[sent] - pressed < AT_ONCE, "{act}: {came:?}");
        if posts != "updateLeverage" {
            let read = bench.came("frontendOpenOrders");
            assert!(read.last() >= came.last(), "{act}: its outcome is read");
        }
    }
    // The histories that wait still do, and go once the minute has room.
    assert_eq!(bench.came("userFills").len(), 4);
    assert!(bench.now() < 5_000.0, "all of it in moments");
    bench.run(125);
    assert_eq!(bench.came("userFills").len(), 8);
}

#[test]
fn an_act_refused_for_the_limit_is_told_and_never_sent_again() {
    let mut bench = Bench::start(1, How::default());
    bench.enable();
    assert_eq!(bench.ask("cancel an order"), "done");
    bench.run(30);
    // The account's own limit is spent elsewhere: the next poll of the
    // open orders is refused, and nothing else is polled for a minute.
    bench.answers(|how| how.refuses_reads = true);
    let polled = bench.came("frontendOpenOrders").len();
    while bench.came("frontendOpenOrders").len() == polled {
        bench.run(1);
    }
    let reads = bench.reads();
    bench.run(30);
    assert_eq!(bench.reads(), reads, "polls are quiet");

    // An act is tried all the same, and goes through if it is taken.
    assert_eq!(bench.ask("cancel an order"), "done");
    assert_eq!(bench.came("cancel").len(), 2);
    // Refused, it says so, and stays unsent however long it is waited.
    bench.answers(|how| how.refuses_acts = true);
    for (act, posts) in [
        ("cancel an order", "cancel"),
        ("place a limit order", "order"),
    ] {
        let sent = bench.came(posts).len();
        let said = bench.ask(act);
        assert!(said.starts_with("Hyperliquid refused it: "), "{said}");
        assert!(
            said.ends_with("It will not be sent again by itself."),
            "{said}"
        );
        assert_eq!(bench.came(posts).len(), sent + 1);
    }
    bench.answers(|how| *how = How::default());
    let sent = (bench.came("cancel").len(), bench.came("order").len());
    bench.run(6 * 60);
    assert_eq!(
        (bench.came("cancel").len(), bench.came("order").len()),
        sent
    );
    assert!(bench.reads() > reads, "polls go on");
}

#[test]
fn an_act_whose_answer_is_lost_is_sent_once() {
    let mut bench = Bench::start(8, How::default());
    bench.enable();
    bench.answers(|how| {
        how.delay = Duration::from_millis(600);
        how.loses_acts = true;
    });
    for (act, posts) in ACTS {
        let sent = bench.came(posts).len();
        let said = bench.ask(act);
        assert!(said.contains("the connection was lost"), "{act}: {said}");
        assert_eq!(bench.came(posts).len(), sent + 1, "{act}");
    }
    bench.answers(|how| how.loses_acts = false);
    let sent = ACTS.map(|(_, posts)| bench.came(posts).len());
    bench.run(6 * 60);
    assert_eq!(ACTS.map(|(_, posts)| bench.came(posts).len()), sent);
}

#[test]
fn an_order_that_waited_too_long_for_its_price_is_not_sent() {
    let mut bench = Bench::start(0, How::default());
    bench.enable();
    // Within moments it is only slow.
    bench.answers(|how| how.slow = Some(("allMids", Duration::from_secs(2))));
    assert_eq!(bench.ask("place a market order"), "done");
    assert_eq!(bench.came("order").len(), 1);
    bench.run(10);
    bench.answers(|how| how.slow = Some(("allMids", Duration::from_secs(8))));
    bench.app.press("place a market order").unwrap();
    bench.run(20);
    let said = "said place a market order: Hyperliquid took too long to say what this needs \
                first, so nothing was sent. Try again.";
    assert!(bench.app.shows(said), "{:?}", bench.app.screen().texts());
    assert_eq!(bench.came("order").len(), 1);
}

#[test]
fn polls_and_trading_together_stay_under_the_limit() {
    let mut bench = Bench::start(
        50,
        How {
            delay: Duration::from_millis(150),
            ..How::default()
        },
    );
    bench.enable();
    // An act every ten seconds, past the first refresh of what is watched.
    for turn in 0..36 {
        assert_eq!(bench.ask(ACTS[turn % ACTS.len()].0), "done");
        bench.run(10);
    }
    let came = bench.served.came.lock().unwrap();
    let in_the_minute_from = |from: f64| -> u64 {
        let within = came
            .iter()
            .filter(|(at, ..)| (from..from + 60_000.0).contains(at));
        within.map(|(.., weight)| weight).sum()
    };
    let most = came.iter().map(|(at, ..)| in_the_minute_from(*at)).max();
    // The polls' half, what a history may weigh past it, and trading's
    // reserve: a third of the limit is never planned.
    assert!(most <= Some(u64::from(WEIGHT_LIMIT) * 2 / 3), "{most:?}");
}
