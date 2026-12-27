//! What the tests of the widgets that show an outside source's data
//! through Ferris share: a Ferris no test reaches ([`FERRIS`]), whose HTTP
//! is the test's stub network answering the routes of the source a test
//! names (each source's bench gives its own: [`super::defillama`],
//! [`super::ethos_bench`], [`super::bitcoin::testing`]), a workspace over
//! it, the app started over it, and what was asked of it.

use std::{sync::Arc, time::SystemTime};

use nsh_core::{
    element::Root,
    platform::{Idiom, Os},
    prelude::*,
    time::Clock,
};
use nsh_engine::{EngineConfig, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::Value;

use crate::{
    data::{DataConfig, DataServices, ferris::FerrisConfig, hyperliquid::HyperliquidConfig},
    layout,
    shell::clock::Clock as BarClock,
    storage::StoredWorkspace,
    widgets::{
        WidgetKind, WidgetSettings,
        common::accounts::{AddressGroups, WalletCard, WalletNames},
        picker::Picker,
    },
};

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
pub(crate) const FERRIS: &str = "https://ferris.test";

/// What the stubbed Ferris answers: each `GET` glob under [`FERRIS`] and
/// how, the first that matches a request answering it.
pub(crate) type Routes = Vec<(String, StubRoute)>;

/// The path of `request` and its query's members.
pub(crate) fn route_of(request: &HttpRequest) -> (String, Vec<(String, String)>) {
    url::Url::parse(&request.url).map_or_else(
        |_| (String::new(), Vec::new()),
        |url| {
            (
                url.path().to_owned(),
                url.query_pairs().into_owned().collect(),
            )
        },
    )
}

/// The member `name` of `query`.
pub(crate) fn member<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
    query
        .iter()
        .find(|(member, _)| member == name)
        .map(|(_, value)| value.as_str())
}

/// Answers with `status` and `body`.
pub(crate) fn answer(reply: StubReply, status: u16, body: &Value) {
    let mut response = StubResponse::default();
    response.status = status;
    response.body = serde_json::to_vec(body).expect("the answer is JSON");
    reply.send(response);
}

/// The data services as the shell provides them, over the stubbed Ferris.
pub(crate) fn services() -> DataServices {
    DataServices::provide_with(DataConfig {
        ferris: FerrisConfig {
            http_base: FERRIS.to_owned(),
            ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
            ..FerrisConfig::production()
        },
        // Nor does a test hear Hyperliquid's own prices; what it asks there,
        // the stub network answers.
        hyperliquid: HyperliquidConfig {
            ws_url: Some("ws://127.0.0.1:9/ws".to_owned()),
            ..HyperliquidConfig::production()
        },
        ..DataConfig::default()
    })
}

/// The workspace `arrange` lays out from an empty one, over the
/// [`services`]. What a test's root component returns.
pub(crate) fn workspace(arrange: impl FnOnce(&mut StoredWorkspace)) -> impl IntoElement {
    let services = services();
    provide_context(BarClock::restore());
    AddressGroups::provide();
    WalletNames::provide();
    let card = WalletCard::provide();
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    arrange(&mut workspace);
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    view()
        .size_full()
        .flex_col()
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
        .child(card.view(workspace, services.portfolio.clone()))
}

/// A [`workspace`] of one `kind` widget with `saved` as its settings
/// (none: its defaults).
pub(crate) fn workspace_of(kind: WidgetKind, saved: Option<Value>) -> impl IntoElement {
    workspace(move |workspace| {
        layout::spawn(workspace, kind);
        if let Some(saved) = saved {
            let widget = layout::widget_ids(workspace)
                .into_iter()
                .next()
                .expect("the widget just added");
            let settings = WidgetSettings::read(kind, saved);
            assert!(layout::set_tab_settings(workspace, widget, &settings));
        }
    })
}

/// A [`workspace`] of one pane with two tabs, a `behind` widget and a
/// `shown` one, each with its default settings: the second is the active
/// tab, so the first is hidden until its tab (`pane-tab-1-1`) is pressed.
pub(crate) fn tabbed(behind: WidgetKind, shown: WidgetKind) -> impl IntoElement {
    workspace(move |workspace| {
        layout::spawn(workspace, behind);
        layout::add_tab(workspace, 1, shown);
        assert_eq!(layout::widget_ids(workspace).len(), 2);
    })
}

/// The app rooted at `root` over the stubbed Ferris answering `routes`,
/// and the stub network, which keeps the requests made.
pub(crate) fn start(root: Root, routes: Routes) -> (Headless, Arc<StubNetwork>) {
    start_on(root, routes, Clock::system())
}

/// [`start`] on a clock that moves only when the test moves it
/// (`Headless::run_for`), for what happens over minutes.
pub(crate) fn start_manual(root: Root, routes: Routes) -> (Headless, Arc<StubNetwork>) {
    start_manual_at(root, routes, SystemTime::now())
}

/// [`start_manual`] at `time`, for what goes by the time of day: steps that
/// a test counts must not depend on when it runs.
pub(crate) fn start_manual_at(
    root: Root,
    routes: Routes,
    time: SystemTime,
) -> (Headless, Arc<StubNetwork>) {
    start_on(root, routes, Clock::manual(time))
}

fn start_on(root: Root, routes: Routes, clock: Clock) -> (Headless, Arc<StubNetwork>) {
    let network = Arc::new(StubNetwork::new(routes).with_clock(clock.clone()));
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.clock = clock;
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let app = Headless::start(config).expect("the app starts");
    (app, network)
}

/// What was asked of the stubbed Ferris so far: each request's path and
/// query, in order.
pub(crate) fn asked(network: &StubNetwork) -> Vec<String> {
    network
        .requests()
        .into_iter()
        .filter_map(|request| request.url.strip_prefix(FERRIS).map(str::to_owned))
        .collect()
}

/// How many times `route` (a path and query) was asked so far.
pub(crate) fn asked_times(network: &StubNetwork, route: &str) -> usize {
    asked(network)
        .iter()
        .filter(|asked| asked.as_str() == route)
        .count()
}

/// Whether the view with the test id `id` reads `read`.
pub(crate) fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:{id} >> text:{read}"))
        .unwrap()
}

/// Where the view with the test id `id` is laid out: its left edge and its
/// width.
pub(crate) fn span(app: &Headless, id: &str) -> (f32, f32) {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no view `{id}`"));
    (node.bounds.origin.x.0, node.bounds.size.width.0)
}
