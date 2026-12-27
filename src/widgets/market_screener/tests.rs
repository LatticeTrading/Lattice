use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use nsh_core::{element::Root, prelude::*};
use nsh_testing::{DragOptions, Headless, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::json;

use super::ScreenerSettings;
use crate::{
    data::ferris::{
        AssetClass,
        universe::testing::{capabilities, priced, reply, traded},
    },
    layout,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        WidgetKind,
        common::{
            choice::Choice,
            ferris_bench::{self, FERRIS, Routes, answer, services, start_manual, workspace_of},
        },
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
    let (mut app, bybit, _) = start_at(nsh_testing::windowed_root::<Pages>(), Vec::new());
    app.wait_for(&mark(1)).expect("the first statistics");
    (app, bybit)
}

/// The app at `root` over the statistics of a [`Bybit`], and `routes`.
fn start_at(root: Root, routes: Routes) -> (Headless, Arc<Bybit>, Arc<StubNetwork>) {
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
    let mut all = routes;
    all.extend([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarketStats"),
            StubRoute::Handler(Arc::new(stats)),
        ),
    ]);
    let (app, network) = start_manual(root, all);
    (app, bybit, network)
}

/// A screener with its settings saved as `saved`.
fn saved_as(saved: serde_json::Value) -> impl IntoElement {
    let kind = WidgetKind::from_id("market-screener").expect("the screener is registered");
    workspace_of(kind, Some(saved))
}

/// A screener of stocks, with what they moved since New York closed.
#[component]
fn Stocks() -> impl IntoElement {
    saved_as(json!({
        "columns": ["markPrice", "sinceUsClose", "class"], "classes": ["stock"],
    }))
}

