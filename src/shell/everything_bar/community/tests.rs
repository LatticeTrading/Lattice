use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};

use nsh_testing::{Headless, StubNetwork, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::*;
use crate::{
    layout,
    shell::{clock::Clock, everything_bar::bar},
    storage::StoredWorkspace,
    theme::ActiveTheme,
    widgets::{
        common::ferris_bench::{
            FERRIS, answer, asked, member, reads, route_of, services, start, start_manual,
        },
        picker::Picker,
    },
};

const CARDS: &str = "id:community-layouts";
const FIELD: &str = "id:community-search";
/// Longer than a search waits for the next key.
const SETTLE: Duration = Duration::from_millis(400);

/// The bar over an empty workspace.
#[component]
fn Harness() -> impl IntoElement {
    services();
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    view().size_full().flex_col().child(bar(
        signal(saved),
        ActiveTheme::restore(),
        Clock::restore(),
        Picker::new(),
    ))
}

/// A Ferris with `layouts`, which the test may put in another order or take
/// away from while the app runs, and `status`, with which it answers.
#[derive(Clone)]
struct Server {
    layouts: Arc<Mutex<Vec<Value>>>,
    status: Arc<AtomicU16>,
}

fn shared(at: usize) -> Value {
    json!({
        "code": code(at), "slug": code(at).to_lowercase(), "name": format!("Desk {at}"),
        "signedBy": "0x52908400098527886E0F7030069857D2E4169EE7", "description": "For the open.", "public": true,
        "createdAt": unix_ms() - 2.5 * 86_400_000.0,
        "uses": 1000 - at, "usesInPeriod": 100_usize.saturating_sub(at), "pages": 1,
        "widgets": ["chart"], "widgetCount": 1,
        "preview": { "columns": 48, "rows": 30, "panes": [
            { "x": 0, "y": 0, "w": 48, "h": 30, "kind": "chart" },
        ] },
    })
}

fn code(at: usize) -> String {
    format!("AAA{at:03}")
}

fn card_of(at: usize) -> String {
    format!("id:community-{}", code(at))
}

impl Server {
    fn with(layouts: Vec<Value>) -> Self {
        Self {
            layouts: Arc::new(Mutex::new(layouts)),
            status: Arc::new(AtomicU16::new(200)),
        }
    }

    fn of(count: usize) -> Self {
        Self::with((0..count).map(shared).collect())
    }

    fn answers(&self, status: u16) {
        self.status.store(status, Ordering::SeqCst);
    }

    /// Lists, and the layouts one by one.
    fn routes(&self) -> Vec<(String, StubRoute)> {
        let list = self.clone();
        let one = self.clone();
        vec![
            (
                format!("GET {FERRIS}/v1/layouts/*"),
                StubRoute::Handler(Arc::new(move |request, reply| {
                    let (path, _) = route_of(&request);
                    let layouts = one.layouts.lock().unwrap();
                    let found = layouts
                        .iter()
                        .find(|layout| path.ends_with(layout["code"].as_str().unwrap()));
                    let Some(mut found) = found.cloned() else {
                        let missing = json!({ "code": "LAYOUT_NOT_FOUND", "message": "" });
                        return answer(reply, 404, &missing);
                    };
                    let pane = json!([{ "id": 1, "rect": { "x": 0, "y": 0, "w": 4, "h": 9 },
                        "active_tab": 1, "tabs": [{ "id": 1, "title": "", "kind": "chart" }] }]);
                    found["layout"] = json!({ "version": 1, "active_page_id": 1,
                        "next_page_id": 2, "pages": [{ "id": 1, "grid": {
                            "layouts": [pane, pane, pane, pane, pane],
                            "next_id": 2, "next_tab_id": 2 } }] });
                    answer(reply, 200, &found);
                })),
            ),
            (
                format!("GET {FERRIS}/v1/layouts?*"),
                StubRoute::Handler(Arc::new(move |request, reply| {
                    let status = list.status.load(Ordering::SeqCst);
                    if status != 200 {
                        // As a server without the route answers, or a gateway.
                        let mut response = StubResponse::default();
                        response.status = status;
                        return reply.send(response);
                    }
                    let (_, query) = route_of(&request);
                    let offset: usize = member(&query, "offset").unwrap().parse().unwrap();
                    let sought = member(&query, "q").unwrap_or_default();
                    let layouts = list.layouts.lock().unwrap();
                    let found: Vec<_> = layouts
                        .iter()
                        .filter(|layout| layout["name"].as_str().unwrap().contains(sought))
                        .collect();
                    let page: Vec<_> = found.iter().skip(offset).take(PAGE).collect();
                    answer(
                        reply,
                        200,
                        &json!({ "layouts": page, "total": found.len() }),
                    );
                })),
            ),
        ]
    }
}

/// What lists were asked for, without what every one asks for.
fn lists(network: &StubNetwork) -> Vec<String> {
    asked(network)
        .iter()
        .filter_map(|path| path.strip_prefix("/v1/layouts?"))
        .map(|query| query.replace("&limit=24", ""))
        .collect()
}

fn browse(app: &mut Headless) {
    app.wait_for("id:layout-button").unwrap();
    app.press("Layout manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    app.press("Browse layouts").unwrap();
    app.wait_for("Browse Layouts").unwrap();
}

/// The app at Community's part, with what `server` lists.
fn launch(server: &Server) -> (Headless, Arc<StubNetwork>) {
    let (mut app, network) = start(nsh_testing::windowed_root::<Harness>(), server.routes());
    browse(&mut app);
    app.press("Community").unwrap();
    app.wait_for(CARDS).unwrap();
    (app, network)
}

/// [`launch`] on a clock that moves only when the test moves it.
fn launch_manual(server: &Server) -> (Headless, Arc<StubNetwork>) {
    let (mut app, network) = start_manual(nsh_testing::windowed_root::<Harness>(), server.routes());
    app.run_for(SETTLE).unwrap();
    app.press("Layout manager").unwrap();
    app.press("Browse layouts").unwrap();
    app.press("Community").unwrap();
    app.run_for(SETTLE).unwrap();
    (app, network)
}

/// Scrolls the cards by `points` with the wheel.
fn scroll(app: &mut Headless, points: f32) {
    app.wheel("Community layouts", Point::new(px(0.0), px(points)))
        .unwrap();
}

fn shows(app: &Headless, target: &str) -> bool {
    app.screen().matches(target).unwrap()
}

/// Where the card of the layout `at` is.
fn top_of(app: &Headless, at: usize) -> f32 {
    let id = format!("community-{}", code(at));
    let nodes = app.screen().layout_nodes();
    let node = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id.as_str()));
    node.unwrap_or_else(|| panic!("{id} is not made"))
        .bounds
        .origin
        .y
        .0
}

