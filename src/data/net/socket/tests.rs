//! The shared socket over a server that is not there, on a clock the test
//! moves: what becomes of a connection when the network goes, comes back,
//! is slow or says nothing for a while.
//!
//! The test and the app's root run on different threads, so the app finds
//! its [`Desk`] by an id the test puts in its storage ([`RENDEZVOUS`]).

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use nsh_core::{
    platform::{Network, NetworkKind, Os},
    prelude::*,
    storage::Storage,
    time::Clock,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, MemoryStorage};

use super::{watch::Pace, *};

/// The storage key a test's app finds its desk by.
const RENDEZVOUS: &str = "lattice.test.socket";

/// Topics are words: `sub book` is answered `ok book`, data is `book=1`.
struct Words;

impl SocketProtocol for Words {
    type Topic = &'static str;
    type Message = String;

    fn key(&self, topic: &Self::Topic) -> String {
        (*topic).to_owned()
    }

    fn channel<'a>(&self, topic: &'a Self::Topic) -> &'a str {
        topic
    }

    fn subscribe_frame(&self, topic: &Self::Topic) -> String {
        format!("sub {topic}")
    }

    fn unsubscribe_frame(&self, topic: &Self::Topic) -> String {
        format!("unsub {topic}")
    }

    fn ping_frame(&self) -> Option<String> {
        Some("ping".to_owned())
    }

    fn decode(
        &self,
        frame: &WebSocketData,
        _known: &dyn Fn(&str) -> bool,
    ) -> Inbound<Self::Message> {
        let WebSocketData::Text(text) = frame else {
            return Inbound::Malformed;
        };
        if text == "pong" {
            return Inbound::Pong;
        }
        if let Some(topic) = text.strip_prefix("ok ") {
            return Inbound::Acknowledged(topic.to_owned());
        }
        match text.split_once('=') {
            Some((topic, value)) => Inbound::Data {
                route: Route::Topic(topic.to_owned()),
                message: value.to_owned(),
            },
            None => Inbound::Malformed,
        }
    }
}

/// What a topic went through, in order: when (Unix milliseconds), the topic,
/// and its phase or the data it got.
type Heard = Vec<(f64, &'static str, String)>;

/// What a test and its app share.
#[derive(Clone)]
struct Desk {
    server: ScriptedSocket,
    /// Whether the server answers pings by itself.
    answers: Arc<AtomicBool>,
    heard: Arc<Mutex<Heard>>,
}

static DESKS: Mutex<Option<HashMap<String, Desk>>> = Mutex::new(None);
static NEXT_DESK: AtomicU64 = AtomicU64::new(1);

/// Two topics wanted from the start, `book` and `fills`, a third (`more`)
/// while the test wants it, and what the socket says of itself.
#[component]
fn Reader() -> impl IntoElement {
    let id = Storage::get_item(RENDEZVOUS).expect("the test names its desk");
    let desk = DESKS.lock().unwrap().as_ref().unwrap()[&id].clone();
    let board = StatusBoard::new();
    let socket = SharedSocket::with_transport(
        Words,
        SocketConfig::new("wss://words.test"),
        desk.server.transport(),
        board,
        "words",
        "Words",
    );
    let heard = desk.heard;
    let subscribe = {
        let socket = socket.clone();
        move |topic: &'static str| {
            let (data, phases) = (heard.clone(), heard.clone());
            socket.subscribe_with_phase(
                topic,
                move |value: &String| {
                    let entry = (unix_ms(), topic, value.clone());
                    data.lock().unwrap().push(entry);
                },
                move |phase| {
                    let entry = (unix_ms(), topic, format!("{phase:?}"));
                    phases.lock().unwrap().push(entry);
                },
            )
        }
    };
    let held = Rc::new(RefCell::new(HashMap::from([
        ("book", subscribe("book")),
        ("fills", subscribe("fills")),
    ])));
    let link = signal(String::new());
    let control = |label: &'static str, act: Rc<dyn Fn()>| {
        view()
            .role(AccessibilityRole::Button)
            .label(label)
            .on_press(move || act())
            .child(text(label))
    };
    let (taken, let_go) = (held.clone(), held.clone());
    view()
        .size_full()
        .flex_col()
        .child(control(
            "want more",
            Rc::new(move || drop(taken.borrow_mut().insert("more", subscribe("more")))),
        ))
        .child(control(
            "let go of fills",
            Rc::new(move || drop(let_go.borrow_mut().remove("fills"))),
        ))
        .child(control(
            "let go of all",
            Rc::new(move || held.borrow_mut().clear()),
        ))
        .child(control(
            "look",
            Rc::new(move || {
                let details = socket.details();
                let unrouted = details.status.unrouted.frames;
                let state = details.link.expect("a socket has a link").state;
                link.set(format!("{state:?}, {unrouted} unrouted"));
            }),
        ))
        .child(text(move || format!("health {:?}", board.overall())))
        .child(text(move || format!("link {}", link.get())))
}

