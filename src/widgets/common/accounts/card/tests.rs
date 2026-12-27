//! The wallet card, opened from the account widgets that show wallets.

use std::collections::BTreeMap;

use nsh_testing::{Headless, WAIT};
use serde_json::{Value, json};

use super::*;
use crate::{
    data::portfolio::{Leverage, MarginMode, Position},
    widgets::common::accounts::{
        NONE,
        testing::{
            IDLE, LIMITED, MASTER, MASTER_AGENT, MASTER_SUB, TRADER, USER, accounts, asked, count,
            on, start, start_storing, workspace_of,
        },
    },
};

const NAMES: &str = "lattice.wallet-names.v1";
const GROUPS: &str = "lattice.address-groups.v1";
const WORKSPACE: &str = "lattice.workspace.v1";
const CARD: &str = "id:wallet-card";
const NAME: &str = "id:wallet-card-name";

/// A Positions of two wallets: each row's mark is its wallet's.
#[component]
fn Two() -> impl IntoElement {
    let both = accounts(&[on("hyperliquid", USER), on("lighterxyz", TRADER)]);
    workspace_of(WidgetKind::Positions, Some(both))
}

/// One of a wallet that holds nothing and one whose requests are refused.
#[component]
fn Bare() -> impl IntoElement {
    let both = accounts(&[on("hyperliquid", IDLE), on("hyperliquid", LIMITED)]);
    workspace_of(WidgetKind::Positions, Some(both))
}

/// Opens the card of the `at`th wallet the widget lists in its settings.
fn open_listed(app: &mut Headless, at: usize) {
    app.wait_for("id:positions").unwrap();
    app.press("Widget settings").unwrap();
    let line = format!("id:positions-settings >> id:positions-wallet-{at}");
    app.wait_for(&line).unwrap();
    app.press(&line).unwrap();
    app.wait_for(CARD).unwrap();
}

/// What `storage`'s entries hold under `key`.
fn saved(entries: &BTreeMap<String, String>, key: &str) -> Value {
    serde_json::from_str(&entries[key]).unwrap()
}

#[test]
fn a_name_typed_in_the_card_survives_a_restart() {
    let (mut app, storage) = start_storing(nsh_testing::windowed_root::<Two>(), []);
    open_listed(&mut app, 0);
    // Nothing confirms it: closed at once, it is kept.
    app.type_text(NAME, " Desk whale").unwrap();
    app.press_key("Escape").unwrap();
    app.wait_for_gone(CARD, WAIT).unwrap();
    let kept: BTreeMap<String, String> = storage.entries().into_iter().collect();
    assert_eq!(
        saved(&kept, NAMES),
        json!({ "names": { USER: "Desk whale" } })
    );

    let (mut app, storage) = start_storing(
        nsh_testing::windowed_root::<Two>(),
        [(NAMES.to_owned(), kept[NAMES].clone())],
    );
    open_listed(&mut app, 0);
    let named = |app: &Headless| {
        let name = app.screen().input_text(NAME).unwrap();
        name.unwrap_or_default().to_owned()
    };
    assert_eq!(named(&app), "Desk whale");
    // Another wallet has its own; the card moves to it.
    app.press("id:positions-settings >> id:positions-wallet-1")
        .unwrap();
    app.wait_until("the other wallet", WAIT, |screen| screen.shows(TRADER))
        .unwrap();
    assert_eq!(named(&app), "");
    assert_eq!(app.screen().count(CARD).unwrap(), 1);
    // Emptied, a wallet has no name again.
    app.press("id:positions-settings >> id:positions-wallet-0")
        .unwrap();
    app.wait_until("the first wallet", WAIT, |screen| screen.shows(USER))
        .unwrap();
    app.clear(NAME).unwrap();
    app.wait_until("no name", WAIT, |_| {
        let entries = storage.entries();
        entries[NAMES] == r#"{"names":{}}"#
    })
    .unwrap();
}

#[test]
fn open_in_adds_a_pane_of_the_widget_showing_the_account() {
    let (mut app, storage) = start_storing(nsh_testing::windowed_root::<Two>(), []);
    open_listed(&mut app, 1);
    app.press("id:wallet-card-open").unwrap();
    app.wait_for("id:wallet-card-widgets").unwrap();
    // The widgets that show an account, and no other.
    let offered = |id: &str| format!("id:wallet-card-open-{id}");
    for id in [
        "account-performance",
        "account-summary",
        "open-orders",
        "pnl-calendar",
        "positions",
        "risk-monitor",
        "trade-history",
    ] {
        assert!(app.screen().matches(&offered(id)).unwrap(), "{id}");
    }
    assert_eq!(
        app.screen()
            .count("id:wallet-card-widgets >> role:menuitem")
            .unwrap(),
        7
    );

    app.press(&offered("positions")).unwrap();
    app.wait_for("label:Change account: Lighter 0xe117…b9a8")
        .unwrap();
    assert!(!app.screen().matches(CARD).unwrap());
    // The pane is saved with it, beside the one there was.
    let kept: BTreeMap<String, String> = storage.entries().into_iter().collect();
    let workspace = saved(&kept, WORKSPACE);
    let panes = workspace["pages"][0]["grid"]["layouts"][4]
        .as_array()
        .unwrap();
    assert_eq!(panes.len(), 2);
    assert_eq!(
        panes[1]["tabs"][0]["settings"],
        json!({ "account": on("lighterxyz", TRADER) })
    );
}