#[test]
fn an_order_and_a_search_ask_for_what_they_say() {
    let (mut app, network) = launch(&Server::of(30));
    app.wait_for("24 of 30 layouts").unwrap();
    assert!(reads(&app, "community-AAA000", "Opened 100 times today"));
    app.press("This Week").unwrap();
    app.wait_for("Opened 100 times this week").unwrap();
    app.press("All Time").unwrap();
    app.wait_for("Opened 1,000 times").unwrap();
    app.press("New").unwrap();
    app.wait_for("Shared 2 days ago, opened 1,000 times")
        .unwrap();

    // One request, of what was typed when the typing stopped.
    app.type_text(FIELD, "Desk 2 ").unwrap();
    app.wait_for("11 layouts").unwrap();
    assert!(shows(&app, &card_of(20)) && !shows(&app, &card_of(0)));
    assert_eq!(
        lists(&network),
        [
            "sort=popular&period=day&offset=0",
            "sort=popular&period=week&offset=0",
            "sort=popular&period=all&offset=0",
            "sort=new&offset=0",
            "sort=new&q=Desk+2&offset=0",
        ]
    );
}

#[test]
fn a_strip_is_there_only_with_something_to_say_and_over_the_cards() {
    let server = Server::of(3);
    let (mut app, _network) = launch(&server);
    app.wait_for(&card_of(0)).unwrap();
    app.wait(SETTLE).unwrap();
    let bounds = |app: &Headless, id: &str| {
        let mut nodes = app.screen().layout_nodes().into_iter();
        let node = nodes.find(|node| node.test_id.as_deref() == Some(id));
        node.unwrap_or_else(|| panic!("no {id}")).bounds
    };
    // The parts and the orders are over the search, and the cards right under it.
    let field = bounds(&app, "community-search");
    let panel = bounds(&app, "community-layouts");
    assert_eq!(field.origin.y, panel.origin.y + ui::ROW_HEIGHT);
    assert!(!shows(&app, "id:community-said"));
    assert!(top_of(&app, 0) - field.bottom().0 <= INSET + 1.0);

    app.type_text(FIELD, "nothing").unwrap();
    app.wait_for("No layouts match.").unwrap();
    assert_eq!(bounds(&app, "community-said").origin.y, field.bottom());
}

