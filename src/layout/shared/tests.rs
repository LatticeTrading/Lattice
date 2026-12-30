use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::Headless;
use serde_json::{Map, json};

use super::*;
use crate::{
    data::{ferris::MarketSelection, portfolio::Account},
    layout::{
        self,
        grid::{self, Pane},
    },
    widgets::{WidgetKind, picker::Picker},
};

const ADDRESS: &str = "0x5D2F4460Ac3514AdA79f5D9838916E508Ab39Bb7";
/// Solana's are written in base58, without a mark of what they are.
const SOLANA: &str = "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU";

fn blank() -> StoredWorkspace {
    let mut workspace = StoredWorkspace::default();
    normalize(&mut workspace);
    workspace
}

fn account(address: &str) -> Account {
    Account {
        venue: "hyperliquid".to_owned(),
        address: address.to_owned(),
    }
}

/// Everything a widget may save that is its user's own, under every name one
/// saves it by.
fn personal() -> Value {
    let market = MarketSelection::bybit_btc_usdt();
    json!({
        "accounts": [account(ADDRESS), account(SOLANA)],
        "user": format!("address:{ADDRESS}"),
        "alerts": [{ "id": 1, "market": market, "when": "above", "value": "62000" }],
        "drawings": [{ "type": "hline", "market": "bybit", "points": [[1, 62_000]] }],
        "confirmOrders": false,
    })
}

/// What [`shareable`] makes of `workspace`, as whoever fetches it reads it.
fn sent(workspace: &StoredWorkspace, selected: &[usize]) -> Result<Value, String> {
    shareable(workspace, selected).map(|text| serde_json::from_str(text.get()).unwrap())
}

/// Every page of `workspace`.
fn all_of(workspace: &StoredWorkspace) -> Vec<usize> {
    workspace.pages.iter().map(|page| page.id).collect()
}

/// The settings each widget of `workspace` saves, at the widest.
fn saved_in(workspace: &StoredWorkspace) -> Vec<Value> {
    let panes = workspace
        .pages
        .iter()
        .flat_map(|page| &page.grid.layouts[4]);
    panes
        .flat_map(|pane| &pane.tabs)
        .map(|tab| match &tab.settings {
            TabWidget::Known(settings) => settings.to_value(),
            TabWidget::Unknown { settings, .. } => settings.clone().unwrap_or_default(),
        })
        .collect()
}

#[test]
fn every_widget_arrives_as_it_was_but_that_it_asks_before_an_order() {
    let (mut held, mut unasked) = (0, 0);
    for &kind in WidgetKind::ALL {
        let mut theirs = blank();
        layout::spawn_with(&mut theirs, WidgetSettings::read(kind, personal()));
        // As the wallet's card opens it, whatever the widget saves it as.
        if let Some(showing) = WidgetSettings::showing(kind, &account(SOLANA)) {
            layout::spawn_with(&mut theirs, showing);
        }
        let mut expected = saved_in(&theirs);
        let before = json!(expected).to_string();
        let own = [ADDRESS, SOLANA, "62000", "drawings"];
        held += usize::from(own.iter().any(|own| before.contains(own)));
        for settings in &mut expected {
            if let Some(members) = settings.as_object_mut() {
                unasked += usize::from(members.remove("confirmOrders").is_some());
            }
        }

        let mut mine = blank();
        open(&mut mine, &sent(&theirs, &all_of(&theirs)).unwrap()).unwrap();
        assert_eq!(saved_in(&mine), expected, "{kind:?}");
    }
    // The settings above are ones the widgets do save: the seven that watch
    // accounts, the Ethos Score, the alerts and the chart; and the Trade Panel.
    assert!(held >= 10, "only {held} widgets held anything");
    assert_eq!(unasked, 1);
}

