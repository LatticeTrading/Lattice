//! The transport against a real server on the loopback interface, with the
//! engine's thread held up while messages arrive.

use std::{
    cell::RefCell,
    io::Write,
    net::TcpListener,
    rc::Rc,
    sync::{Mutex, mpsc as std_mpsc},
    thread,
    time::Instant,
};

use nsh_core::{prelude::*, time::Clock};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;
use tokio_tungstenite::tungstenite::{WebSocket, accept};

use super::*;

/// Far longer than anything here takes.
const LONG: Duration = Duration::from_secs(20);

type Connection = Rc<RefCell<Option<Box<dyn WebSocketTask>>>>;
/// What a test does with each event, on the engine's thread; it may use the
/// connection, or drop it.
type OnEvent = Box<dyn FnMut(WebSocketEvent, &Connection) + Send>;

/// What the next [`Harness`] connects to. Tests take turns starting one.
static NEXT: Mutex<Option<(u16, OnEvent)>> = Mutex::new(None);
static TURN: Mutex<()> = Mutex::new(());

#[component]
fn Harness() -> impl IntoElement {
    let next = NEXT.lock().unwrap().take();
    let held = Connection::default();
    if let Some((port, mut on_event)) = next {
        let connection = held.clone();
        let task = NativeTransport {
            replaced_by: Some(book),
        }
        .connect(
            WebSocketRequest {
                url: format!("ws://127.0.0.1:{port}/"),
                protocols: Vec::new(),
                headers: Vec::new(),
            },
            Box::new(move |event| on_event(event, &connection)),
        );
        *held.borrow_mut() = Some(task.unwrap());
    }
    cleanup(move || drop(held.take()));
    text("up")
}

/// `book 7` is replaced by any later `book`.
fn book(message: &str) -> Option<&str> {
    message.starts_with("book").then_some("book")
}

/// An app connected to a server that does `serve` with the connection.
fn start(
    serve: impl FnOnce(WebSocket<std::net::TcpStream>) + Send + 'static,
    on_event: impl FnMut(WebSocketEvent, &Connection) + Send + 'static,
) -> Headless {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(accept(listener.accept().unwrap().0).unwrap()));
    let _turn = TURN.lock().unwrap();
    *NEXT.lock().unwrap() = Some((port, Box::new(on_event)));
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.clock = Clock::system();
    let mut app = Headless::start(config).unwrap();
    app.wait_for("up").unwrap();
    app
}

/// Keeps the thread for `time`, as handling a message does.
fn work(time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        std::hint::spin_loop();
    }
}

#[test]
fn a_backlog_lets_input_through_and_arrives_whole_and_in_order() {
    const COUNT: usize = 3_000;
    let (sent, all_sent) = std_mpsc::channel();
    let (handled, seen) = std_mpsc::channel();
    let (blocked, holding) = std_mpsc::channel();
    let taken = Arc::new(Mutex::new(0));
    let count = taken.clone();
    let app = start(
        move |mut socket| {
            for number in 0..COUNT {
                socket.send(Message::text(number.to_string())).unwrap();
            }
            sent.send(()).unwrap();
            // Kept open until the app has gone.
            while socket.read().is_ok() {}
        },
        move |event, _| {
            let WebSocketEvent::Message(WebSocketData::Text(text)) = event else {
                return;
            };
            if text == "0" {
                // Held up until the whole backlog is there, and the input.
                blocked.send(()).unwrap();
                all_sent.recv_timeout(LONG).unwrap();
                thread::sleep(Duration::from_millis(50));
            }
            work(Duration::from_micros(50));
            *count.lock().unwrap() += 1;
            handled.send(text).unwrap();
        },
    );
    holding.recv_timeout(LONG).unwrap();
    let (answer, answered) = std_mpsc::channel();
    app.engine().control().work_counts(move |_| {
        answer.send(*taken.lock().unwrap()).unwrap();
    });
    // 4 ms of 50 us each are 80; without giving way it is every one of them.
    let before_input = answered.recv_timeout(LONG).unwrap();
    assert!(before_input < COUNT / 4, "{before_input} messages first");
    for number in 0..COUNT {
        assert_eq!(seen.recv_timeout(LONG).unwrap(), number.to_string());
    }
}

#[test]
fn of_a_backlog_of_books_only_the_newest_is_handed_on() {
    let (sent, all_sent) = std_mpsc::channel();
    let (handled, seen) = std_mpsc::channel();
    let _app = start(
        move |mut socket| {
            for message in ["first", "book 1", "trade 1", "book 2", "trade 2", "book 3"] {
                socket.send(Message::text(message)).unwrap();
            }
            socket.close(None).unwrap();
            sent.send(()).unwrap();
            while socket.read().is_ok() {}
        },
        move |event, _| match event {
            WebSocketEvent::Message(WebSocketData::Text(text)) => {
                if text == "first" {
                    all_sent.recv_timeout(LONG).unwrap();
                    thread::sleep(Duration::from_millis(50));
                }
                handled.send(text).unwrap();
            }
            WebSocketEvent::Close { was_clean, .. } => {
                handled.send(format!("closed: {was_clean}")).unwrap();
            }
            _ => {}
        },
    );
    for expected in ["first", "trade 1", "trade 2", "book 3", "closed: true"] {
        assert_eq!(seen.recv_timeout(LONG).unwrap(), expected);
    }
}

#[test]
fn a_flood_neither_holds_up_what_is_sent_nor_outlives_the_connection() {
    let (told, server_told) = std_mpsc::channel();
    let (dropped, gone) = std_mpsc::channel();
    let after = Arc::new(Mutex::new(0));
    let late = after.clone();
    let mut stopped = false;
    let app = start(
        move |mut socket| {
            // It floods and listens at once: the frames go out past the
            // `WebSocket`, which would wait for a message before the next.
            let mut out = socket.get_ref().try_clone().unwrap();
            thread::spawn(move || {
                let frame = |number: u64| {
                    let text = number.to_string();
                    [&[0x81, text.len() as u8], text.as_bytes()].concat()
                };
                for hundred in 0.. {
                    let frames = hundred * 100 + 1..=(hundred + 1) * 100;
                    let frames: Vec<u8> = frames.flat_map(frame).collect();
                    if out.write_all(&frames).is_err() {
                        return;
                    }
                }
            });
            while let Ok(message) = socket.read() {
                if let Message::Text(text) = message {
                    told.send(text.to_string()).unwrap();
                }
            }
        },
        move |event, connection| {
            let WebSocketEvent::Message(WebSocketData::Text(text)) = event else {
                return;
            };
            if stopped {
                *late.lock().unwrap() += 1;
                return;
            }
            work(Duration::from_micros(200));
            match text.as_str() {
                "10" => connection
                    .borrow_mut()
                    .as_mut()
                    .unwrap()
                    .send(WebSocketData::Text("subscribe".to_owned()))
                    .unwrap(),
                "400" => {
                    stopped = true;
                    drop(connection.take());
                    dropped.send(()).unwrap();
                }
                _ => {}
            }
        },
    );
    assert_eq!(server_told.recv_timeout(LONG).unwrap(), "subscribe");
    gone.recv_timeout(LONG).unwrap();
    let (answer, answered) = std_mpsc::channel();
    app.engine()
        .control()
        .work_counts(move |_| answer.send(()).unwrap());
    answered.recv_timeout(LONG).unwrap();
    assert_eq!(*after.lock().unwrap(), 0);
}