#[test]
fn back_from_a_layout_leads_to_the_place_it_was_pressed_at() {
    let (mut app, network) = launch(&Server::of(60));
    app.press("All Time").unwrap();
    app.type_text(FIELD, "Desk").unwrap();
    app.wait_until("the search is asked", WAIT, |_| {
        lists(&network).iter().any(|list| list.contains("q=Desk"))
    })
    .unwrap();
    app.wait_for("24 of 60 layouts").unwrap();
    // To the end of the first page, which brings the second.
    scroll(&mut app, 10_000.0);
    app.wait_for("48 of 60 layouts").unwrap();
    scroll(&mut app, 300.0);
    app.wait_for(&card_of(26)).unwrap();
    app.wait(SETTLE).unwrap();
    let (before, asked_before) = (top_of(&app, 26), lists(&network).len());

    app.press("Look at Desk 26").unwrap();
    app.wait_for("id:found-layout").unwrap();
    app.wait_for("Desk 26").unwrap();
    app.press("Back to Browse Layouts").unwrap();
    app.wait_for(&card_of(26)).unwrap();
    app.wait(SETTLE).unwrap();
    assert_eq!(top_of(&app, 26), before);
    assert!(shows(&app, "48 of 60 layouts"));
    assert_eq!(
        lists(&network).len(),
        asked_before,
        "nothing is asked twice"
    );

    // The manager is where the browser's own "Back" leads. The next time it
    // opens at the same part and order, from the top, with nothing searched.
    app.press("Back to Layout Manager").unwrap();
    app.wait_for("id:layout-manager").unwrap();
    app.press("Browse layouts").unwrap();
    app.wait_for("Opened 1,000 times").unwrap();
    assert!(shows(&app, "24 of 60 layouts"));
    assert_eq!(
        lists(&network)
            .iter()
            .filter(|list| !list.contains("q="))
            .count(),
        2,
        "today's and those of all time, each once"
    );
    // A layout looked up from the manager leads back to the manager.
    app.press("Back to Layout Manager").unwrap();
    app.type_text("id:layout-code", "AAA222\n").unwrap();
    app.wait_for("Back to Layout Manager").unwrap();
}

#[test]
fn a_layout_shows_once_however_the_order_moves_between_two_pages() {
    let server = Server::of(60);
    let (mut app, network) = launch_manual(&server);
    assert!(shows(&app, "24 of 60 layouts"));
    // The last of the second page is opened a lot: the last of the first one
    // moves to the second.
    server.layouts.lock().unwrap()[..48].rotate_right(1);
    let to_the_end = |app: &mut Headless| {
        scroll(app, 10_000.0);
        app.run_for(SETTLE).unwrap();
    };
    to_the_end(&mut app);
    assert!(shows(&app, "47 of 60 layouts"));
    to_the_end(&mut app);
    assert!(shows(&app, "59 of 60 layouts"));
    // At the end there is nothing more to ask for.
    to_the_end(&mut app);
    assert_eq!(lists(&network).len(), 3);

    // The one that moved over comes as the first page is asked again, and
    // moves nothing of what is looked at.
    let before = top_of(&app, 58);
    app.run_for(Duration::from_secs(61)).unwrap();
    assert!(shows(&app, "60 layouts") && !shows(&app, "59 of 60 layouts"));
    assert_eq!(top_of(&app, 58), before);
}