#[test]
fn a_wallet_is_watched_where_a_widget_names_its_account() {
    let mut workspace = blank();
    let positions = json!({ "accounts": [account(SOLANA), account(ADDRESS)] });
    layout::spawn_with(
        &mut workspace,
        WidgetSettings::read(WidgetKind::Positions, positions),
    );
    let first = workspace.active_page_id;
    layout::add_page(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::Chart);
    let second = workspace.active_page_id;
    let mine = ADDRESS.to_lowercase();
    let on = |selected: &[usize]| watches(&workspace, selected, &mine);
    assert!(on(&[first, second]) && on(&[first]));
    assert!(!on(&[second]) && !on(&[]));
    assert!(!watches(&workspace, &[first, second], "0x00"));
}

#[test]
fn a_document_holds_one_page_or_all_of_them_and_nothing_of_before() {
    let mut workspace = blank();
    layout::spawn(&mut workspace, WidgetKind::Chart);
    layout::spawn(&mut workspace, WidgetKind::OrderBook);
    layout::remove_pane(&mut workspace, 1);
    let chart = json!({ "timeframe": "15m" });
    layout::spawn_with(
        &mut workspace,
        WidgetSettings::read(WidgetKind::Chart, chart.clone()),
    );
    for layout in &mut workspace.pages[0].grid.layouts {
        layout[0].tabs[0].title = "My 0x wallet".to_owned();
    }
    let first = workspace.active_page_id;
    layout::add_page(&mut workspace);
    let empty = workspace.active_page_id;
    layout::add_page(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::Watchlist);
    layout::spawn(&mut workspace, WidgetKind::Chart);
    let pane = workspace.pages[2].grid.layouts[4][1].clone();
    layout::close_tab(&mut workspace, pane.id, pane.active_tab);
    let unchanged = workspace.clone();

    // The blank page and the empty pane are dropped, ids begin at one and a
    // title says what the widget is.
    let all = sent(&workspace, &all_of(&workspace)).unwrap();
    assert_eq!(all["version"], 1);
    assert_eq!(
        (&all["active_page_id"], &all["next_page_id"]),
        (&json!(1), &json!(3))
    );
    let pages = all["pages"].as_array().unwrap();
    assert_eq!((pages.len(), &pages[1]["id"]), (2, &json!(2)));
    let grid = &pages[0]["grid"];
    let panes = grid["layouts"][4].as_array().unwrap();
    assert_eq!(
        (panes[0]["id"].as_u64(), panes[1]["id"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(
        (&grid["next_id"], &grid["next_tab_id"]),
        (&json!(2), &json!(2))
    );
    assert_eq!(panes[0]["tabs"][0]["title"], "Order Book");
    assert_eq!(panes[1]["active_tab"], panes[1]["tabs"][0]["id"]);
    assert_eq!(panes[1]["tabs"][0]["settings"], chart);
    assert_eq!(pages[1]["grid"]["layouts"][4].as_array().unwrap().len(), 1);

    let one = sent(&workspace, &[first]).unwrap();
    assert_eq!(one["pages"], json!([pages[0]]));
    // In the workspace's order, whatever theirs.
    let mut backwards = all_of(&workspace);
    backwards.reverse();
    assert_eq!(sent(&workspace, &backwards).unwrap(), all);
    assert!(shareable(&workspace, &[empty]).is_err());
    assert!(sent(&blank(), &all_of(&blank())).is_err());
    assert_eq!(workspace, unchanged);
}

#[test]
fn more_than_ferris_takes_is_said_before_it_is_sent() {
    let mut workspace = blank();
    for _ in 0..=MOST_PANES {
        layout::spawn(&mut workspace, WidgetKind::Chart);
    }
    let error = sent(&workspace, &all_of(&workspace)).unwrap_err();
    assert!(error.contains("60 panes"), "{error}");
    let mut workspace = blank();
    for _ in 0..=MOST_PAGES {
        layout::spawn(&mut workspace, WidgetKind::Chart);
        layout::add_page(&mut workspace);
    }
    assert!(sent(&workspace, &all_of(&workspace)).is_err());
    assert!(shareable(&workspace, &[1]).is_ok());
}

#[test]
fn an_id_is_read_from_every_way_it_is_passed_on() {
    let id = |text: &str| match Asked::read(text) {
        Ok(Asked::Layout(id)) => Some(id),
        _ => None,
    };
    for text in [
        "K7QX2M",
        " k7qx2m\n",
        "K7Q X2M",
        "k 7 q x 2 m",
        "- K7QX2M -",
        "https://www.latticeterminal.com/l/K7QX2M",
        "http://latticeterminal.com/l/k7qx2m/",
        "www.latticeterminal.com/l/K7QX2M",
        "LatticeTerminal.com/l/K7QX2M?utm=x#top",
        "https://www.latticeterminal.com/?layout=K7QX2M",
        "latticeterminal.com?layout=k7qx2m",
        "/?layout=K7Q%20X2M",
        "?theme=dusk&layout=K7QX2M",
        "/l/K7QX2M",
    ] {
        assert_eq!(id(text).as_deref(), Some("K7QX2M"), "{text}");
    }
    for text in [
        "scalping-desk-2",
        " Scalping-Desk-2 ",
        "https://www.latticeterminal.com/l/scalping-desk-2",
        "/?layout=scalping-desk-2",
    ] {
        assert_eq!(id(text).as_deref(), Some("scalping-desk-2"), "{text}");
    }
    // A name that would be a code without its hyphen stays a name, and a code
    // with one is still found.
    assert_eq!(id("my-desk").as_deref(), Some("my-desk"));
    assert_eq!(id("K7Q\u{2011}X2M").as_deref(), Some("K7QX2M"));
    assert_eq!(
        id("K7Q-X2M").and_then(|id| code_in(&id)).as_deref(),
        Some("K7QX2M")
    );
    assert_eq!(id("scalping").as_deref(), Some("scalping"));

    for text in [
        "",
        "-",
        "scalping desk",
        "K7QX2M K7QX2M",
        "caf\u{e9}",
        "a--b",
        &"a".repeat(49),
        "https://evil.example/l/K7QX2M",
        "https://latticeterminal.com.evil.example/l/K7QX2M",
        "https://latticeterminal.com@evil.example/l/K7QX2M",
        "//evil.example/l/K7QX2M",
        "https://www.latticeterminal.com:8080/l/K7QX2M",
        "https://www.latticeterminal.com/",
        "https://www.latticeterminal.com/x/K7QX2M",
        "https://www.latticeterminal.com/l/K7QX2M/use",
        "https://www.latticeterminal.com/l/..%2F",
        "javascript://layout/K7QX2M",
        "https://",
    ] {
        assert!(id(text).is_none(), "{text}");
        assert!(Asked::read(text).is_err(), "{text}");
    }

    let mut workspace = blank();
    layout::spawn(&mut workspace, WidgetKind::Chart);
    let code = layout::export_code(&workspace).unwrap();
    let Ok(Asked::Backup(read)) = Asked::read(&format!(" {code}\n")) else {
        panic!("a backup is read as one");
    };
    assert_eq!(layout::export_code(&read).unwrap(), code);
    assert!(Asked::read("LATTICE1.7b").is_err());
}

#[test]
fn a_shared_layout_opens_as_pages_of_its_own() {
    let mut theirs = blank();
    layout::spawn(&mut theirs, WidgetKind::Chart);
    layout::add_page(&mut theirs);
    layout::spawn(&mut theirs, WidgetKind::OrderBook);
    let document = sent(&theirs, &all_of(&theirs)).unwrap();

    // The active page is used when it is empty.
    let mut mine = blank();
    open(&mut mine, &document).unwrap();
    assert_eq!((mine.pages.len(), mine.active_page_id), (2, 1));
    // Every page there was stays, and the first one added shows.
    let before = mine.clone();
    open(&mut mine, &document).unwrap();
    assert_eq!((mine.pages.len(), mine.active_page_id), (4, 3));
    assert_eq!(mine.pages[..2], before.pages[..]);
    // The same layout twice is widgets of its own each time.
    assert_eq!(layout::widget_ids(&mine).len(), 4);
    assert_eq!(
        mine.pages[2].grid.layouts[4][0].tabs[0].kind(),
        Some(WidgetKind::Chart)
    );
}

/// A document of one page with `panes` at every breakpoint.
fn document(panes: &Value) -> Value {
    json!({ "version": 1, "active_page_id": 1, "next_page_id": 2, "pages": [{ "id": 1, "grid": {
        "layouts": [panes, panes, panes, panes, panes], "next_id": 1, "next_tab_id": 1,
    } }] })
}

fn pane(id: usize, tab: usize, rect: [u32; 4]) -> Value {
    let [x, y, w, h] = rect;
    json!({ "id": id, "rect": { "x": x, "y": y, "w": w, "h": h }, "active_tab": tab,
            "tabs": [{ "id": tab, "title": "Mine", "kind": "chart" }] })
}

#[test]
fn a_strangers_layout_turns_off_no_question_and_brings_no_name() {
    let mut chart = pane(1, 1, [0, 0, 24, 30]);
    chart["tabs"][0]["settings"] = personal();
    let mut orders = pane(2, 2, [24, 0, 24, 30]);
    orders["tabs"][0] = json!({ "id": 2, "title": "<b>", "kind": WidgetKind::TradePanel.id(),
                               "settings": { "confirmOrders": false, "instrument": "ETH" } });
    let mut newer = pane(3, 3, [0, 30, 24, 30]);
    newer["tabs"][0] = json!({ "id": 3, "title": "Free money", "kind": "moon-phase", "settings": {
        "account": account(ADDRESS), "confirmOrders": false,
        "panels": [[{ "confirmOrders": false, "size": 2 }]],
    } });
    let theirs = document(&json!([chart, orders, newer]));
    let contents = contents(&theirs).unwrap();
    assert_eq!((contents.widgets, contents.unknown), (3, 1));

    let mut mine = blank();
    open(&mut mine, &theirs).unwrap();
    let saved = serde_json::to_value(&mine).unwrap();
    let said = saved.to_string();
    for own in ["confirmOrders", "Mine", "<b>", "Free money"] {
        assert!(!said.contains(own), "{own}");
    }
    let settings = saved_in(&mine);
    assert_eq!(
        settings[0]["drawings"][0]["points"],
        json!([[1.0, 62_000.0]])
    );
    assert_eq!(settings[1], json!({ "instrument": "ETH" }));
    // A widget of a newer Lattice keeps its place, and what it saved, until
    // this one is newer.
    let kept = &saved["pages"][0]["grid"]["layouts"][4][2]["tabs"][0];
    assert_eq!(kept["kind"], "moon-phase");
    assert_eq!(
        settings[2],
        json!({ "account": account(ADDRESS), "panels": [[{ "size": 2 }]] })
    );
}

#[test]
fn more_than_ferris_sends_is_not_opened() {
    let mut theirs = pane(1, 1, [0, 0, 24, 30]);
    theirs["tabs"][0]["kind"] = json!("moon-phase");
    theirs["tabs"][0]["settings"] = json!("x".repeat(MOST_SENT));
    let mut mine = blank();
    let error = open(&mut mine, &document(&json!([theirs]))).unwrap_err();
    assert_eq!(error, "This layout is too large to be opened.");
    assert_eq!(mine, blank());
}

/// Everything somebody may do next to each page of `workspace`, at every
/// breakpoint, and what each leaves being a grid still.
fn use_every_page(workspace: &mut StoredWorkspace) {
    let holds = |workspace: &StoredWorkspace| {
        let mut pages = HashSet::new();
        for page in &workspace.pages {
            assert!(pages.insert(page.id));
            for (breakpoint, panes) in page.grid.layouts.iter().enumerate() {
                let (mut ids, mut tabs) = (HashSet::new(), HashSet::new());
                for pane in panes {
                    assert!(ids.insert(pane.id), "two panes {}", pane.id);
                    assert!(pane.rect.x + pane.rect.w <= grid::columns(breakpoint));
                    assert!(pane.rect.w > 0 && pane.rect.h > 0);
                    assert!(pane.tabs.iter().all(|tab| tabs.insert(tab.widget)));
                    let active = pane.tabs.iter().any(|tab| tab.id == pane.active_tab);
                    assert!(
                        active || pane.tabs.is_empty(),
                        "no tab of {} shows",
                        pane.id
                    );
                }
            }
        }
        assert!(pages.contains(&workspace.active_page_id));
    };
    holds(workspace);
    for page in workspace
        .pages
        .iter()
        .map(|page| page.id)
        .collect::<Vec<_>>()
    {
        layout::select_page(workspace, page);
        for breakpoint in 0..5 {
            let panes = layout::active_grid(workspace).layouts[breakpoint].clone();
            let drag = |pane: &Pane, dx, dy, resize| {
                grid::dragged(&panes, pane.id, dx, dy, 1264.0, breakpoint, resize)
            };
            for pane in panes.first().into_iter().chain(panes.last()) {
                drag(pane, 1.0e9, 1.0e9, false);
                drag(pane, -1.0e9, -1.0e9, true);
                layout::active_grid_mut(workspace).layouts[breakpoint] =
                    drag(pane, 40.0, 64.0, true);
            }
        }
        layout::spawn(workspace, WidgetKind::Chart);
        let panes = layout::active_grid(workspace).layouts[4].clone();
        let (first, last) = (panes[0].clone(), panes[panes.len() - 1].id);
        layout::add_tab(workspace, first.id, WidgetKind::OrderBook);
        holds(workspace);
        layout::move_tab(workspace, first.id, first.active_tab, last, 0);
        layout::close_tab(workspace, first.id, first.active_tab);
        layout::remove_pane(workspace, first.id);
        holds(workspace);
    }
    layout::add_page(workspace);
    layout::spawn(workspace, WidgetKind::Chart);
    layout::add_page(workspace);
    holds(workspace);
    // And it is what the next start opens.
    let mut again: StoredWorkspace =
        serde_json::from_value(serde_json::to_value(&*workspace).unwrap()).unwrap();
    normalize(&mut again);
    holds(&again);
}

/// Documents nobody made with this app.
fn hostile() -> Vec<(&'static str, Value)> {
    const MOST: u32 = u32::MAX;
    let one = [0, 0, 24, 30];
    let mut empty = pane(1, 1, one);
    empty["tabs"] = json!([]);
    let mut lost = pane(2, 2, one);
    lost["active_tab"] = json!(99);
    let mut twins = pane(1, 5, one);
    twins["tabs"] = json!([
        { "id": 5, "title": "", "kind": "chart" }, { "id": 5, "title": "", "kind": WidgetKind::OrderBook.id() },
        { "id": usize::MAX, "title": "", "kind": "chart" },
    ]);
    let mut counters = document(&json!([pane(usize::MAX, usize::MAX, one), pane(1, 1, one)]));
    counters["next_page_id"] = json!(usize::MAX);
    counters["active_page_id"] = json!(usize::MAX);
    counters["pages"][0]["id"] = json!(usize::MAX);
    counters["pages"][0]["grid"]["next_id"] = json!(usize::MAX);
    counters["pages"][0]["grid"]["next_tab_id"] = json!(usize::MAX);
    let mut pages = counters.clone();
    let page = pages["pages"][0].clone();
    pages["pages"] = json!([page, page, page]);
    let mut uneven = document(&json!([pane(1, 1, one), pane(2, 2, one)]));
    uneven["pages"][0]["grid"]["layouts"][4] = json!([pane(2, 1, one), pane(3, 2, one)]);
    let stack = |count: usize| -> Value {
        let panes = (1..=count).map(|id| pane(id, id, [0, 0, MOST, MOST]));
        document(&panes.collect())
    };
    vec![
        (
            "huge",
            document(&json!([
                pane(1, 1, [MOST, MOST, MOST, MOST]),
                pane(2, 2, [MOST, 0, 1, 1]),
                pane(3, 3, [0, MOST, 0, 0]),
                pane(4, 4, [47, MOST - 1, 2, 2]),
            ])),
        ),
        ("stacked", stack(20)),
        ("empty", document(&json!([empty, lost]))),
        ("twins", document(&json!([twins, twins, pane(1, 5, one)]))),
        ("counters", counters),
        ("pages", pages),
        ("uneven", uneven),
        ("many", stack(3_000)),
    ]
}

/// `document` as somebody would paste it.
fn as_code(document: &Value) -> String {
    let hex = document
        .to_string()
        .bytes()
        .fold(String::new(), |mut hex, byte| {
            use std::fmt::Write as _;
            write!(hex, "{byte:02x}").unwrap();
            hex
        });
    format!("LATTICE1.{hex}")
}

#[test]
fn a_strangers_document_never_breaks_the_workspace_it_opens_in() {
    for (name, theirs) in hostile() {
        let mut mine = blank();
        layout::spawn(&mut mine, WidgetKind::Chart);
        let before = mine.clone();
        match open(&mut mine, &theirs) {
            Ok(()) => use_every_page(&mut mine),
            // More than a layout may hold, or further down than one may
            // reach: refused, with nothing changed.
            Err(_) => {
                assert!(["many", "stacked"].contains(&name), "{name}");
                assert_eq!(mine, before);
            }
        }
        // A pasted code can hold the same, and is not turned away.
        let mut pasted = import_code(&as_code(&theirs)).unwrap();
        use_every_page(&mut pasted);
    }
}

#[test]
fn what_is_shown_of_a_layout_is_what_is_added() {
    let blank_page = json!({ "id": 7, "grid": { "layouts": [[], [], [], [], []],
                                             "next_id": 1, "next_tab_id": 1 } });
    let mut gapped = document(&json!([pane(1, 1, [0, 0, 24, 30])]));
    let mut last = document(&json!([
        pane(1, 1, [0, 0, 12, 10]),
        pane(2, 2, [12, 0, 36, 45])
    ]));
    last["pages"][0]["id"] = json!(9);
    let last = last["pages"][0].take();
    gapped["pages"]
        .as_array_mut()
        .unwrap()
        .extend([blank_page, last]);
    let seen = contents(&gapped).unwrap();
    let rows: Vec<_> = seen.pages.iter().map(|page| page.rows).collect();
    assert_eq!((rows, seen.widgets), (vec![30, 45], 3));

    let mut all = hostile();
    all.push(("gapped", gapped));
    for (name, theirs) in all {
        let mut mine = StoredWorkspace::default();
        layout::normalize(&mut mine);
        layout::spawn(&mut mine, WidgetKind::Chart);
        let own = mine.pages.len();
        let opened = open(&mut mine, &theirs);
        let shown = contents(&theirs);
        assert_eq!(opened.as_ref().err(), shown.as_ref().err(), "{name}");
        let Ok(shown) = shown else { continue };
        let added = &mine.pages[own..];
        assert_eq!(shown.pages.len(), added.len(), "{name}");
        for (page, drawn) in added.iter().zip(&shown.pages) {
            let widest = page.grid.layouts[4].iter().map(|pane| pane.rect);
            let shown = drawn.panes.iter().map(|pane| Rect {
                x: pane.x,
                y: pane.y,
                w: pane.w,
                h: pane.h,
            });
            assert!(widest.eq(shown), "{name}");
        }
    }
}

#[test]
fn what_is_no_layout_is_refused_in_words() {
    let mut newer = document(&json!([pane(1, 1, [0, 0, 24, 30])]));
    newer["version"] = json!(2);
    let mut crowded = pane(1, 1, [0, 0, 24, 30]);
    let tab = crowded["tabs"][0].clone();
    crowded["tabs"] = json!(vec![tab; 5_000]);
    let mut empty = pane(1, 1, [0, 0, 24, 30]);
    empty["tabs"] = json!([]);
    for theirs in [
        newer,
        document(&json!([crowded])),
        document(&json!([empty])),
        document(&json!([])),
        document(&json!([{ "id": -1 }])),
        json!({ "version": 1 }),
        json!({}),
        Value::Null,
    ] {
        let mut mine = blank();
        let before = mine.clone();
        let error = open(&mut mine, &theirs).unwrap_err();
        assert!(error.ends_with('.') && !error.contains("serde"), "{error}");
        assert_eq!(mine, before);
    }
}

#[test]
fn the_repair_leaves_an_honest_workspace_as_it_was() {
    let mut mine = blank();
    for template in layout::templates::ALL {
        layout::templates::apply(&mut mine, template, 744.0);
    }
    // A gap left by a pane put lower, a pane left empty, one taken out and a
    // tab moved: nothing of it is damage.
    let panes = layout::active_grid(&mine).layouts[4].clone();
    let lower = grid::dragged(&panes, panes[3].id, 0.0, 640.0, 1264.0, 4, false);
    layout::active_grid_mut(&mut mine).layouts[4] = lower;
    layout::remove_pane(&mut mine, panes[1].id);
    layout::close_tab(&mut mine, panes[2].id, panes[2].active_tab);
    layout::add_tab(&mut mine, panes[2].id, WidgetKind::Watchlist);
    let moved = layout::active_grid(&mine).layouts[4][1].active_tab;
    assert!(layout::move_tab(
        &mut mine,
        panes[2].id,
        moved,
        panes[3].id,
        0
    ));
    let mut repaired = mine.clone();
    normalize(&mut repaired);
    assert_eq!(repaired, mine);
}

/// The workspace a hostile code leaves, on screen.
#[component]
fn Opened() -> impl IntoElement {
    let mut mine = blank();
    for (_, theirs) in hostile() {
        // Those refused add nothing.
        let _ = open(&mut mine, &theirs);
    }
    // Shown first, the page with the least.
    let first = mine.pages[0].id;
    layout::select_page(&mut mine, first);
    let workspace = signal(mine);
    let ids = workspace.with_untracked(|state| {
        let pages = state.pages.iter().map(|page| page.id);
        pages.collect::<Vec<_>>()
    });
    let turn = ids.into_iter().map(move |id| {
        crate::ui::button(format!("Page {id}"), crate::ui::Tone::Normal)
            .on_press(move || workspace.update(|state| layout::select_page(state, id)))
    });
    view()
        .size_full()
        .flex_col()
        .child(text(move || {
            format!("Shows {}", workspace.with(|state| state.active_page_id))
        }))
        .child(view().h(px(24.0)).flex_row().children(turn))
        .child(layout::workspace(workspace, Picker::new()))
}

#[test]
fn every_page_a_stranger_made_can_be_shown() {
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(px(1280.0), px(800.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<Opened>())
    })
    .unwrap();
    app.wait_for("Shows 1").unwrap();
    for page in 1..=6 {
        app.press(&format!("Page {page}")).unwrap();
        app.wait_for(&format!("Shows {page}")).unwrap();
    }
}

#[test]
fn settings_deeper_than_any_widgets_do_no_harm() {
    let mut deep = Map::new();
    // As deep as JSON is read at all, inside a document.
    for _ in 0..110 {
        deep = Map::from_iter([("market".to_owned(), Value::Object(deep))]);
    }
    let mut chart = pane(1, 1, [0, 0, 24, 30]);
    chart["tabs"][0]["settings"] = Value::Object(deep);
    let mut mine = blank();
    open(&mut mine, &document(&json!([chart]))).unwrap();
    assert_eq!(layout::widget_ids(&mine).len(), 1);
}
