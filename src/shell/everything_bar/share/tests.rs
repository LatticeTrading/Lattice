use std::sync::{Arc, Mutex};

use nsh_core::{
    access::Capabilities,
    platform::{Idiom, Os},
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::*;
use crate::{
    layout,
    shell::{clock::Clock, everything_bar::bar},
    theme::ActiveTheme,
    widgets::{
        WidgetKind, WidgetSettings,
        common::ferris_bench::{FERRIS, Routes, answer, asked_times, reads, services},
        picker::Picker,
    },
};

const MANAGER: &str = "id:layout-manager";
const FORM: &str = "id:share-layout";
const LIST: &str = "id:shared-layouts";
const NAME: &str = "id:share-name";
const LINK: &str = "https://www.latticeterminal.com/l/scalping-desk";
const ADDRESS: &str = "0x5D2F4460Ac3514AdA79f5D9838916E508Ab39Bb7";
const SAVED: &str = "lattice.shared-layouts.v1";

/// A page that holds what is its user's own: an account watched, and a chart
/// drawn on, with an alert.
fn personal() -> StoredWorkspace {
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    let mut spawn = |kind, settings| {
        layout::spawn_with(&mut workspace, WidgetSettings::read(kind, settings));
    };
    spawn(
        WidgetKind::Positions,
        json!({ "accounts": [{ "venue": "hyperliquid", "address": ADDRESS }] }),
    );
    spawn(
        WidgetKind::Chart,
        json!({
            "timeframe": "15m",
            "drawings": [{ "type": "hline", "market": "bybit", "points": [[1, 62_000]] }],
        }),
    );
    workspace
}

/// The bar over a page that is the user's own, and beside it an empty one
/// when `pages` is two.
fn harness(pages: usize) -> View {
    services();
    let mut saved = personal();
    if pages == 2 {
        layout::add_page(&mut saved);
    }
    let workspace = signal(saved);
    view().size_full().flex_col().child(bar(
        workspace,
        ActiveTheme::restore(),
        Clock::restore(),
        Picker::new(),
    ))
}

#[component]
fn OnePage() -> impl IntoElement {
    harness(1)
}

#[component]
fn TwoPages() -> impl IntoElement {
    harness(2)
}

struct Bench {
    app: Headless,
    network: Arc<StubNetwork>,
    storage: Arc<MemoryStorage>,
}

fn launch(root: nsh_core::element::Root, saved: Option<Value>, routes: Routes) -> Bench {
    let network = Arc::new(StubNetwork::new(routes));
    let saved = saved.map(|saved| (SAVED.to_owned(), saved.to_string()));
    let storage = MemoryStorage::new(saved);
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(storage.clone());
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("label:Layout manager").unwrap();
    Bench {
        app,
        network,
        storage,
    }
}

impl Bench {
    fn open_manager(&mut self) {
        self.app.press("Layout manager").unwrap();
        self.app.wait_for(MANAGER).unwrap();
    }

    /// From the bar to the form for the first page, called `name`.
    fn fill(&mut self, name: &str) {
        self.open_manager();
        self.app.press("Share layout 1").unwrap();
        self.app.wait_for(FORM).unwrap();
        self.app.type_text(NAME, name).unwrap();
    }

    /// From the bar to the list of what this device shared.
    fn open_list(&mut self) {
        self.open_manager();
        self.app.press("Shared from this device").unwrap();
        self.app.wait_for(LIST).unwrap();
    }

    fn send(&mut self) {
        self.app.press("id:share-send").unwrap();
    }

    /// The bodies of the layouts that were shared.
    fn sent(&self) -> Vec<Value> {
        let requests = self.network.requests().into_iter();
        requests
            .filter(|request| request.method == "POST" && request.url.ends_with("/v1/layouts"))
            .map(|request| match &request.body {
                HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap(),
                _ => Value::Null,
            })
            .collect()
    }

    /// The codes and keys this device has saved.
    fn keys(&self) -> Vec<(String, String)> {
        let entries = self.storage.entries();
        let saved: Vec<StoredShare> = entries
            .get(SAVED)
            .map(|saved| serde_json::from_str(saved).unwrap())
            .unwrap_or_default();
        saved
            .into_iter()
            .map(|share| (share.code, share.key))
            .collect()
    }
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

fn stub(route: &str, status: u16, body: Value) -> (String, StubRoute) {
    handler(route, move |_, reply| answer(reply, status, &body))
}

fn sharing() -> Value {
    json!({
        "code": "K7QX2M", "slug": "scalping-desk", "name": "Scalping Desk", "public": false,
        "createdAt": 1_798_500_000_000_u64, "uses": 0, "pages": 1, "widgetCount": 2, "key": "s3cret",
    })
}

fn kept(code: &str, name: &str, public: bool) -> Value {
    json!({
        "code": code, "slug": "scalping-desk", "name": name, "public": public,
        "created": 1_798_500_000_000.0, "key": format!("key of {code}"),
    })
}

fn secret() -> Vec<(String, String)> {
    vec![("K7QX2M".to_owned(), "s3cret".to_owned())]
}

#[test]
fn a_layout_is_shared_as_the_form_says_with_nothing_of_its_users_own() {
    let mut bench = launch(
        nsh_testing::windowed_root::<TwoPages>(),
        None,
        vec![stub("POST /v1/layouts", 201, sharing())],
    );
    bench.fill("  Scalping   Desk ");
    let app = &mut bench.app;
    assert!(reads(app, "share-layout", "Layout 1"));
    app.type_text("id:share-author", "krishna").unwrap();
    app.type_text("id:share-description", "For the open.")
        .unwrap();
    app.press("List in Community").unwrap();
    bench.send();
    let app = &mut bench.app;
    app.wait_for("“Scalping Desk” is shared, and its link copied.")
        .unwrap();
    assert_eq!(app.screen().clipboard(), Some(LINK));
    assert!(app.screen().matches("text:K7QX2M").unwrap());

    let mut own = personal();
    layout::add_page(&mut own);
    let layout = shared::shareable(&own, Some(1)).unwrap();
    let sent = bench.sent();
    assert_eq!(
        sent,
        [json!({
            "name": "Scalping Desk", "author": "krishna", "description": "For the open.",
            "public": true, "layout": layout,
        })]
    );
    let sent = sent[0].to_string();
    assert!(sent.contains("15m"));
    for own in [ADDRESS, "drawings", "62000"] {
        assert!(!sent.contains(own), "{own}");
    }
    assert_eq!(bench.keys(), secret());

    // The code is copied by itself, by its own press.
    let app = &mut bench.app;
    app.press("Copy the code").unwrap();
    app.wait_for("Copied the code.").unwrap();
    assert_eq!(app.screen().clipboard(), Some("K7QX2M"));

    // The next form is empty, but for who shares.
    app.press("Back to Layout Manager").unwrap();
    app.wait_for(MANAGER).unwrap();
    app.press("Share all layouts").unwrap();
    app.wait_for("1 of 2 layouts, the others are empty")
        .unwrap();
    let typed = |id: &str| app.screen().input_text(id).unwrap().unwrap_or_default();
    assert_eq!(typed(NAME), "");
    assert_eq!(typed("id:share-description"), "");
    assert_eq!(typed("id:share-author"), "krishna");
    assert!(!app.screen().enabled("id:share-send").unwrap());
}

#[test]
fn what_may_be_empty_is_not_sent_and_it_is_not_listed_unasked() {
    let mut bench = launch(
        nsh_testing::windowed_root::<OnePage>(),
        None,
        vec![stub("POST /v1/layouts", 201, sharing())],
    );
    bench.fill(&"x".repeat(NAME_LIMIT + 5));
    bench.send();
    bench.app.wait_for("id:shared-code").unwrap();
    let sent = &bench.sent()[0];
    assert_eq!(sent["name"], "x".repeat(NAME_LIMIT));
    assert_eq!(sent["public"], false);
    assert!(sent.get("author").is_none() && sent.get("description").is_none());
}

#[test]
fn what_the_clipboard_refuses_is_said_and_shown_to_be_copied() {
    let mut capabilities = Capabilities::all();
    capabilities.clipboard = false;
    let root = nsh_testing::windowed_root::<OnePage>().capabilities(capabilities);
    let mut bench = launch(root, None, vec![stub("POST /v1/layouts", 201, sharing())]);
    bench.fill("Scalping Desk");
    bench.send();
    let app = &mut bench.app;
    app.wait_for("“Scalping Desk” is shared. The clipboard did not take its link; copy it above.")
        .unwrap();
    app.press("Copy the link").unwrap();
    app.wait_for(&format!(
        "The clipboard did not take the link. It is {LINK}"
    ))
    .unwrap();
    assert_eq!(bench.keys(), secret());
}

#[test]
fn one_page_has_no_row_that_shares_all() {
    let mut bench = launch(nsh_testing::windowed_root::<OnePage>(), None, Vec::new());
    bench.open_manager();
    let shows = |app: &Headless, label: &str| app.screen().matches(label).unwrap();
    assert!(shows(&bench.app, "label:Share layout 1"));
    assert!(!shows(&bench.app, "label:Share all layouts"));
    // Nor is there a list of what was never shared.
    assert!(!shows(&bench.app, "label:Shared from this device"));
    bench.app.press("Add layout page").unwrap();
    bench.app.wait_for("label:Share all layouts").unwrap();
}

#[test]
fn an_empty_page_says_so_before_anything_is_typed() {
    let mut bench = launch(nsh_testing::windowed_root::<TwoPages>(), None, Vec::new());
    bench.open_manager();
    bench.app.press("Share layout 2").unwrap();
    bench
        .app
        .wait_for("There is no widget on this page to share.")
        .unwrap();
}

/// A route that answers only once it is told to.
type Held = Arc<Mutex<Vec<StubReply>>>;

fn held(route: &str) -> (Held, (String, StubRoute)) {
    let held = Held::default();
    let route = {
        let held = held.clone();
        handler(route, move |_, reply| held.lock().unwrap().push(reply))
    };
    (held, route)
}

fn release(held: &Held, status: u16, body: &Value) {
    for reply in held.lock().unwrap().drain(..) {
        answer(reply, status, body);
    }
}

#[test]
fn the_key_is_kept_though_the_panel_closed_while_it_was_on_its_way() {
    let (waiting, route) = held("POST /v1/layouts");
    let mut bench = launch(nsh_testing::windowed_root::<OnePage>(), None, vec![route]);
    bench.app.set_clipboard(Some("mine".to_owned()));
    bench.fill("Scalping Desk");
    bench.send();
    bench.app.wait_for("Sharing…").unwrap();
    assert!(!bench.app.screen().enabled("id:share-send").unwrap());
    // Nor can what is on its way be typed over, or sent by Return again.
    assert!(bench.app.type_text(NAME, "\n").is_err());
    bench.app.press("Close Share Layout").unwrap();
    bench.app.wait_for_gone(FORM, WAIT).unwrap();

    // Coming back shows the one on its way.
    bench.open_manager();
    bench.app.press("Share layout 1").unwrap();
    bench.app.wait_for("Sharing…").unwrap();
    bench.app.press("Close Share Layout").unwrap();
    bench.app.wait_for_gone(FORM, WAIT).unwrap();

    release(&waiting, 201, &sharing());
    let storage = bench.storage.clone();
    bench
        .app
        .wait_until("the key is saved", WAIT, |_| {
            storage.entries().contains_key(SAVED)
        })
        .unwrap();
    assert_eq!(bench.keys(), secret());
    assert_eq!(bench.sent().len(), 1);
    // What was copied meanwhile stays, and the manager says what came of it.
    assert_eq!(bench.app.screen().clipboard(), Some("mine"));
    bench.open_manager();
    bench
        .app
        .wait_for("“Scalping Desk” is shared. Its code is K7QX2M.")
        .unwrap();
    assert!(
        bench
            .app
            .screen()
            .matches("label:Shared from this device")
            .unwrap()
    );
}

#[test]
fn why_it_was_not_shared_is_said_and_what_was_typed_stays() {
    let error = |code: &str| json!({ "code": code, "message": "the server's own words" });
    let refused = |status: u16, headers: &[(&str, &str)], body: Value| {
        let mut response = StubResponse::default();
        response.status = status;
        response.body = serde_json::to_vec(&body).unwrap();
        response.headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        response
    };
    let mut offline = StubResponse::default();
    offline.error = Some("offline".to_owned());
    let limited = error("RATE_LIMITED");
    let cases = [
        (
            refused(429, &[("Retry-After", "2941")], limited.clone()),
            "Too many layouts were shared. The next one can go in 50 minutes.",
        ),
        (
            refused(429, &[], limited),
            "Too many layouts were shared. Try again later.",
        ),
        (
            refused(413, &[], error("LAYOUT_TOO_LARGE")),
            "“Scalping Desk” is too large to share.",
        ),
        (offline, "No connection to Lattice's server."),
        (
            refused(502, &[], Value::Null),
            "No connection to Lattice's server.",
        ),
        // A server older than shared layouts, and one that keeps nothing.
        (
            refused(404, &[], Value::Null),
            "Shared layouts are not available yet.",
        ),
        (
            refused(503, &[], error("RECORDER_OFF")),
            "Shared layouts are not available yet.",
        ),
        (
            refused(400, &[], error("VALIDATION_ERROR")),
            "“Scalping Desk” was not shared: the server's own words",
        ),
        // Shared, for all anybody knows.
        (
            refused(201, &[], json!({})),
            "Lattice's server gave no clear answer. “Scalping Desk” may be shared all the same.",
        ),
    ];
    let next = Arc::new(Mutex::new(None));
    let route = {
        let next = next.clone();
        handler("POST /v1/layouts", move |_, reply| {
            reply.send(next.lock().unwrap().take().expect("one is sent at a time"));
        })
    };
    let mut bench = launch(nsh_testing::windowed_root::<OnePage>(), None, vec![route]);
    bench.fill("Scalping Desk");
    for (response, said) in cases {
        *next.lock().unwrap() = Some(response);
        bench.send();
        bench
            .app
            .wait_until(said, WAIT, |app| {
                app.shows(said) && app.enabled("id:share-send").unwrap()
            })
            .unwrap();
        let typed = bench.app.screen().input_text(NAME).unwrap();
        assert_eq!(typed, Some("Scalping Desk"), "{said}");
    }
    assert!(bench.keys().is_empty());
}

#[test]
fn a_layout_is_removed_by_its_key_once_that_is_confirmed() {
    let mut nameless = kept("AAAAAA", "Other", false);
    nameless["slug"] = json!("");
    let saved = json!([kept("K7QX2M", "Desk", true), nameless]);
    let mut opened = sharing();
    opened["uses"] = json!(12);
    opened["layout"] = json!({});
    let key = Arc::new(Mutex::new(Vec::new()));
    let remove = {
        let key = key.clone();
        handler("DELETE /v1/layouts/K7QX2M", move |request, reply| {
            let mut headers = request.headers.into_iter();
            let sent = headers.find(|(name, _)| name.eq_ignore_ascii_case("authorization"));
            key.lock().unwrap().push(sent.unwrap().1);
            let mut response = StubResponse::default();
            response.status = 204;
            reply.send(response);
        })
    };
    let mut bench = launch(
        nsh_testing::windowed_root::<OnePage>(),
        Some(saved),
        vec![
            remove,
            stub("GET /v1/layouts/K7QX2M", 200, opened),
            stub(
                "GET /v1/layouts/AAAAAA",
                404,
                json!({ "code": "LAYOUT_NOT_FOUND", "message": "" }),
            ),
        ],
    );
    bench.open_list();
    let app = &mut bench.app;
    app.wait_for("listed · opened 12 times").unwrap();
    app.wait_for("no longer there").unwrap();
    app.press("Copy the link of Desk").unwrap();
    app.wait_for("Copied the link of “Desk”.").unwrap();
    assert_eq!(app.screen().clipboard(), Some(LINK));

    // One without a name in links goes by its code.
    app.press("Copy the link of Other").unwrap();
    app.wait_for("Copied the link of “Other”.").unwrap();
    let by_code = "https://www.latticeterminal.com/l/AAAAAA";
    assert_eq!(app.screen().clipboard(), Some(by_code));

    let question = "Remove “Desk”? Its code and link stop working for everybody.";
    app.press("Remove Desk").unwrap();
    app.wait_for(question).unwrap();
    app.press("Cancel").unwrap();
    app.wait_for_gone(question, WAIT).unwrap();
    assert!(key.lock().unwrap().is_empty());

    app.press("Remove Desk").unwrap();
    app.wait_for(question).unwrap();
    app.press("Remove layout").unwrap();
    app.wait_for("“Desk” is removed.").unwrap();
    app.wait_for_gone("id:shared-K7QX2M", WAIT).unwrap();
    assert_eq!(*key.lock().unwrap(), ["Bearer key of K7QX2M"]);
    let kept = vec![("AAAAAA".to_owned(), "key of AAAAAA".to_owned())];
    assert_eq!(bench.keys(), kept);
}

#[test]
fn one_that_is_gone_already_is_forgotten_and_one_that_is_not_removed_stays() {
    let saved = json!([kept("K7QX2M", "Desk", true), kept("AAAAAA", "Other", false)]);
    let error = |code: &str| json!({ "code": code, "message": "" });
    let mut bench = launch(
        nsh_testing::windowed_root::<OnePage>(),
        Some(saved),
        vec![
            stub("DELETE /v1/layouts/K7QX2M", 404, error("LAYOUT_NOT_FOUND")),
            stub("DELETE /v1/layouts/AAAAAA", 403, error("WRONG_KEY")),
            // A server without the routes knows of nothing being gone.
            stub("GET /v1/layouts/*", 404, Value::Null),
        ],
    );
    bench.open_list();
    let app = &mut bench.app;
    app.press("Remove Desk").unwrap();
    app.press("Remove layout").unwrap();
    app.wait_for("“Desk” was gone already.").unwrap();
    app.press("Remove Other").unwrap();
    app.press("Remove layout").unwrap();
    app.wait_for("“Other” was not removed: the server does not take its key.")
        .unwrap();
    assert!(app.shows("not listed"));
    assert_eq!(
        asked_times(&bench.network, "/v1/layouts/AAAAAA"),
        1,
        "only the removal: the first count ended the counting"
    );
    let kept = vec![("AAAAAA".to_owned(), "key of AAAAAA".to_owned())];
    assert_eq!(bench.keys(), kept);
}

#[test]
fn a_wait_is_said_in_minutes_or_hours_that_are_long_enough() {
    let said = |seconds| in_words(Duration::from_secs(seconds));
    assert_eq!(said(0), "1 minute");
    assert_eq!(said(61), "2 minutes");
    assert_eq!(said(3_600), "60 minutes");
    assert_eq!(said(5_401), "2 hours");
    assert_eq!(said(86_400), "24 hours");
}