#[test]
fn only_the_cards_near_the_view_are_made() {
    let (mut app, _network) = launch(&Server::of(200));
    for loaded in (24..200).step_by(PAGE) {
        app.wait_for(&format!("{loaded} of 200 layouts")).unwrap();
        scroll(&mut app, 100_000.0);
    }
    app.wait_for("200 layouts").unwrap();
    app.wait_for(&card_of(191)).unwrap();
    let nodes = app.screen().layout_nodes();
    let made = nodes.iter().filter(|node| {
        let id = node.test_id.as_deref().unwrap_or_default();
        id.starts_with("community-AAA") && !id.ends_with("-preview")
    });
    let made = made.count();
    assert!((4..=40).contains(&made), "{made} cards of 200");
}

fn page(layouts: &[Value], total: usize) -> CommunityLayouts {
    let layouts = layouts.iter().map(|layout| {
        Rc::new(LayoutSummary {
            code: layout["code"].as_str().unwrap().to_owned(),
            slug: String::new(),
            name: String::new(),
            description: None,
            signed_by: None,
            public: true,
            created_ms: None,
            uses: layout["uses"].as_u64().unwrap(),
            uses_in_period: None,
            pages: 1,
            widgets: Vec::new(),
            widget_count: 1,
            preview: Default::default(),
        })
    });
    CommunityLayouts {
        layouts: layouts.collect(),
        total: total as u64,
    }
}

fn codes(layouts: &[Rc<LayoutSummary>]) -> Vec<&str> {
    layouts.iter().map(|layout| layout.code.as_str()).collect()
}

#[test]
fn a_page_asked_again_takes_nothing_from_what_is_looked_at() {
    let made = |ats: &[usize]| page(&ats.iter().copied().map(shared).collect::<Vec<_>>(), 6);
    let (first, second) = (made(&[0, 1]), made(&[2, 3]));
    let before = merged(&[], &[&first, &second], false);
    assert_eq!(codes(&before), ["AAA000", "AAA001", "AAA002", "AAA003"]);

    // 5 came to the first page, and 1 left it for the second, which is older.
    let mut again = shared(0);
    again["uses"] = json!(7);
    let first = page(&[shared(5), again], 6);
    let scrolled = merged(&before, &[&first, &second], true);
    assert_eq!(
        codes(&scrolled),
        ["AAA000", "AAA001", "AAA002", "AAA003", "AAA005"]
    );
    assert_eq!(scrolled[0].uses, 7, "it says what the newer page does");
    // At the top the order is the pages', and 1 is still there.
    let at_top = merged(&before, &[&first, &second], false);
    assert_eq!(
        codes(&at_top),
        ["AAA005", "AAA000", "AAA002", "AAA003", "AAA001"]
    );
    // Once the second page has it, it is where that says.
    let second = made(&[1, 2]);
    assert_eq!(
        codes(&merged(&at_top, &[&first, &second], false)),
        ["AAA005", "AAA000", "AAA001", "AAA002", "AAA003"]
    );
    // With one page the next is still to come, and brings what left.
    assert_eq!(
        codes(&merged(&before, &[&first], false)),
        ["AAA005", "AAA000"]
    );
}

#[test]
fn a_card_says_how_often_it_was_opened_or_when_it_was_shared() {
    const HOUR: f64 = 3_600_000.0;
    let mut layout = (*page(&[shared(0)], 1).layouts[0]).clone();
    let day = LayoutOrder::Popular(Period::Day);
    layout.created_ms = Some(HOUR);
    layout.uses = 12;
    layout.uses_in_period = Some(1);
    let now = 50.0 * HOUR;
    assert_eq!(opened(&layout, day, now), "Opened 1 time today");
    // Not opened today, it stands among the newest.
    layout.uses_in_period = Some(0);
    assert_eq!(opened(&layout, day, now), "Shared 2 days ago");
    assert_eq!(
        opened(&layout, LayoutOrder::New, now),
        "Shared 2 days ago, opened 12 times"
    );
    assert_eq!(
        opened(&layout, LayoutOrder::Popular(Period::All), now),
        "Opened 12 times"
    );
    layout.uses = 0;
    assert_eq!(opened(&layout, LayoutOrder::New, 0.0), "Shared just now");
    layout.created_ms = None;
    assert_eq!(opened(&layout, LayoutOrder::New, now), "Not opened yet");
}

