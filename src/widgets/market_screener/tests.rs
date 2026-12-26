use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubReply, StubResponse, StubRoute};
use serde_json::json;

use crate::{
    data::ferris::universe::testing::{capabilities, priced, reply, traded},
    layout,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        WidgetKind,
        common::ferris_bench::{FERRIS, answer, services, start_manual},
        picker::Picker,
    },
};

/// A screener on the first of two pages, and a press that shows the other.
#[component]
fn Pages() -> impl IntoElement {
    let services = services();
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    let kind = WidgetKind::from_id("market-screener").expect("the screener is registered");
    layout::spawn(&mut saved, kind);
    layout::add_page(&mut saved);
    layout::select_page(&mut saved, 1);
    let workspace = signal(saved);
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .test_id("turn")
                .role(AccessibilityRole::Button)
                .on_press(move || {
                    workspace.update(|workspace| {
                        let other = 3 - workspace.active_page_id;
                        layout::select_page(workspace, other);
                    });
                })
                .child(text("Turn the page")),
        )
        .child(layout::workspace(workspace, Picker::new()))
}

/// Bybit's linear perpetuals: one market, whose mark price is what
/// [`mark`] gives for how many times they were asked for, and which
/// answers nothing while `down`.
struct Bybit {
    asked: AtomicUsize,
    down: AtomicBool,
}

fn mark(answer: usize) -> String {
    format!("7{answer:03}.25")
}

fn start() -> (Headless, Arc<Bybit>) {
    let bybit = Arc::new(Bybit {
        asked: AtomicUsize::new(0),
        down: AtomicBool::new(false),
    });
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities("bybit")).expect("the capabilities");
    let stats = {
        let bybit = bybit.clone();
        move |request: nsh_engine::HttpRequest, to: StubReply| {
            let nsh_engine::HttpBody::Bytes(body) = &request.body else {
                panic!("a statistics request has a body");
            };
            let asked: serde_json::Value = serde_json::from_slice(body).expect("JSON");
            let params = &asked["params"];
            if params["category"] == "inverse" || params["type"] != "perp" {
                return answer(to, 200, &reply(Vec::new()));
            }
            if bybit.down.load(Ordering::SeqCst) {
                return answer(to, 502, &json!({}));
            }
            let mark = mark(bybit.asked.fetch_add(1, Ordering::SeqCst) + 1);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
            let mut market = traded("bybit", "BTC", "USDT", "1", 5e9);
            market["fields"]["volume24h"]["receivedTimestamp"] = now.into();
            answer(
                to,
                200,
                &reply(vec![priced(market, "markPrice", &mark, now)]),
            );
        }
    };
    let (mut app, _) = start_manual(
        nsh_testing::windowed_root::<Pages>(),
        vec![
            (
                format!("GET {FERRIS}/v1/capabilities"),
                StubRoute::Response(discovered),
            ),
            (
                format!("POST {FERRIS}/v1/fetchMarketStats"),
                StubRoute::Handler(Arc::new(stats)),
            ),
        ],
    );
    app.wait_for(&mark(1)).expect("the first statistics");
    (app, bybit)
}

/// Everything sent to be drawn from now on, as text.
fn drawn(app: &mut Headless) -> Arc<Mutex<String>> {
    let drawn = Arc::new(Mutex::new(String::new()));
    let seen = drawn.clone();
    app.observe(move |_, batch| {
        seen.lock()
            .expect("what was drawn")
            .push_str(&format!("{batch:?}"));
    });
    drawn
}

const WAITING: &str = "Waiting for statistics";

#[test]
fn a_screener_shown_again_has_its_rows_in_the_first_frame() {
    let (mut app, bybit) = start();
    app.press("id:turn").unwrap();
    assert!(!app.shows(&mark(1)));
    let drawn = drawn(&mut app);
    app.press("id:turn").unwrap();
    // Nothing new since: the same rows, never an empty table on the way.
    assert_eq!(bybit.asked.load(Ordering::SeqCst), 1);
    assert!(app.shows(&mark(1)));
    assert!(!drawn.lock().unwrap().contains(WAITING));
}

#[test]
fn what_arrived_while_a_screener_was_hidden_is_all_it_draws() {
    let (mut app, bybit) = start();
    app.press("id:turn").unwrap();
    app.run_for(Duration::from_secs(12)).unwrap();
    let last = bybit.asked.load(Ordering::SeqCst);
    assert!(last > 1, "a hidden screener keeps polling");
    let drawn = drawn(&mut app);
    app.press("id:turn").unwrap();
    assert!(app.shows(&mark(last)));
    let drawn = drawn.lock().unwrap();
    assert!(drawn.contains(&mark(last)));
    assert!(!drawn.contains(&mark(1)), "an old price was drawn");
    assert!(!drawn.contains(WAITING));
}

#[test]
fn prices_that_went_stale_while_a_screener_was_hidden_say_so_when_it_shows() {
    let (mut app, bybit) = start();
    let reads = |app: &Headless, says: &str| {
        let texts = app.screen().texts();
        texts.iter().any(|text| text.contains(says))
    };
    assert!(!reads(&app, "STALE"));
    app.press("id:turn").unwrap();
    bybit.down.store(true, Ordering::SeqCst);
    app.run_for(Duration::from_secs(90)).unwrap();
    app.pause_clock().unwrap();
    app.press("id:turn").unwrap();
    assert!(
        reads(&app, &mark(1)) && reads(&app, "STALE"),
        "{:?}",
        app.screen().texts()
    );
}