struct Bench {
    app: Headless,
    desk: Desk,
}

impl Bench {
    /// An app that opened its first connection and was answered.
    fn start() -> Self {
        let answers = Arc::new(AtomicBool::new(true));
        let desk = Desk {
            server: ScriptedSocket::new({
                let answers = answers.clone();
                move |frame| match frame.split_once(' ') {
                    Some(("sub", topic)) => vec![format!("ok {topic}")],
                    None if answers.load(Ordering::Relaxed) => vec!["pong".to_owned()],
                    _ => Vec::new(),
                }
            }),
            answers,
            heard: Arc::default(),
        };
        let id = NEXT_DESK.fetch_add(1, Ordering::Relaxed).to_string();
        DESKS
            .lock()
            .unwrap()
            .get_or_insert_default()
            .insert(id.clone(), desk.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Reader>());
        config.storage = Some(MemoryStorage::new([(RENDEZVOUS.to_owned(), id)]));
        config.clock = Clock::manual(SystemTime::now());
        config.environment.os = Os::Windows;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("health Healthy").unwrap();
        // What comes later is told from what the start brought by the clock.
        app.run_for(Duration::from_millis(100)).unwrap();
        assert_eq!(desk.server.connections(), 1);
        Self { app, desk }
    }

    fn server(&self) -> &ScriptedSocket {
        &self.desk.server
    }

    fn run(&mut self, seconds: f64) {
        self.app.run_for(Duration::from_secs_f64(seconds)).unwrap();
    }

    /// The book speaks five times a second for `seconds`.
    fn stream(&mut self, seconds: u32) {
        for _ in 0..seconds * 5 {
            self.server().push("book=1");
            self.run(0.2);
        }
    }

    fn now(&self) -> f64 {
        self.app.clock().unix_ms()
    }

    /// What `topic` went through since `since`, its data left out.
    fn phases(&self, topic: &str, since: f64) -> Vec<String> {
        let heard = self.desk.heard.lock().unwrap();
        heard
            .iter()
            .filter(|(at, of, what)| *at >= since && *of == topic && what != "1")
            .map(|(_, _, what)| what.clone())
            .collect()
    }

    /// How many seconds after `since` `topic` was first told `what`.
    fn after(&self, topic: &str, what: &str, since: f64) -> f64 {
        let heard = self.desk.heard.lock().unwrap();
        let found = heard
            .iter()
            .find(|(at, of, said)| *at >= since && *of == topic && said == what);
        (found
            .unwrap_or_else(|| panic!("{topic} was never told {what}"))
            .0
            - since)
            / 1_000.0
    }

    fn pings(&self) -> usize {
        let sent = self.server().sent();
        sent.iter().filter(|frame| *frame == "ping").count()
    }

    fn link(&mut self, reads: &str) {
        self.app.press("look").unwrap();
        self.app.wait_for(&format!("link {reads}")).unwrap();
    }
}

#[test]
fn a_stream_that_stops_is_doubted_in_seconds_and_no_topic_passes_for_live() {
    let mut bench = Bench::start();
    bench.stream(5);
    assert_eq!(bench.phases("book", 0.0).last().unwrap(), "Live");
    let cut = bench.now();
    bench.server().lose();
    bench.run(5.0);

    let doubted = bench.after("book", "Silent", cut);
    assert!((3.0..5.0).contains(&doubted), "{doubted}");
    // A topic that had nothing to say is in doubt with the rest.
    assert_eq!(bench.phases("fills", cut), ["Silent"]);
    bench.app.wait_for("health Degraded").unwrap();
    bench.link("Silent, 0 unrouted");
}

