use std::{sync::Arc, time::Duration};

use nsh_core::platform::{Idiom, Os};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse, StubRoute, WAIT};
use serde_json::json;

use super::*;
use crate::{
    layout,
    shell::{clock::Clock, everything_bar::bar},
    storage::StoredWorkspace,
    theme::ActiveTheme,
    widgets::{
        WidgetKind,
        common::ferris_bench::{FERRIS, asked, services},
        picker::Picker,
    },
};

const FOUND: &str = "id:found-layout";
const MANAGER: &str = "id:layout-manager";
const EMPTY: &str = "Pages 1 widgets 0";
/// Long enough for what must not come to have come.
const SETTLE: Duration = Duration::from_millis(100);

/// The bar over an empty page, with a line reporting the workspace.
#[component]
fn Harness() -> impl IntoElement {
    services();
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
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
                "Pages {} widgets {}",
                state.pages.len(),
                layout::widget_ids(&state).len()
            )
        }))
}

/// A layout of one order book called `name`, as Ferris answers it.
fn layout_named(name: &str) -> String {
    let kind = WidgetKind::OrderBook.id();
    let panes = json!([{
        "id": 1, "rect": { "x": 0, "y": 0, "w": 8, "h": 30 }, "active_tab": 1,
        "tabs": [{ "id": 1, "title": "", "kind": kind }],
    }]);
    json!({
        "code": "K7QX2M", "slug": "a-desk", "name": name, "author": null,
        "description": null, "public": false, "createdAt": 0, "uses": 0, "pages": 1,
        "widgets": [kind], "widgetCount": 1,
        "preview": { "columns": 48, "rows": 30, "panes": [
            { "x": 0, "y": 0, "w": 48, "h": 30, "kind": kind },
        ] },
        "layout": { "version": 1, "active_page_id": 1, "next_page_id": 2, "pages": [{
            "id": 1,
            "grid": { "layouts": [panes, panes, panes, panes, panes],
                      "next_id": 1, "next_tab_id": 1 },
        }] },
    })
    .to_string()
}

/// The bar on `os`, claiming Lattice's scheme as `nsh.json` does, over a Ferris
/// that has two layouts.
fn app_on(os: Os) -> (EngineConfig, Arc<StubNetwork>) {
    let route = |id: &str, name: &str| {
        let path = format!("GET {FERRIS}/v1/layouts/{id}");
        let mut answer = StubResponse::default();
        answer.status = 200;
        answer.body = layout_named(name).into_bytes();
        (path, StubRoute::from(answer))
    };
    let network = Arc::new(StubNetwork::new([
        route("K7QX2M", "Scalping Desk"),
        route("night-desk", "Night Desk"),
    ]));
    let root = nsh_testing::windowed_root::<Harness>().url_schemes(["lattice"]);
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = os;
    config.environment.idiom = Idiom::Desktop;
    (config, network)
}

/// The app on the web, as the page at `address`.
fn page(address: &str) -> (Headless, Arc<StubNetwork>) {
    let (config, network) = app_on(Os::Web);
    let mut app = Headless::start_at_page(config, address).unwrap();
    app.wait_for(EMPTY).unwrap();
    (app, network)
}

fn address(app: &mut Headless) -> String {
    app.browser().url().unwrap().to_owned()
}

/// Asserts that nothing was asked of Ferris and no panel is open.
fn assert_nothing_happened(app: &mut Headless, network: &StubNetwork) {
    app.wait(SETTLE).unwrap();
    assert!(!app.screen().matches(FOUND).unwrap() && !app.screen().matches(MANAGER).unwrap());
    assert!(app.shows(EMPTY));
    let layouts = |path: &String| path.starts_with("/v1/layouts");
    assert!(!asked(network).iter().any(layouts));
}

#[test]
fn the_link_the_app_is_launched_with_shows_the_layout_and_opens_nothing() {
    let (config, _network) = app_on(Os::Linux);
    let mut app = Headless::start_with_link(config, "lattice://layout/k7qx2m").unwrap();
    app.wait_for("Scalping Desk").unwrap();
    app.wait(SETTLE).unwrap();
    assert!(app.shows(EMPTY));
    app.press("Open layout").unwrap();
    app.wait_for("Pages 1 widgets 1").unwrap();
    app.wait_for_gone(FOUND, WAIT).unwrap();
}