#[test]
fn a_mark_opens_the_card_with_the_wallets_figures() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Two>());
    let mark = "id:positions-table >> label:Hyperliquid 0x0123…4567";
    app.wait_until("the marks", WAIT, |screen| screen.count(mark) == Ok(2))
        .unwrap();
    app.press(&format!("{mark} >> nth=0")).unwrap();
    app.wait_for("id:wallet-card-positions").unwrap();
    assert!(app.shows(USER));
    assert!(
        app.screen()
            .matches("id:wallet-card-count >> text:2")
            .unwrap()
    );
    for shown in ["$13,109.48", "$6,100.00", "+$100.00 (+8.33%)"] {
        let text = format!("{CARD} >> text:{shown}");
        assert!(app.screen().matches(&text).unwrap(), "{shown}");
    }
    // It is the widget's report: nothing more was asked for.
    assert_eq!(count(&asked(&network), "clearinghouseState", USER), 1);

    app.press("id:wallet-card-copy").unwrap();
    app.wait_until("copied", WAIT, |screen| screen.clipboard() == Some(USER))
        .unwrap();
}

#[test]
fn the_card_says_that_nothing_is_open_and_why_nothing_shows() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Bare>());
    open_listed(&mut app, 0);
    app.wait_for("id:wallet-card-empty").unwrap();
    app.press("id:positions-settings >> id:positions-wallet-1")
        .unwrap();
    app.wait_until("the error", WAIT, |screen| {
        screen.shows(
            "Could not load positions: Hyperliquid's request limit for this connection was \
             reached; requests resume within a minute",
        ) && screen.shows(LIMITED)
    })
    .unwrap();
    // What is not known is a dash, not zero, and not "nothing open".
    assert!(
        app.screen()
            .matches(&format!("id:wallet-card-value >> text:{NONE}"))
            .unwrap()
    );
    assert!(!app.screen().matches("id:wallet-card-empty").unwrap());
}

#[test]
fn the_card_puts_its_wallet_in_groups_and_takes_it_out() {
    let groups = json!({ "groups": [
        { "name": "Desk", "addresses": [{ "address": USER, "venues": ["lighterxyz"] }] },
    ] });
    let (mut app, storage) = start_storing(
        nsh_testing::windowed_root::<Two>(),
        [(GROUPS.to_owned(), groups.to_string())],
    );
    let now = || -> Value { serde_json::from_str(&storage.entries()[GROUPS]).unwrap() };
    open_listed(&mut app, 0);
    app.press("id:wallet-card-group").unwrap();
    app.wait_for("id:wallet-card-group-0").unwrap();
    // The same address on another exchange is there already: both, then.
    app.press("id:wallet-card-group-0").unwrap();
    app.settle();
    assert_eq!(
        now()["groups"][0]["addresses"],
        json!([{ "address": USER, "venues": ["lighterxyz", "hyperliquid"] }])
    );
    app.press("id:wallet-card-group-0").unwrap();
    app.settle();
    assert_eq!(now(), groups);

    // A group made here has the wallet in it.
    app.type_text("id:wallet-card-group-name", "Whales\n")
        .unwrap();
    app.wait_for("id:wallet-card-group-1").unwrap();
    assert_eq!(
        now()["groups"][1],
        json!({ "name": "Whales", "addresses": [
            { "address": USER, "venues": ["hyperliquid"] },
        ] })
    );
    // Escape closes the menu, then the card.
    app.press_key("Escape").unwrap();
    app.wait_for_gone("id:wallet-card-groups", WAIT).unwrap();
    assert!(app.screen().matches(CARD).unwrap());
    app.press_key("Escape").unwrap();
    app.wait_for_gone(CARD, WAIT).unwrap();
}

