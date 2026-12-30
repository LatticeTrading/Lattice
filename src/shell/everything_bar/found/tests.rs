use std::sync::{
    Arc,
    atomic::{AtomicU16, Ordering},
};

use nsh_engine::HttpRequest;
use nsh_testing::{Headless, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::*;
use crate::{
    layout,
    shell::{clock::Clock, everything_bar::bar},
    theme::ActiveTheme,
    widgets::{
        WidgetKind,
        common::ferris_bench::{
            FERRIS, Routes, answer, asked, asked_times, reads, services, start,
        },
        picker::Picker,
    },
};

const FIELD: &str = "id:layout-code";
const FOUND: &str = "id:found-layout";
const LOOKED: &str = "/v1/layouts/K7QX2M";

/// The bar over a page with a chart, with a line reporting the workspace.
#[component]
fn Harness() -> impl IntoElement {
    services();
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::Chart);
    let workspace = signal(saved);
    view()
        .size_full()
        .flex_col()
        .child(bar(
            workspace,
            ActiveTheme::restore(),
            Clock::restore(),
            Picker::new(),
        ))
        .child(text(move || {
            let state = workspace.get();
            format!(
                "Pages {} active {} widgets {}",
                state.pages.len(),
                state.active_page_id,
                layout::widget_ids(&state).len()
            )
        }))
}

const BEFORE: &str = "Pages 1 active 1 widgets 1";

/// A layout of an order book and a widget of a newer Lattice, called `name`.
fn layout_named(name: &str) -> Value {
    let pane = |id: usize, x: u32, kind: &str| {
        json!({ "id": id, "rect": { "x": x, "y": 0, "w": 4, "h": 30 }, "active_tab": id,
                "tabs": [{ "id": id, "title": "", "kind": kind }] })
    };
    let panes = json!([
        pane(1, 0, WidgetKind::OrderBook.id()),
        pane(2, 4, "moon-phase")
    ]);
    json!({
        "code": "K7QX2M", "slug": "scalping-desk", "name": name, "signedBy": "0x52908400098527886E0F7030069857D2E4169EE7",
        "description": "For the open.", "public": false, "createdAt": 0, "uses": 12, "pages": 1,
        "widgets": [WidgetKind::OrderBook.id(), "moon-phase"], "widgetCount": 2,
        "preview": { "columns": 48, "rows": 30, "panes": [
            { "x": 0, "y": 0, "w": 24, "h": 30, "kind": WidgetKind::OrderBook.id() },
            { "x": 24, "y": 0, "w": 24, "h": 30, "kind": "moon-phase" },
        ] },
        "layout": { "version": 1, "active_page_id": 1, "next_page_id": 2, "pages": [{
            "id": 1,
            "grid": { "layouts": [panes, panes, panes, panes, panes],
                      "next_id": 2, "next_tab_id": 2 },
        }] },
    })
}

fn handler(
    route: &str,
    handle: impl Fn(HttpRequest, StubReply) + Send + Sync + 'static,
) -> (String, StubRoute) {
    let (method, path) = route.split_once(' ').unwrap();
    (
        format!("{method} {FERRIS}{path}"),
        StubRoute::Handler(Arc::new(handle)),
    )
}

/// Ferris answering `path` with `status` and `body`.
fn stub(path: &str, status: u16, body: Value) -> (String, StubRoute) {
    handler(path, move |_, reply| answer(reply, status, &body))
}

fn missing(path: &str) -> (String, StubRoute) {
    let body = json!({ "code": "LAYOUT_NOT_FOUND", "message": "No layout has this code." });
    stub(path, 404, body)
}

fn found() -> (String, StubRoute) {
    stub("GET /v1/layouts/K7QX2M", 200, layout_named("Scalping Desk"))
}

/// What was asked of Ferris about layouts, in order.
fn looked_up(network: &StubNetwork) -> Vec<String> {
    let mut asked = asked(network);
    asked.retain(|path| path.starts_with("/v1/layouts"));
    asked
}

fn launch(routes: Routes) -> (Headless, Arc<StubNetwork>) {
    let (mut app, network) = start(nsh_testing::windowed_root::<Harness>(), routes);
    app.wait_for(BEFORE).unwrap();
    (app, network)
}