/// An outage of `seconds` that the connection does not live through: how
/// long after the network's return the book is live again.
fn outage(seconds: f64) -> f64 {
    let mut bench = Bench::start();
    bench.stream(3);
    let cut = bench.now();
    bench.server().lose();
    bench.run(seconds);
    // What was being opened is as lost as what was open.
    bench.server().restore(false);
    let back = bench.now();
    for _ in 0..100 {
        bench.run(0.2);
        bench.server().push("book=1");
    }
    assert_eq!(
        bench.phases("book", cut),
        ["Silent", "Connecting", "Subscribing", "Subscribed", "Live"],
        "after {seconds}s"
    );
    // Every topic is subscribed on the connection that replaced it, once.
    let newest = bench.server().connections();
    assert_eq!(
        bench.server().sent_on(newest)[..2],
        ["sub book", "sub fills"]
    );
    bench.app.wait_for("health Healthy").unwrap();
    bench.after("book", "Live", back)
}

#[test]
fn a_connection_that_died_without_a_word_is_replaced_soon_after_the_return() {
    // Noticing takes about four seconds, whatever the outage; past that,
    // the return waits for the next attempt at most.
    for seconds in [1.0, 3.0, 12.0, 30.0, 47.0] {
        let took = outage(seconds);
        assert!(took < 6.0, "{took}s after an outage of {seconds}s");
    }
    let took = outage(300.0);
    assert!(took < 16.0, "{took}s after five minutes");
}

#[test]
fn a_connection_that_lives_through_a_loss_goes_on_as_if_nothing_had_happened() {
    let mut bench = Bench::start();
    bench.stream(3);
    let cut = bench.now();
    bench.server().lose();
    bench.server().push_on(1, "book=2");
    bench.run(30.0);
    let tried = bench.server().connections();
    assert!(tried > 1, "another is being opened meanwhile");

    bench.server().restore(true);
    bench.run(1.0);
    // Both can speak now, and the one that was there is kept: no topic lost
    // its connection, and none is subscribed again.
    assert_eq!(bench.phases("book", cut), ["Silent", "Live", "2"]);
    assert_eq!(bench.phases("fills", cut), ["Silent", "Subscribed"]);
    let subscribed = bench.server().sent();
    let subscribed = subscribed.iter().filter(|frame| *frame == "sub book");
    assert_eq!(subscribed.count(), 1);
    bench.app.wait_for("health Healthy").unwrap();
    bench.link("Open, 0 unrouted");

    bench.stream(60);
    assert_eq!(bench.server().connections(), tried);
}

#[test]
fn a_connection_in_doubt_is_heard_before_another_is_tried() {
    for closes in [false, true] {
        let mut bench = Bench::start();
        bench.stream(3);
        let cut = bench.now();
        bench.desk.answers.store(false, Ordering::Relaxed);
        while bench.phases("book", cut).is_empty() {
            bench.run(0.05);
        }
        assert_eq!(bench.server().connections(), 1, "the next try is to come");
        bench.desk.answers.store(true, Ordering::Relaxed);
        if closes {
            bench.server().sever_on(1);
            bench.run(0.05);
            assert_eq!(bench.phases("book", cut), ["Silent", "Connecting"]);
            bench.run(5.0);
            assert_eq!(bench.phases("book", cut).last().unwrap(), "Subscribed");
        } else {
            bench.server().push_on(1, "book=2");
            bench.stream(20);
            assert_eq!(bench.phases("book", cut), ["Silent", "Live", "2"]);
            assert_eq!(bench.server().connections(), 1);
        }
    }
}

#[test]
fn topics_wanted_and_let_go_while_in_doubt_stand_on_whichever_is_kept() {
    for survive in [true, false] {
        let mut bench = Bench::start();
        bench.stream(3);
        bench.server().lose();
        bench.run(6.0);
        bench.link("Silent, 0 unrouted");
        bench.app.press("want more").unwrap();
        bench.app.press("let go of fills").unwrap();
        bench.run(3.0);
        bench.server().restore(survive);
        for _ in 0..50 {
            bench.run(0.2);
            bench.server().push_on(1, "fills=1");
        }

        let kept = if survive {
            1
        } else {
            bench.server().connections()
        };
        let sent = bench.server().sent_on(kept);
        assert!(sent.contains(&"sub more".to_owned()), "{sent:?}");
        assert_eq!(sent.contains(&"unsub fills".to_owned()), survive);
        assert_eq!(bench.phases("more", 0.0).last().unwrap(), "Subscribed");
        // Let go on the connection that had it: its last frames are expected.
        bench.link("Open, 0 unrouted");
    }
}