#[test]
fn no_layouts_is_said_for_what_it_is() {
    let (mut app, _network) = launch(&Server::of(0));
    app.wait_for("Nobody has shared a layout here yet.")
        .unwrap();
    drop(app);

    let (mut app, _network) = launch(&Server::of(3));
    app.wait_for("3 layouts").unwrap();
    app.type_text(FIELD, "nothing").unwrap();
    app.wait_for("No layouts match.").unwrap();
    assert!(!shows(&app, &card_of(0)));
    app.clear(FIELD).unwrap();
    app.wait_for("3 layouts").unwrap();
    app.wait_for(&card_of(0)).unwrap();
    drop(app);

    // An older server has no such route; the default layouts are there.
    let server = Server::of(3);
    server.answers(404);
    let (mut app, _network) = launch(&server);
    app.wait_for("Shared layouts are not available yet.")
        .unwrap();
    app.press("Default").unwrap();
    app.wait_for("Trading Desk").unwrap();
}

#[test]
fn without_a_connection_what_was_loaded_stays() {
    let server = Server::of(3);
    let (mut app, _network) = launch_manual(&server);
    assert!(shows(&app, "3 layouts") && shows(&app, &card_of(0)));

    server.answers(502);
    app.run_for(Duration::from_secs(61)).unwrap();
    assert!(shows(&app, "No connection to Lattice's server."));
    assert!(shows(&app, &card_of(0)));
    // Another order has nothing loaded, and shows nothing of the last one.
    app.press("New").unwrap();
    app.run_for(SETTLE).unwrap();
    assert!(shows(&app, "No connection to Lattice's server."));
    assert!(!shows(&app, &card_of(0)));

    // It is asked again by itself.
    server.answers(200);
    app.run_for(Duration::from_secs(61)).unwrap();
    assert!(shows(&app, "3 layouts") && shows(&app, &card_of(0)));
}

#[test]
fn what_a_stranger_wrote_pushes_no_card() {
    let mut long = shared(0);
    long["name"] = json!("W".repeat(48));
    long["description"] = json!("long ".repeat(56));
    long["pages"] = json!(10);
    let mut bare = shared(1);
    bare["signedBy"] = Value::Null;
    bare["description"] = Value::Null;
    let server = Server::with(vec![long, bare, shared(2), shared(3)]);
    for width in [1280.0, 480.0] {
        let (mut app, _network) = launch(&server);
        app.set_viewport(Size::new(px(width), px(1200.0))).unwrap();
        app.wait_for(&card_of(0)).unwrap();
        app.wait(SETTLE).unwrap();
        let columns = if width < 640.0 { 1 } else { 2 };
        for at in 0..4 {
            let row = (at / columns) as f32;
            assert_eq!(
                top_of(&app, at),
                top_of(&app, 0) + row * ROW,
                "{at}, {width}"
            );
        }
        let nodes = app.screen().layout_nodes();
        let at = |id: &str| {
            let node = nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(id));
            node.unwrap_or_else(|| panic!("no {id}")).bounds
        };
        let (panel, first) = (at("community-layouts"), at("community-AAA000"));
        assert!(panel.origin.x.0 >= 0.0 && panel.right().0 <= width);
        assert!(first.right() <= panel.right() && first.size.height.0 <= ROW);
        // The last fact and the description are inside the card too.
        for node in nodes
            .iter()
            .filter(|node| node.bounds.origin.y >= first.origin.y)
        {
            assert!(node.bounds.right().0 <= width, "{node:?}");
        }
    }
}
