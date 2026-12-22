//! The updates, headless: the notes and the figures the prompt shows, and
//! the whole app as `nsh package` would have made it, against a release
//! that a stubbed GitHub has.

use std::sync::Arc;

use nsh_core::platform::{Idiom, Os};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse, WAIT};
use serde_json::{Value, json};

use super::*;

const SETTINGS_KEY: &str = "lattice.settings.v1";
const PROMPT: &str = "id:update-prompt";
/// The Everything Bar's button.
const BUTTON: &str = "id:update-button";

#[test]
fn the_notes_read_as_headings_items_and_text_without_their_marks() {
    let notes = "## What's new\n\n- **Faster** charts\n* See [the docs](https://x.y/z) for `nsh`\n---\nThanks!";
    assert_eq!(
        blocks(notes),
        [
            Block::Heading("What's new".into()),
            Block::Item("Faster charts".into()),
            Block::Item("See the docs for nsh".into()),
            Block::Text("Thanks!".into()),
        ]
    );
    assert_eq!(plain("a [b] c"), "a [b] c");
}

#[test]
fn a_download_reads_in_megabytes_and_fills_the_head() {
    let at = |received, total, rate| Step::Downloading {
        received,
        total,
        rate,
    };
    let half = at(3_200_000, Some(6_400_000), 2_100_000);
    assert_eq!(figures(&half), "3.2 MB of 6.4 MB  ·  2.1 MB/s");
    assert_eq!(fraction(&half), Some(0.5));
    assert_eq!(share(&half), "50%");
    let unknown = at(512_000, None, 0);
    assert_eq!(figures(&unknown), "0.5 MB");
    assert_eq!((fraction(&unknown), share(&unknown)), (None, String::new()));
    assert_eq!(fraction(&at(0, Some(0), 0)), None);
    assert_eq!(fraction(&Step::Ready), Some(1.0));
    assert_eq!(fraction(&Step::Found), None);
}

/// A packaged app's assets: the update configuration alone.
struct Packaged;

impl nsh_engine::Assets for Packaged {
    fn read(&self, uri: &str) -> Result<Vec<u8>, String> {
        let config = json!({
            "id": "com.latticetrading.lattice",
            "name": "Lattice",
            "version": "0.1.0",
            "github": "LatticeTrading/Lattice",
        });
        match uri {
            "asset:/nsh-updater.json" => Ok(config.to_string().into_bytes()),
            _ => Err(format!("no {uri}")),
        }
    }
}

fn desktop(storage: Arc<MemoryStorage>) -> EngineConfig {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<crate::App>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(storage);
    config
}