#[test]
fn of_links_that_come_while_it_runs_the_last_shows() {
    let (config, _network) = app_on(Os::Linux);
    let mut app = Headless::start(config).unwrap();
    app.wait_for(EMPTY).unwrap();
    app.press("Layout manager").unwrap();
    app.wait_for(MANAGER).unwrap();
    app.send_url_scheme("lattice://layout/K7QX2M");
    app.send_url_scheme("lattice://layout/night-desk");
    // Leads to nothing, and takes nothing away.
    app.send_url_scheme("lattice://settings/night-desk");
    app.wait_for("Night Desk").unwrap();
    app.wait(SETTLE).unwrap();
    assert!(app.shows("Night Desk") && !app.shows("Scalping Desk"));
    assert!(app.shows(EMPTY));

    // And one more, after the panel was left.
    app.press("Close Shared Layout").unwrap();
    app.wait_for_gone(FOUND, WAIT).unwrap();
    app.open_with_url("lattice://layout/K7QX2M").unwrap();
    app.wait_for("Scalping Desk").unwrap();
}

#[test]
fn a_link_to_anything_but_a_shared_layout_does_nothing() {
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::Chart);
    let backup = layout::export_code(&saved).unwrap();

    let (config, network) = app_on(Os::Linux);
    let mut app = Headless::start(config).unwrap();
    app.wait_for(EMPTY).unwrap();
    for link in [
        format!("lattice://layout/{backup}"),
        format!("lattice:{backup}"),
        format!("lattice://layout?layout={backup}"),
        "lattice://layout/K7QX2M/open".to_owned(),
        "lattice://layout/".to_owned(),
    ] {
        app.open_with_url(&link).unwrap();
    }
    assert_nothing_happened(&mut app, &network);

    let address = format!("https://www.latticeterminal.com/?layout={backup}");
    let (mut app, network) = page(&address);
    assert_nothing_happened(&mut app, &network);
}

#[test]
fn the_page_a_link_leads_to_asks_once_and_keeps_the_rest_of_its_address() {
    // Wherever it is served.
    let (mut app, _network) = page("http://127.0.0.1:8080/?theme=a%20b&layout=k7qx2m&x#top");
    app.wait_for("Scalping Desk").unwrap();
    // A reload before the answer asks again.
    assert!(address(&mut app).contains("layout=k7qx2m"));
    app.press("Open layout").unwrap();
    app.wait_for("Pages 1 widgets 1").unwrap();
    assert_eq!(
        address(&mut app),
        "http://127.0.0.1:8080/?theme=a%20b&x#top"
    );
}

#[test]
fn leaving_the_panel_clears_the_address_too() {
    for (leave, then) in [
        ("Close Shared Layout", None),
        ("Back to Layout Manager", Some(MANAGER)),
    ] {
        let (mut app, _network) = page("https://www.latticeterminal.com/?layout=night-desk");
        app.wait_for("Night Desk").unwrap();
        app.press(leave).unwrap();
        app.wait_for_gone(FOUND, WAIT).unwrap();
        if let Some(then) = then {
            app.wait_for(then).unwrap();
        }
        assert_eq!(address(&mut app), "https://www.latticeterminal.com/");
        assert!(app.shows(EMPTY));
    }
}

#[test]
fn an_address_without_a_layout_stays_as_it_is() {
    let at = "https://www.latticeterminal.com/?theme=dark#a";
    let (mut app, network) = page(at);
    assert_nothing_happened(&mut app, &network);
    app.press("Layout manager").unwrap();
    app.wait_for(MANAGER).unwrap();
    app.press("Close Layout Manager").unwrap();
    app.wait_for_gone(MANAGER, WAIT).unwrap();
    assert_eq!(address(&mut app), at);
}

#[test]
fn going_back_to_an_address_with_a_layout_shows_it_again() {
    let (mut app, _network) = page("https://www.latticeterminal.com/?layout=night-desk");
    app.wait_for("Night Desk").unwrap();
    app.browser().type_address("#later").unwrap();
    app.press("Close Shared Layout").unwrap();
    app.wait_for_gone(FOUND, WAIT).unwrap();
    assert_eq!(address(&mut app), "https://www.latticeterminal.com/#later");
    app.browser().back().unwrap();
    app.wait_for("Night Desk").unwrap();
}