#[test]
fn a_doubted_connection_that_closes_leaves_its_topics_waiting_for_the_next() {
    let mut bench = Bench::start();
    bench.stream(3);
    let cut = bench.now();
    // It answers nothing more, and takes no other connection for now.
    bench.desk.answers.store(false, Ordering::Relaxed);
    bench.server().refuse();
    bench.run(8.0);
    // What is no frame of the server's is no sign of it.
    bench.server().push_on(1, "gibberish");
    bench.run(0.1);
    assert_eq!(bench.phases("book", cut), ["Silent"]);
    bench.desk.answers.store(true, Ordering::Relaxed);
    bench.server().restore(true);
    bench.server().sever_on(1);
    bench.run(0.1);
    assert_eq!(bench.phases("book", cut)[..2], ["Silent", "Connecting"]);
    bench.run(5.0);
    assert_eq!(bench.phases("book", cut).last().unwrap(), "Subscribed");
}

#[test]
fn a_quiet_connection_is_kept_and_seldom_asked() {
    let mut bench = Bench::start();
    let start = bench.now();
    bench.run(600.0);
    assert_eq!(bench.server().connections(), 1);
    assert!(bench.phases("book", start).is_empty());
    let pings = bench.pings();
    assert!((55..=65).contains(&pings), "{pings} pings in ten minutes");
}

#[test]
fn a_stream_is_asked_every_twenty_seconds_and_needs_no_pong() {
    let mut bench = Bench::start();
    // A backlog keeps every pong behind it.
    bench.desk.answers.store(false, Ordering::Relaxed);
    let start = bench.now();
    bench.stream(600);
    assert_eq!(bench.server().connections(), 1);
    assert_eq!(bench.phases("book", start), ["Live"]);
    let pings = bench.pings();
    assert!((28..=31).contains(&pings), "{pings} pings in ten minutes");
}

#[test]
fn a_slow_link_is_given_the_time_it_takes() {
    let mut bench = Bench::start();
    bench.desk.answers.store(false, Ordering::Relaxed);
    let start = bench.now();
    // Every answer takes longer than the shortest wait allows a fast link,
    // now and then twice as long as usual.
    let mut answered = 0;
    let mut slow = 1.6;
    while bench.now() - start < 600_000.0 {
        bench.run(0.1);
        if bench.pings() > answered {
            answered = bench.pings();
            bench.run(slow);
            bench.server().push("pong");
            slow = if answered % 5 == 0 { 3.2 } else { 1.6 };
        }
    }
    assert!(answered > 40);
    assert_eq!(bench.server().connections(), 1);
    assert!(bench.phases("book", start).is_empty());
}

#[test]
fn silence_the_engine_was_not_there_to_hear_is_not_the_servers() {
    let mut bench = Bench::start();
    bench.stream(3);
    bench.desk.answers.store(false, Ordering::Relaxed);
    let start = bench.now();
    let before = bench.pings();
    bench.run(2.1);
    assert_eq!(bench.pings(), before + 1);
    // The answer comes while the engine is held up for half a minute, and
    // is read a moment after the wait for it is over.
    bench.app.fast_forward(Duration::from_secs(30)).unwrap();
    bench.run(0.5);
    bench.server().push("pong");
    bench.run(1.0);
    assert!(bench.phases("book", start).is_empty());
    assert_eq!(bench.server().connections(), 1);
    // Held up or not, a server that never answers is found out.
    for _ in 0..8 {
        bench.app.fast_forward(Duration::from_secs(20)).unwrap();
    }
    bench.run(3.0);
    assert_eq!(bench.phases("book", start)[0], "Silent");
}