/// The app as it was packaged, its settings `settings`, whose newest
/// release is `newest`: none for a machine without a network. It is not
/// where a package is installed, so it cannot replace itself.
fn packaged(
    newest: Option<&str>,
    settings: &Value,
) -> (Headless, Arc<MemoryStorage>, Arc<StubNetwork>) {
    let page = "https://github.com/LatticeTrading/Lattice/releases";
    let route = newest.map(|version| {
        let manifest = json!({
            "id": "com.latticetrading.lattice",
            "version": version,
            "notes": "Lattice moves on.\n\n- Updates: **checked** from Settings",
            "platforms": {
                nsh_updater::platform(): { "url": format!("{page}/download/new.tar.gz") },
            },
        });
        let mut response = StubResponse::default();
        response.status = 200;
        response.body = manifest.to_string().into_bytes();
        (format!("{page}/latest/download/latest.json"), response)
    });
    let network = Arc::new(StubNetwork::new(route));
    let storage = MemoryStorage::new([(SETTINGS_KEY.to_owned(), settings.to_string())]);
    let mut config = desktop(storage.clone());
    config.assets = Some(Arc::new(Packaged));
    config.network = Some(network.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:everything-bar").unwrap();
    (app, storage, network)
}

/// Whether the app asked for the newest release.
fn asked(network: &StubNetwork) -> bool {
    let requests = network.requests();
    requests
        .iter()
        .any(|request| request.url.ends_with("/latest.json"))
}

fn saved(storage: &MemoryStorage) -> Value {
    serde_json::from_str(&storage.entries()[SETTINGS_KEY]).unwrap()
}

fn open_settings(app: &mut Headless) {
    app.press("label:Application settings").unwrap();
    app.wait_for("id:settings").unwrap();
}

#[test]
fn a_new_version_is_offered_at_launch_until_it_is_ignored() {
    let (mut app, storage, _) = packaged(Some("9.9.9"), &json!({}));
    app.wait_for(PROMPT).unwrap();
    assert!(app.shows("Lattice 9.9.9 is available"));
    assert!(app.shows("You have 0.1.0"));
    // It opened as wide as it is, in the middle.
    let nodes = app.screen().layout_nodes();
    let prompt = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("update-prompt"))
        .unwrap()
        .bounds;
    assert_eq!(prompt.size.width.0, 478.0);
    let (left, top) = (prompt.origin.x.0, prompt.origin.y.0);
    assert_eq!(left, 1280.0 - left - prompt.size.width.0);
    assert!((top - (800.0 - top - prompt.size.height.0)).abs() <= 1.0);
    assert!(app.shows("Updates: checked from Settings"));

    // Closed, the bar's button still says so and opens it again.
    app.press("id:update-later").unwrap();
    app.wait_for_gone(PROMPT, WAIT).unwrap();
    app.press(BUTTON).unwrap();
    app.wait_for(PROMPT).unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone(PROMPT, WAIT).unwrap();

    // So does Settings, which has Ignore in the check's place.
    open_settings(&mut app);
    app.wait_for("9.9.9 is available.").unwrap();
    assert!(!app.shows("id:update-check"));
    app.press("id:update-view").unwrap();
    app.wait_for(PROMPT).unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone(PROMPT, WAIT).unwrap();
    app.press("id:update-ignore").unwrap();
    app.wait_for("id:update-check").unwrap();
    assert!(!app.shows("9.9.9 is available."));
    assert!(!app.shows(BUTTON));
    assert_eq!(saved(&storage)["updates"]["ignored"], "9.9.9");

    // The next launch says nothing of it; the user's own check does.
    let (mut app, _, network) = packaged(Some("9.9.9"), &saved(&storage));
    open_settings(&mut app);
    app.wait_until("the check at launch", WAIT, |screen| {
        asked(&network) && screen.enabled("id:update-check") == Ok(true)
    })
    .unwrap();
    assert!(!app.shows(PROMPT));
    assert!(!app.shows(BUTTON));
    app.press("id:update-check").unwrap();
    app.wait_for(PROMPT).unwrap();

    // An app that cannot replace itself opens the release.
    app.press("id:update-prompt >> id:update-open").unwrap();
    app.wait_for_gone(PROMPT, WAIT).unwrap();
    let opened = app.screen().opened_urls();
    assert!(opened[0].ends_with("/download/new.tar.gz"), "{opened:?}");
}

#[test]
fn settings_check_for_updates_and_keep_when_and_how() {
    let off = json!({ "updates": { "every_hours": 0 } });
    let (mut app, storage, network) = packaged(Some("0.1.0"), &off);
    open_settings(&mut app);
    app.wait_for("id:update-check").unwrap();
    assert!(!asked(&network), "checks are off");
    app.press("id:update-check").unwrap();
    app.wait_for("Lattice is up to date.").unwrap();
    assert!(!app.shows(PROMPT));

    app.press("label:Check for updates every 6 hours").unwrap();
    app.press("text:When asked").unwrap();
    assert_eq!(saved(&storage)["updates"]["every_hours"], 6);
    assert_eq!(saved(&storage)["updates"]["on_quit"], false);
}

#[test]
fn a_check_that_fails_says_so_in_settings_only() {
    let (mut app, _, _) = packaged(None, &json!({}));
    open_settings(&mut app);
    app.wait_for("text:/^Could not check for updates: /")
        .unwrap();
    assert!(!app.shows(PROMPT));
    assert!(!app.shows(BUTTON));
}

#[test]
fn a_development_build_does_not_update() {
    let mut app = Headless::start(desktop(MemoryStorage::new([]))).unwrap();
    app.wait_for("id:everything-bar").unwrap();
    open_settings(&mut app);
    app.wait_for("A development build does not update itself.")
        .unwrap();
    assert!(app.shows(&format!("{} (development)", env!("CARGO_PKG_VERSION"))));
}