#[test]
fn positions_are_listed_by_worth_with_a_dash_for_what_is_not_reported() {
    let held = |instrument: &str, value: Option<f64>| Position {
        instrument: instrument.to_owned(),
        direction: Direction::Long,
        size: 1.0,
        entry_price: None,
        mark_price: None,
        value,
        unrealized_pnl: None,
        return_on_equity: None,
        liquidation_price: None,
        margin_used: None,
        leverage: value.map(|_| Leverage {
            value: 20.0,
            mode: MarginMode::Cross,
        }),
    };
    let lines = lines_of(&MarginAccount {
        positions: vec![
            held("UNKNOWN", None),
            held("SMALL", Some(5.0)),
            held("LARGE", Some(50.0)),
        ],
        ..MarginAccount::default()
    });
    let named: Vec<&str> = lines.iter().map(|line| line.instrument.as_str()).collect();
    assert_eq!(named, ["LARGE", "SMALL", "UNKNOWN"]);
    assert_eq!((&*lines[0].leverage, &*lines[0].value), ("20x", "$50.00"));
    let unknown = &lines[2];
    assert_eq!(
        (&*unknown.leverage, &*unknown.value, &*unknown.pnl),
        ("", NONE, NONE)
    );
    assert_eq!(unknown.tone, None);
}

/// A Positions of one wallet, which has sub-accounts and an agent.
#[component]
fn Master() -> impl IntoElement {
    let one = accounts(&[on("hyperliquid", MASTER)]);
    workspace_of(WidgetKind::Positions, Some(one))
}

#[test]
fn naming_a_wallet_changes_an_open_positions_at_once() {
    let (mut app, _storage) = start_storing(nsh_testing::windowed_root::<Master>(), []);
    // Until the user names it, it is called what it calls itself.
    app.wait_for("id:positions-account >> text:Maker").unwrap();
    open_listed(&mut app, 0);
    app.type_text(NAME, "Desk whale").unwrap();
    app.wait_for("id:positions-account >> text:Desk whale")
        .unwrap();
    app.wait_for("label:Change account: Hyperliquid Desk whale")
        .unwrap();
    // Its line in the settings, which opened the card, is it too.
    app.wait_for("id:positions-wallet-0 >> text:Desk whale")
        .unwrap();
    app.clear(NAME).unwrap();
    app.wait_for("id:positions-account >> text:Maker").unwrap();
}

#[test]
fn the_card_lists_the_linked_accounts_and_moves_to_them() {
    let (mut app, storage) = start_storing(nsh_testing::windowed_root::<Master>(), []);
    open_listed(&mut app, 0);
    app.wait_for("id:wallet-card-links").unwrap();
    let line = |at: usize, reads: &str| format!("id:wallet-card-link-{at} >> text:{reads}");
    for (at, reads) in [
        (0, "Sub-account"),
        (0, "test"),
        (0, "$0.00"),
        (1, "sub1"),
        (1, "$16,562.94"),
        (2, "Agent"),
        (2, "spot1"),
    ] {
        assert!(app.screen().matches(&line(at, reads)).unwrap(), "{reads}");
    }

    // All that hold something are followed together, the agent not.
    app.press("id:wallet-card-group-all").unwrap();
    app.type_text("id:wallet-card-group-name", "Maker").unwrap();
    app.press("id:wallet-card-group-add").unwrap();
    app.wait_until("the group", WAIT, |_| {
        storage.entries().contains_key(GROUPS)
    })
    .unwrap();
    let kept = storage.entries()[GROUPS].clone();
    assert!(kept.contains(MASTER) && kept.contains(MASTER_SUB), "{kept}");
    assert!(!kept.contains(MASTER_AGENT), "{kept}");
    app.press_key("Escape").unwrap();

    // Either way, a press moves the card along the link.
    for (at, address) in [(1, MASTER_SUB), (2, MASTER_AGENT)] {
        app.press(&format!("id:wallet-card-link-{at}")).unwrap();
        app.wait_for(&format!("{CARD} >> text:{address}")).unwrap();
        app.wait_for(&line(0, "Master")).unwrap();
        app.press("id:wallet-card-link-0").unwrap();
        app.wait_for(&format!("{CARD} >> text:{MASTER}")).unwrap();
        app.wait_for(&line(1, "sub1")).unwrap();
    }
}

#[test]
fn links_are_asked_for_by_the_open_card_where_there_are_any() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Two>());
    app.wait_for("id:positions").unwrap();
    open_listed(&mut app, 0);
    app.wait_for("No linked accounts").unwrap();
    for kind in ["subAccounts", "extraAgents", "userRole"] {
        assert_eq!(count(&asked(&network), kind, USER), 1, "{kind}");
    }
    // An address on Lighter is all of its owner's accounts.
    app.press("id:positions-settings >> id:positions-wallet-1")
        .unwrap();
    app.wait_until("the other wallet", WAIT, |screen| screen.shows(TRADER))
        .unwrap();
    assert!(
        !app.screen()
            .matches(&format!("{CARD} >> text:Linked"))
            .unwrap()
    );
}