/// A screener of the mark prices alone.
#[component]
fn Marks() -> impl IntoElement {
    saved_as(json!({ "columns": ["markPrice"] }))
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

#[test]
fn classes_are_saved_and_read_leniently() {
    let read = |saved: serde_json::Value| ScreenerSettings::from(saved);
    let all = read(json!({}));
    assert_eq!(all.classes(), None);
    let but_crypto = all.with_class_toggled(AssetClass::Crypto);
    let saved = json!({
        "classes": ["stock", "index", "commodity", "fx", "preIpo", "rates"],
    });
    assert_eq!(serde_json::to_value(&but_crypto).unwrap(), saved);
    assert_eq!(read(saved), but_crypto);
    assert_eq!(but_crypto.with_class_toggled(AssetClass::Crypto), all);
    // None at all is a choice; one that names nothing known is not.
    assert_eq!(read(json!({ "classes": [] })).classes(), Some(&[][..]));
    assert_eq!(read(json!({ "classes": ["meme", 1] })), all);
    assert_eq!(read(json!({ "classes": "stock" })), all);
}

#[test]
fn the_us_close_is_asked_for_while_its_column_shows_and_an_old_server_says_so() {
    const TOO_OLD: &str = "The server is too old to say what markets are of, so every one is \
                           hidden while any class is.";
    let (mut app, _, network) = start_at(nsh_testing::windowed_root::<Stocks>(), Vec::new());
    // Nothing says what the market is of, nor what it was worth.
    app.wait_for(TOO_OLD).unwrap();
    app.wait_for("No markets of the classes selected in settings.")
        .unwrap();
    app.wait_until("the close", Duration::from_secs(5), |_| {
        closes_asked(&network) == 1
    })
    .unwrap();

    // The column hidden, and then shown, in a screener that never had it.
    let close = json!({
        "closedAt": 1.0, "nextCloseAt": null, "columns": ["marketId", "price"],
        "prices": [["BTC-USDT", 3500.625]],
    });
    let route = StubRoute::Handler(Arc::new(move |_, to| answer(to, 200, &close)));
    let routes = vec![(format!("GET {FERRIS}/v1/us-close*"), route)];
    let (mut app, _, network) = start_at(nsh_testing::windowed_root::<Marks>(), routes);
    app.wait_for("BTC/USDT").unwrap();
    app.run_for(Duration::from_millis(500)).unwrap();
    assert_eq!(closes_asked(&network), 0);
    app.press("Widget settings").unwrap();
    app.press("label:Since US close").unwrap();
    app.wait_until("the move", Duration::from_secs(5), |screen| {
        let texts = screen.texts();
        texts.iter().any(|text| text.starts_with("+100.0"))
    })
    .unwrap();
    assert_eq!(closes_asked(&network), 1);
    // A class turned off hides the market of no known class.
    app.press("label:Show Crypto").unwrap();
    app.wait_for(TOO_OLD).unwrap();
    assert!(!app.shows("BTC/USDT"));
}

#[test]
fn the_recorded_markets_are_asked_for_while_their_column_shows() {
    let recorded = json!({
        "recordedAt": 1.0, "stale": false,
        "columns": ["exchange", "marketId", "oiUsd", "bids1pctUsd", "asks1pctUsd",
                    "depthComplete"],
        "rows": [["bybit", "BTC-USDT", 3.8e9, 1e8, 2e8, true]],
    });
    let route = StubRoute::Handler(Arc::new(move |_, to| answer(to, 200, &recorded)));
    let routes = vec![(format!("GET {FERRIS}/v1/recorder/markets*"), route)];
    let (mut app, _, network) = start_at(nsh_testing::windowed_root::<Marks>(), routes);
    let asked = || times_asked(&network, "/v1/recorder/markets?exchange=bybit");
    app.wait_for("BTC/USDT").unwrap();
    app.run_for(Duration::from_millis(500)).unwrap();
    assert_eq!(asked(), 0);
    app.press("Widget settings").unwrap();
    app.press("label:OI / Depth").unwrap();
    app.wait_for("38×").unwrap();
    assert_eq!(asked(), 1);
    // Hidden again, it is asked for no more.
    app.press("label:OI / Depth").unwrap();
    app.run_for(Duration::from_secs(180)).unwrap();
    assert_eq!(asked(), 1);
}

/// How often the close was asked for.
fn closes_asked(network: &StubNetwork) -> usize {
    times_asked(network, "/v1/us-close?exchange=bybit")
}

/// How often `path` was asked for.
fn times_asked(network: &StubNetwork, path: &str) -> usize {
    let asked = ferris_bench::asked(network);
    asked.iter().filter(|asked| *asked == path).count()
}

/// The titles shown, from left to right.
fn titles(app: &Headless) -> Vec<String> {
    let mut titles: Vec<(f32, String)> =
        ["Exchange", "Symbol", "Mark price", "Funding 8h", "Quote"]
            .into_iter()
            .map(|name| {
                let title = app.screen().layout(&format!("label:Sort by {name}"));
                (
                    title.unwrap().expect(name).bounds.origin.x.0,
                    name.to_owned(),
                )
            })
            .collect();
    titles.sort_by(|a, b| a.0.total_cmp(&b.0));
    titles.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn a_column_moves_by_its_title_and_its_cells_go_with_it() {
    let (mut app, _bybit) = start();
    let start = ["Exchange", "Symbol", "Mark price", "Funding 8h", "Quote"];
    assert_eq!(titles(&app), start);
    // The prices go on coming: the one that shows now.
    let cell = |app: &Headless| {
        let texts = app.screen().texts();
        let price = texts.iter().find(|text| text.starts_with("70")).unwrap();
        let layout = app.screen().layout(price).unwrap();
        layout.unwrap().bounds.origin.x
    };
    let was = cell(&app);
    // Past the last title: it goes after it, and does not sort by it.
    app.drag(
        "label:Sort by Mark price",
        point(px(5000.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.run_for(Duration::from_millis(100)).unwrap();
    let last = ["Exchange", "Symbol", "Funding 8h", "Quote", "Mark price"];
    assert_eq!(titles(&app), last);
    assert!(cell(&app) > was);
    assert!(!app.shows("Mark price ↑"));
    app.press("label:Sort by Mark price").unwrap();
    assert!(app.shows("Mark price ↑"));
}

#[test]
fn saved_columns_open_as_they_were() {
    let saved = json!({
        "columns": ["markPrice", "change24h", "fundingApr"],
        "columnOrder": [
            "symbol", "exchange", "fundingApr", "family", "markPrice", "lastPrice", "indexPrice",
            "change24h", "funding1h", "funding8h", "funding1d", "settled1h", "volumeQuote",
            "volumeUsd", "volumeBase", "oiBase", "oiQuote", "quote",
        ],
        "columnWidths": { "symbol": 180 },
    });
    let settings = ScreenerSettings::from(saved.clone());
    // The columns that came since take their place among those saved.
    let mut kept = serde_json::to_value(&settings).unwrap();
    let order = kept["columnOrder"].as_array_mut().unwrap();
    assert_eq!(order[4], "class");
    order.retain(|id| {
        !["class", "sinceUsClose", "oiDepth"]
            .iter()
            .any(|new| id == new)
    });
    assert_eq!(kept, saved);
    let shown: Vec<&str> = settings.visible().into_iter().map(Choice::id).collect();
    let order = [
        "symbol",
        "exchange",
        "fundingApr",
        "markPrice",
        "change24h",
        "quote",
    ];
    assert_eq!(shown, order);
    // What is the default is not saved, and what is unknown is passed over.
    let default = ScreenerSettings::default();
    assert_eq!(serde_json::to_value(&default).unwrap(), json!({}));
    let odd = json!({ "columns": ["gone"], "columnOrder": "symbol" });
    assert_eq!(ScreenerSettings::from(odd), default);
}