#[test]
fn a_device_that_wakes_asks_at_once() {
    let mut bench = Bench::start();
    // Quiet for a while: it would be asked in several seconds.
    bench.run(60.0);
    bench.server().lose();
    bench.server().restore(false);
    let (woke, before) = (bench.now(), bench.pings());
    bench
        .app
        .set_environment("the device wakes", |device| device.wake_count += 1)
        .unwrap();
    bench.run(0.1);
    assert_eq!(bench.pings(), before + 1);
    bench.run(4.0);
    let doubted = bench.after("fills", "Silent", woke);
    assert!(doubted < 2.5, "{doubted}");
    let live = bench.after("fills", "Subscribed", woke);
    assert!(live < 3.0, "{live}");
    // Asked, a connection that is there answers and stays.
    let connections = bench.server().connections();
    bench
        .app
        .set_environment("it wakes again", |device| device.wake_count += 1)
        .unwrap();
    bench.run(30.0);
    assert_eq!(bench.server().connections(), connections);
}

#[test]
fn a_network_that_comes_back_ends_the_backoff() {
    let mut bench = Bench::start();
    bench.server().refuse();
    bench.server().sever();
    bench.run(120.0);
    bench
        .app
        .set_environment("offline", |device| {
            device.network = Network::new(NetworkKind::None);
        })
        .unwrap();
    bench.run(0.1);
    bench.server().restore(false);
    let (back, tried) = (bench.now(), bench.server().connections());
    bench
        .app
        .set_environment("online", |device| {
            device.network = Network::new(NetworkKind::Wifi);
        })
        .unwrap();
    bench.run(0.1);
    assert_eq!(bench.server().connections(), tried + 1);
    assert!(bench.after("book", "Subscribed", back) < 0.1);
}

#[test]
fn a_server_that_refuses_is_tried_steadily_and_not_hammered() {
    let mut bench = Bench::start();
    let cut = bench.now();
    bench.server().refuse();
    bench.server().sever();
    bench.run(60.0);
    let minute = bench.server().connections() - 1;
    assert!((14..=32).contains(&minute), "{minute} in the first minute");
    bench.run(240.0);
    let later = bench.server().connections() - 1 - minute;
    assert!((28..=66).contains(&later), "{later} in four minutes more");
    bench.app.wait_for("health Failing").unwrap();

    bench.server().restore(false);
    bench.run(9.0);
    assert_eq!(
        bench.phases("book", cut),
        ["Connecting", "Subscribing", "Subscribed"]
    );
}

#[test]
fn with_nothing_wanted_nothing_is_open_and_nothing_is_asked() {
    let mut bench = Bench::start();
    bench.app.press("let go of all").unwrap();
    bench.run(3.0);
    let sent = bench.server().sent().len();
    bench.run(120.0);
    assert_eq!(bench.server().sent().len(), sent);
    bench.link("Idle, 0 unrouted");

    // Let go while in doubt, neither connection is kept.
    let mut bench = Bench::start();
    bench.stream(3);
    bench.server().lose();
    bench.run(6.0);
    bench.app.press("let go of all").unwrap();
    bench.run(3.0);
    let tried = bench.server().connections();
    bench.server().restore(true);
    bench.run(60.0);
    assert_eq!(bench.server().connections(), tried);
    bench.link("Idle, 0 unrouted");
}

#[test]
fn a_handshake_is_given_what_the_last_one_took_several_times_over() {
    let secs = Duration::from_secs;
    let mut pace = Pace::default();
    assert_eq!(pace.handshake(4, secs(15)), secs(15), "nothing is known");
    pace.opened(Duration::from_millis(300));
    let given = |pace: &Pace| [0, 1, 2, 3, 4, 6, 7].map(|n| pace.handshake(n, secs(15)).as_secs());
    // The first try of all is attempt 0; every third is given longer.
    assert_eq!(given(&pace), [5, 5, 5, 10, 5, 15, 5]);
    pace.opened(secs(2));
    assert_eq!(given(&pace), [10, 10, 10, 15, 10, 15, 10]);
}

#[test]
fn waits_are_spread_over_their_second_half() {
    let spreads: Vec<f64> = (0..200).map(|_| watch::spread()).collect();
    assert!(spreads.iter().all(|spread| (0.5..=1.0).contains(spread)));
    assert!(spreads.iter().any(|spread| *spread < 0.7));
    assert!(spreads.iter().any(|spread| *spread > 0.8));
}