/// Pastes `text` in the manager's field and imports it.
fn paste(app: &mut Headless, text: &str) {
    app.press("Layout manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, text).unwrap();
    app.press("Import layout").unwrap();
}

#[test]
fn a_link_shows_the_layout_and_only_a_press_opens_it() {
    // Being counted fails, which nobody is told.
    let (mut app, network) = launch(vec![
        found(),
        stub("POST /v1/layouts/K7QX2M/use", 500, json!({})),
    ]);
    paste(&mut app, "https://www.latticeterminal.com/l/K7QX2M");
    app.wait_for("Scalping Desk").unwrap();
    for said in ["0x5290…9ee7", "1 page, 2 widgets", "For the open."] {
        assert!(app.shows(said), "{said}");
    }
    assert!(app.shows("1 widget needs a newer Lattice, and will say so in place."));
    // One page is not picked from.
    assert!(!app.screen().matches("label:Page to preview").unwrap());
    // The preview calls each widget by its name, and one it has none for by a
    // dash.
    for label in ["Order Book", "–"] {
        assert!(reads(&app, "found-layout-preview", label), "{label}");
    }
    assert!(app.shows(BEFORE));
    let uses = "/v1/layouts/K7QX2M/use";
    assert_eq!(asked_times(&network, uses), 0);

    app.press("Add Layout").unwrap();
    app.wait_for("Pages 2 active 2 widgets 3").unwrap();
    app.wait_for_gone(FOUND, WAIT).unwrap();
    app.wait_until("the use is told", WAIT, |_| {
        asked_times(&network, uses) == 1
    })
    .unwrap();
    assert_eq!(asked_times(&network, LOOKED), 1);
    // The next opening is the manager's.
    app.press("Layout manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    assert!(!app.screen().matches(FOUND).unwrap());
}

#[test]
fn a_layout_nobody_shared_says_so_and_leads_back() {
    let (mut app, network) = launch(vec![missing("GET /v1/layouts/*")]);
    paste(&mut app, "k7qx2m");
    app.wait_for("There is no layout K7QX2M. It may have been removed, or the code mistyped.")
        .unwrap();
    assert!(!app.screen().matches("label:Add Layout").unwrap());
    app.press("Back to Layout Manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    assert_eq!(looked_up(&network), [LOOKED]);
}

#[test]
fn a_code_written_with_a_hyphen_is_found_after_no_name_is() {
    let (mut app, network) = launch(vec![found(), missing("GET /v1/layouts/k7q-x2m")]);
    paste(&mut app, "K7Q-X2M");
    app.wait_for("Scalping Desk").unwrap();
    assert_eq!(looked_up(&network), ["/v1/layouts/k7q-x2m", LOOKED]);
}

#[test]
fn an_older_server_is_not_a_missing_layout() {
    // Without the route the server answers a bare 404.
    let bare = handler("GET /v1/layouts/*", |_, reply| {
        let mut response = StubResponse::default();
        response.status = 404;
        reply.send(response);
    });
    let (mut app, _network) = launch(vec![bare]);
    paste(&mut app, "K7QX2M");
    app.wait_for("Shared layouts are not available yet.")
        .unwrap();
}

#[test]
fn without_a_connection_it_can_be_tried_again() {
    let status = Arc::new(AtomicU16::new(503));
    let route = {
        let status = status.clone();
        handler("GET /v1/layouts/K7QX2M", move |_, reply| {
            let status = status.load(Ordering::SeqCst);
            // The gateway answers with a page, which says nothing.
            let body = match status {
                200 => layout_named("Scalping Desk"),
                _ => Value::Null,
            };
            answer(reply, status, &body);
        })
    };
    let (mut app, _network) = launch(vec![route]);
    paste(&mut app, "K7QX2M");
    app.wait_for("No connection to Lattice's server.").unwrap();
    status.store(200, Ordering::SeqCst);
    app.press("Look for the layout again").unwrap();
    app.wait_for("Scalping Desk").unwrap();
    assert!(!app.shows("No connection to Lattice's server."));
}

#[test]
fn a_damaged_layout_is_refused_as_it_is_found() {
    let mut damaged = layout_named("Scalping Desk");
    damaged["layout"]["pages"] = json!("none");
    let (mut app, network) = launch(vec![stub("GET /v1/layouts/K7QX2M", 200, damaged)]);
    paste(&mut app, "K7QX2M");
    app.wait_for("This layout is damaged and cannot be opened.")
        .unwrap();
    assert!(!app.screen().matches("label:Add Layout").unwrap());
    assert!(app.shows(BEFORE) && app.screen().matches(FOUND).unwrap());
    assert_eq!(looked_up(&network), [LOOKED]);
}

#[test]
fn an_answer_that_is_wanted_no_more_does_not_show() {
    let held = Arc::new(std::sync::Mutex::new(Vec::new()));
    let slow = {
        let held = held.clone();
        handler("GET /v1/layouts/slow-one", move |_, reply| {
            held.lock().unwrap().push(reply);
        })
    };
    let answer_late = || {
        for reply in held.lock().unwrap().drain(..) {
            answer(reply, 200, &layout_named("The slow one"));
        }
    };
    let (mut app, _network) = launch(vec![found(), slow]);
    let settle = std::time::Duration::from_millis(100);

    // Another was asked for since.
    paste(&mut app, "slow-one");
    app.wait_for("Looking for slow-one…").unwrap();
    app.press("Back to Layout Manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, "K7QX2M\n").unwrap();
    app.wait_for("Scalping Desk").unwrap();
    answer_late();
    app.wait(settle).unwrap();
    assert!(app.shows("Scalping Desk") && !app.shows("The slow one"));

    // The panel was closed since: it stays closed.
    app.press("Close Shared Layout").unwrap();
    app.wait_for_gone(FOUND, WAIT).unwrap();
    paste(&mut app, "slow-one");
    app.wait_for("Looking for slow-one…").unwrap();
    app.press("Close Shared Layout").unwrap();
    app.wait_for_gone(FOUND, WAIT).unwrap();
    answer_late();
    app.wait(settle).unwrap();
    assert!(!app.screen().matches(FOUND).unwrap() && !app.shows("The slow one"));
}

/// Where layout put the view whose test id is `id`.
fn placed(app: &Headless, id: &str) -> Bounds<Points> {
    let mut nodes = app.screen().layout_nodes().into_iter();
    nodes
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no view with test id {id}"))
        .bounds
}

/// The window [`it_is_in_the_middle_with_the_layout_in_it_unless_it_was_dragged`]
/// has.
const WINDOW: (f32, f32) = (1000.0, 700.0);

/// How far the middle of the panel is from the window's, across and down.
fn off_middle(app: &Headless) -> (f32, f32) {
    let body = placed(app, "found-layout");
    // The body is under the title bar, inside the panel's border.
    let top = body.origin.y.0 - 40.0;
    (
        (body.origin.x.0 + body.size.width.0 / 2.0 - WINDOW.0 / 2.0).abs(),
        ((top + body.origin.y.0 + body.size.height.0) / 2.0 - WINDOW.1 / 2.0).abs(),
    )
}

/// The layout of [`layout_named`] with an empty page after its first, and
/// after that one with a chart, a trade panel and an order book.
fn with_an_empty_page() -> Value {
    let mut layout = layout_named("Three rooms");
    let empty = json!({ "id": 2, "grid": { "layouts": [[], [], [], [], []],
                        "next_id": 1, "next_tab_id": 1 } });
    let panes: Vec<_> = [
        WidgetKind::Chart,
        WidgetKind::TradePanel,
        WidgetKind::OrderBook,
    ]
    .into_iter()
    .enumerate()
    .map(|(at, kind)| {
        json!({ "id": at + 1, "rect": { "x": 0, "y": at * 20, "w": 4, "h": 20 },
                    "active_tab": at + 1,
                    "tabs": [{ "id": at + 1, "title": "", "kind": kind.id() }] })
    })
    .collect();
    let third = json!({ "id": 3, "grid": { "layouts": [panes, panes, panes, panes, panes],
                        "next_id": 4, "next_tab_id": 4 } });
    let pages = layout["layout"]["pages"].as_array_mut().unwrap();
    pages.extend([empty, third]);
    layout["layout"]["next_page_id"] = json!(4);
    // Ferris counts the empty one.
    layout["pages"] = json!(3);
    layout
}

#[test]
fn the_page_picked_is_drawn_and_it_is_the_page_that_is_added() {
    let (mut app, _network) = launch(vec![stub(
        "GET /v1/layouts/K7QX2M",
        200,
        with_an_empty_page(),
    )]);
    paste(&mut app, "K7QX2M");
    app.wait_for("Three rooms").unwrap();
    assert!(app.shows("2 pages, 5 widgets"));
    assert!(!app.screen().matches("label:Preview page 3").unwrap());
    let is_on = |screen: &nsh_testing::Screen, page: usize| {
        let cell = format!("label:Preview page {page}");
        screen.accessibility_state(&cell).unwrap().checked == Some(Checked::True)
    };
    let on = |app: &Headless| [1, 2].map(|page| is_on(app.screen(), page));
    assert_eq!(on(&app), [true, false]);
    assert!(reads(&app, "found-layout-preview", "–"));
    assert!(!reads(&app, "found-layout-preview", "Chart"));

    let before = placed(&app, "found-layout");
    app.press("Preview page 2").unwrap();
    app.wait_until("the second page is drawn", WAIT, |screen| is_on(screen, 2))
        .unwrap();
    assert_eq!(on(&app), [false, true]);
    assert!(reads(&app, "found-layout-preview", "Chart"));
    assert!(!reads(&app, "found-layout-preview", "–"));
    // Pressed again it stays on, and nothing moved.
    app.press("Preview page 2").unwrap();
    assert_eq!(on(&app), [false, true]);
    assert_eq!(placed(&app, "found-layout"), before);

    app.press("Add Layout").unwrap();
    app.wait_for("Pages 3 active 2 widgets 6").unwrap();
}

#[test]
fn it_is_in_the_middle_with_the_layout_in_it_unless_it_was_dragged() {
    let held = Arc::new(std::sync::Mutex::new(Vec::new()));
    let route = {
        let held = held.clone();
        handler("GET /v1/layouts/K7QX2M", move |_, reply| {
            held.lock().unwrap().push(reply);
        })
    };
    let answer_now = || {
        for reply in held.lock().unwrap().drain(..) {
            answer(reply, 200, &layout_named("Scalping Desk"));
        }
    };
    let settle = std::time::Duration::from_millis(100);
    let (mut app, _network) = launch(vec![route]);
    app.set_viewport(Size::new(px(WINDOW.0), px(WINDOW.1)))
        .unwrap();
    let middle = |app: &mut Headless| {
        app.wait(settle).unwrap();
        off_middle(app)
    };
    paste(&mut app, "K7QX2M");
    app.wait_for("Looking for K7QX2M…").unwrap();
    let (across, down) = middle(&mut app);
    assert!(across <= 1.5 && down <= 1.5, "{across} {down}");
    let small = placed(&app, "found-layout").size.height;
    answer_now();
    app.wait_for("Scalping Desk").unwrap();
    let (across, down) = middle(&mut app);
    assert!(across <= 1.5 && down <= 1.5, "{across} {down}");
    assert!(placed(&app, "found-layout").size.height > small);

    // Dragged while it is looked for, it stays where it was put.
    app.press("Back to Layout Manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    app.clear(FIELD).unwrap();
    app.type_text(FIELD, "K7QX2M\n").unwrap();
    app.wait_for("Looking for K7QX2M…").unwrap();
    app.wait(settle).unwrap();
    let body = placed(&app, "found-layout").origin;
    let to = Point::new(px(400.0), px(150.0));
    app.drag(
        "Move Shared Layout",
        to,
        nsh_testing::DragOptions::default(),
    )
    .unwrap();
    app.wait(settle).unwrap();
    let dragged = placed(&app, "found-layout").origin;
    assert_ne!(dragged, body);
    answer_now();
    app.wait_for("Scalping Desk").unwrap();
    app.wait(settle).unwrap();
    assert_eq!(placed(&app, "found-layout").origin, dragged);
}

#[test]
fn the_row_that_adds_it_is_in_a_low_and_narrow_window_too() {
    let mut long = with_an_empty_page();
    long["description"] = json!("long ".repeat(56));
    let (mut app, _network) = launch(vec![stub("GET /v1/layouts/K7QX2M", 200, long)]);
    app.set_viewport(Size::new(px(360.0), px(480.0))).unwrap();
    paste(&mut app, "K7QX2M");
    app.wait_for("Add Layout").unwrap();
    app.wait(std::time::Duration::from_millis(100)).unwrap();
    let body = placed(&app, "found-layout");
    assert_eq!(body.origin.x.0, 17.0);
    assert_eq!(body.right().0, 343.0);
    assert!(body.bottom().0 <= 464.0, "{body:?}");
    app.press("Add Layout").unwrap();
    app.wait_for("Pages 3 active 2 widgets 6").unwrap();
}
