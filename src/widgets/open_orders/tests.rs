//! The Open Orders over a stand-in wallet and a stubbed Hyperliquid that
//! keeps a book of what rests (the bench every trading widget's tests
//! share, [`trade_bench`]): its settings, what its rows and its words make
//! of made-up orders, and, headless, the way from no wallet through
//! enabling to orders listed, followed live and cancelled, one by one and
//! all at once; then the same table over Paper, an exchange that is none.
//!
//! No order here is real: Hyperliquid's HTTP is the stub network, its
//! socket a scripted one, and Paper keeps its book in memory.

use std::{
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use nsh_core::{prelude::*, time::Clock};
use nsh_testing::{Headless, StubNetwork, WAIT};
use serde_json::{Value, json};

use super::{
    session::{
        Part, Row, Stand, builders_line, cleared, followed_line, named, rows_of, stand_line,
        standing_line,
    },
    settings::OpenOrdersSettings,
};
use crate::{
    data::{
        DataServices, Portfolio,
        portfolio::{Account, Direction, MarginAccount, Position, Unavailable},
        trading::{Exits, OpenOrder, OrderKind, OrderRequest, Side, TimeInForce, paper},
    },
    widgets::{
        WidgetKind,
        common::{
            access::{Said, Voice},
            accounts::{
                AccountSettings, Mark, NONE, Standing,
                testing::{self, SOLANA, USER},
            },
            trade_bench::{self, ACCOUNT, Bench, Exchange, Mishap, acted, sent, start_on},
        },
    },
};

const ENABLE: &str = "label:Enable trading on Hyperliquid";
const ALL: &str = "id:open-orders-cancel-all";
const KEEP: &str = "id:open-orders-keep";
/// An account that is not the stand-in wallet's.
const DESK: &str = "0x00000000000000000000000000000000000000de";

#[test]
fn settings_save_what_differs_and_read_leniently() {
    // Defaults save nothing: cancelling every order is asked for again.
    let defaults = OpenOrdersSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert!(defaults.confirm());

    // Turned off, it is saved; turned on again, left out.
    let unasked = defaults.clone().with_confirm(false);
    let saved = json!({ "confirmCancelAll": false });
    assert_eq!(serde_json::to_value(&unasked).unwrap(), saved);
    assert_eq!(OpenOrdersSettings::from(saved), unasked);
    assert!(!unasked.confirm());
    assert_eq!(unasked.with_confirm(true), defaults);

    // Accounts followed, and the wallet's own orders left out.
    let followed = json!({ "account": { "venue": "hyperliquid", "address": DESK },
                           "showWallet": false });
    let read = OpenOrdersSettings::from(followed.clone());
    assert_eq!((read.accounts().len(), read.wallet()), (1, false));
    assert!(read.confirm());
    assert_eq!(serde_json::to_value(&read).unwrap(), followed);
    let shown = read.with_wallet(true).with_accounts([]);
    assert_eq!(shown, defaults);

    // Anything else reads as the default.
    for damaged in [
        json!(null),
        json!([]),
        json!("no"),
        json!({ "confirmCancelAll": true }),
        json!({ "confirmCancelAll": "false" }),
        json!({ "confirmCancelAll": 0 }),
        json!({ "confirmOrders": false }),
        json!({ "showWallet": "no", "account": DESK }),
    ] {
        assert_eq!(
            OpenOrdersSettings::from(damaged.clone()),
            defaults,
            "{damaged}"
        );
    }
}

/// A limit order to buy 0.01 BTC at 60,000, numbered `id`.
fn order(id: &str) -> OpenOrder {
    OpenOrder {
        id: id.to_owned(),
        instrument: "BTC".to_owned(),
        side: Side::Buy,
        price: Some(60_000.0),
        size: Some(0.01),
        reduce_only: false,
        kind: "Limit".to_owned(),
        trigger_price: None,
        exits: Exits::default(),
        whole_position: false,
    }
}

fn account(venue: &str) -> Account {
    Account {
        venue: venue.to_owned(),
        address: ACCOUNT.to_owned(),
    }
}

#[test]
fn rows_say_each_order_as_its_cells_read() {
    let limit = order("1");
    let reducing = OpenOrder {
        id: "2".to_owned(),
        side: Side::Sell,
        reduce_only: true,
        ..limit.clone()
    };
    let guarded = OpenOrder {
        id: "3".to_owned(),
        exits: Exits {
            take_profit: Some(65_000.0),
            stop_loss: None,
        },
        ..limit.clone()
    };
    // The exit of a whole position: it waits for a price, what it may trade
    // at past it is only a bound, and it has no size of its own.
    let stop = OpenOrder {
        id: "4".to_owned(),
        side: Side::Sell,
        price: Some(52_200.0),
        size: Some(0.0),
        reduce_only: true,
        kind: "Stop Market".to_owned(),
        trigger_price: Some(58_000.0),
        whole_position: true,
        ..limit.clone()
    };
    // One the exchange says next to nothing of.
    let bare = OpenOrder {
        id: "5".to_owned(),
        price: None,
        size: None,
        kind: "Market".to_owned(),
        ..limit.clone()
    };
    let (orders, whose) = (
        [limit, reducing, guarded, stop, bare],
        account("hyperliquid"),
    );
    let rows = rows_of(&[Part {
        mark: None,
        whose: whose.short_address(),
        account: &whose,
        own: true,
        cancels: true,
        orders: orders.iter().collect(),
        held: Vec::new(),
        names: None,
    }]);

    // In the exchange's order, each told apart by its order's id.
    let keys: Vec<&str> = rows.iter().map(|row| &*row.key).collect();
    assert_eq!(keys, ["1", "2", "3", "4", "5"]);
    assert!(rows.iter().all(|row| row.account == whose));
    let cells = |row: &Row| {
        [
            row.kind.clone(),
            row.price.clone(),
            row.size.clone(),
            row.trigger.clone(),
            row.exits.clone(),
            row.line.clone(),
        ]
    };
    let none = format!("{NONE} / {NONE}");
    assert_eq!(
        cells(&rows[0]),
        [
            "Limit",
            "60000.0",
            "0.01",
            NONE,
            &none,
            "Buy 0.01 BTC at 60000.0"
        ]
    );
    assert_eq!((rows[0].side, rows[0].waits), (Side::Buy, false));
    // One that only reduces says so, unless it waits to close a position.
    assert_eq!(rows[1].kind, "Limit, reduce only");
    assert_eq!(rows[1].line, "Sell 0.01 BTC at 60000.0");
    assert_eq!(rows[1].side, Side::Sell);
    // The exits placed with one, a dash for the one it has none of.
    assert_eq!(rows[2].exits, format!("65000.0 / {NONE}"));
    assert_eq!(
        cells(&rows[3]),
        [
            "Stop Market",
            "52200.0",
            "Position",
            "58000.0",
            &none,
            "Sell BTC position at 58000.0"
        ]
    );
    assert!(rows[3].waits);
    assert_eq!(
        cells(&rows[4]),
        ["Market", NONE, NONE, NONE, &none, "Buy ? BTC at ?"]
    );
    // An order in words is what its row is cancelled by.
    assert_eq!(named(&orders[0], "BTC"), rows[0].line);
    assert!(rows_of(&[]).is_empty());
}

#[test]
fn several_exchanges_orders_are_one_table_each_marked_with_its_exchange() {
    let portfolio = Portfolio::new([]);
    let (first, second) = (account("hyperliquid"), account("lighterxyz"));
    fn part<'a>(portfolio: &Portfolio, account: &'a Account, orders: &'a [OpenOrder]) -> Part<'a> {
        Part {
            mark: Some(Mark::of(portfolio, account)),
            whose: account.short_address(),
            account,
            own: true,
            cancels: true,
            orders: orders.iter().collect(),
            held: Vec::new(),
            names: None,
        }
    }
    // Two exchanges number their orders as they please: the same id twice.
    let (ours, theirs) = ([order("7"), order("8")], [order("7")]);
    let rows = rows_of(&[
        part(&portfolio, &first, &ours),
        part(&portfolio, &second, &theirs),
    ]);
    // An exchange after another, each one's orders in its own order.
    let listed: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.mark.as_ref().unwrap().unnamed(), row.id.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Hyperliquid 0x1479…9325", "7"),
            ("Hyperliquid 0x1479…9325", "8"),
            ("Lighter 0x1479…9325", "7"),
        ]
    );
    assert_eq!(rows[2].account, second);
    // Every row is told apart.
    for (at, row) in rows.iter().enumerate() {
        assert!(rows[at + 1..].iter().all(|other| other.key != row.key));
    }
}

#[test]
fn what_is_said_of_exchanges_reports_and_cancels() {
    // An exchange's cell, and its tooltip.
    let stands = [
        (Stand::Off, "off"),
        (Stand::Checking, "…"),
        (Stand::Approving, "…"),
        (Stand::Loading, "…"),
        (Stand::Listed(0), "0"),
        (Stand::Listed(12), "12"),
    ];
    for (stand, figure) in &stands {
        assert_eq!(stand.figure(), *figure, "{stand:?}");
    }
    assert_eq!(
        stand_line("Lighter", &Stand::Off, false),
        "Lighter: trading is off, so its orders are not listed. Press your address in the top \
         bar, then Enable."
    );
    assert_eq!(
        stand_line("Hyperliquid", &Stand::Listed(1), false),
        "Hyperliquid: 1 order open."
    );
    assert_eq!(
        stand_line("Hyperliquid", &Stand::Listed(3), true),
        "Hyperliquid: 3 orders open, except on builder markets."
    );

    // The orders' reports: nothing while all is well, loading in plain
    // words, anything missing as a warning.
    assert_eq!(standing_line(&Standing::Ready), None);
    assert_eq!(standing_line(&Standing::Unset), None);
    assert_eq!(
        standing_line(&Standing::Loading),
        Some((Voice::Plain, "Loading open orders…".to_owned()))
    );
    let arriving = Standing::Arriving {
        arrived: 1,
        total: 2,
    };
    assert_eq!(
        standing_line(&arriving),
        Some((
            Voice::Plain,
            "Loading open orders… 1 of 2 exchanges shown.".to_owned()
        ))
    );
    let warned = [
        (
            Standing::Failed("offline".to_owned()),
            "Could not load the open orders: offline",
        ),
        (
            Standing::Stale("slow".to_owned()),
            "The open orders are not up to date: slow",
        ),
        (
            Standing::Partial("Lighter 0x1479…9325: offline".to_owned()),
            "Not every exchange's orders are shown. Lighter 0x1479…9325: offline",
        ),
        (
            Standing::Unavailable(Unavailable::NotReported),
            "This exchange does not report open orders.",
        ),
    ];
    for (standing, text) in warned {
        let said = standing_line(&standing);
        assert_eq!(said, Some((Voice::Waiting, text.to_owned())));
    }

    // Every order cancelled; some; none.
    let said = |text: &str, voice| Said {
        text: text.to_owned(),
        voice,
    };
    assert_eq!(
        cleared(3, 3, None, None),
        said("Cancelled 3 orders.", Voice::Passed)
    );
    assert_eq!(
        cleared(1, 1, None, None),
        said("Cancelled 1 order.", Voice::Passed)
    );
    let why = || Some("Buy 0.01 BTC at 60000.0: Already filled.".to_owned());
    assert_eq!(
        cleared(2, 3, why(), None),
        said(
            "Cancelled 2 of 3 orders. Not cancelled: Buy 0.01 BTC at 60000.0: Already filled.",
            Voice::Failed
        )
    );
    assert_eq!(
        cleared(0, 1, why(), None),
        said(
            "No order cancelled. Buy 0.01 BTC at 60000.0: Already filled.",
            Voice::Failed
        )
    );
    // Orders no answer came about are neither.
    let lost = |count| Some((count, "connection reset".to_owned()));
    assert_eq!(
        cleared(0, 1, None, lost(1)),
        said(
            "No answer for 1 order (connection reset), which may still be open.",
            Voice::Failed
        )
    );
    assert_eq!(
        cleared(2, 5, why(), lost(2)),
        said(
            "Cancelled 2 of 5 orders. No answer for 2 orders (connection reset), which may \
             still be open. Not cancelled: Buy 0.01 BTC at 60000.0: Already filled.",
            Voice::Failed
        )
    );
}

/// A workspace of one Open Orders widget over the stand-in wallet and the
/// stubbed Hyperliquid that keeps a book.
#[component]
fn Listed() -> impl IntoElement {
    trade_bench::workspace(WidgetKind::OpenOrders, None)
}

/// The same, with cancelling every order not asked for again.
#[component]
fn Unasked() -> impl IntoElement {
    let saved = json!({ "confirmCancelAll": false });
    trade_bench::workspace(WidgetKind::OpenOrders, Some(saved))
}

/// Connects the stand-in wallet and enables Hyperliquid for its account,
/// from the widget itself.
fn enable(app: &mut Headless) {
    app.wait_for("id:open-orders-ask").unwrap();
    app.press("Connect wallet").unwrap();
    app.wait_for(ENABLE).unwrap();
    app.press(ENABLE).unwrap();
    app.wait_for("id:open-orders-bar").unwrap();
}

/// How many requests of `kind` the app has made of the stubbed Hyperliquid
/// about its own exchange.
fn asked(network: &StubNetwork, kind: &str) -> usize {
    sent(network, "info")
        .iter()
        .filter(|body| body["type"] == kind && body["dex"].is_null())
        .count()
}

/// Waits for `done`, which is about something that shows nowhere on screen
/// (what the app sent its exchange): the app runs on, on its own thread,
/// while the test looks again.
fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether the view `id` shows `text`.
fn says(app: &Headless, id: &str, text: &str) -> bool {
    let selector = format!("id:{id} >> text:{text}");
    app.screen().matches(&selector).unwrap()
}

/// Waits for the view `id` to show `text`.
fn comes_to_say(app: &mut Headless, id: &str, text: &str) {
    app.wait_for(&format!("id:{id} >> text:{text}")).unwrap();
}

/// The row of the order `id` on Hyperliquid.
fn row(id: u64) -> String {
    format!("id:open-orders-order-hyperliquid-{id}")
}

/// The cell that cancels the order `id` on Hyperliquid.
fn cancels(id: u64) -> String {
    format!("id:open-orders-cancel-hyperliquid-{id}")
}

/// The ids of the orders the app asked Hyperliquid to cancel so far, in
/// order.
fn cancelled(network: &StubNetwork) -> Vec<Value> {
    acted(network)
        .iter()
        .filter(|action| action["type"] == "cancel")
        .flat_map(|action| action["cancels"].as_array().unwrap())
        .map(|cancel| cancel["o"].clone())
        .collect()
}

/// How many orders each cancel the app sent Hyperliquid held, in order.
fn batches(network: &StubNetwork) -> Vec<usize> {
    let acted = acted(network);
    let cancels = acted.iter().filter(|action| action["type"] == "cancel");
    cancels
        .map(|action| action["cancels"].as_array().unwrap().len())
        .collect()
}

/// Where layout put the view whose test id is `id` (the first, of several).
fn placed(app: &Headless, id: &str) -> Bounds<Points> {
    let nodes = app.screen().layout_nodes().into_iter();
    nodes
        .filter(|node| node.test_id.as_deref() == Some(id))
        .map(|node| node.bounds)
        .next()
        .unwrap_or_else(|| panic!("{id} is not on screen"))
}

#[test]
fn the_wallets_orders_are_listed_followed_and_cancelled() {
    let exchange = Exchange::new();
    exchange.rest(7001, "BTC", "B", "60000.0", "0.01");
    exchange.rest(7002, "ETH", "A", "2000.0", "0.5");
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = start_on(
        nsh_testing::windowed_root::<Listed>(),
        1280.0,
        &exchange,
        BTreeMap::new(),
        Clock::system(),
    );

    // No wallet: the widget offers to connect one, shows no table, and asks
    // Hyperliquid nothing.
    app.wait_for("id:open-orders-ask").unwrap();
    assert!(app.shows("Connect wallet"));
    assert!(!app.screen().matches("id:open-orders-bar").unwrap());
    assert!(sent(&network, "info").is_empty());

    // Connected: each exchange is still to be enabled for the account, and
    // none of its orders is asked for before.
    app.press("Connect wallet").unwrap();
    app.wait_for(ENABLE).unwrap();
    assert!(
        app.screen()
            .matches("label:Enable trading on Lighter")
            .unwrap()
    );
    assert!(!app.screen().matches("id:open-orders-bar").unwrap());
    assert_eq!(asked(&network, "frontendOpenOrders"), 0);

    // Enabled: the piece gives way to the bar and the table, the newest
    // order first.
    app.press(ENABLE).unwrap();
    app.wait_for(&row(7001)).unwrap();
    assert!(!app.screen().matches("id:open-orders-ask").unwrap());
    let top = |app: &Headless, id: u64| {
        let cell = placed(app, &format!("open-orders-order-hyperliquid-{id}"));
        cell.origin.y.0
    };
    assert!(top(&app, 7002) < top(&app, 7001));
    for title in [
        "MARKET", "SIDE", "TYPE", "PRICE", "SIZE", "TRIGGER", "TP / SL",
    ] {
        assert!(app.screen().texts().contains(&title), "{title}");
    }
    for cell in [
        "BTC", "ETH", "BUY", "SELL", "Limit", "60000.0", "2000.00", "0.01", "0.5",
    ] {
        assert!(says(&app, "open-orders-table", cell), "{cell}");
    }
    assert!(
        app.screen()
            .matches("label:Cancel Sell 0.5 ETH at 2000.00")
            .unwrap()
    );
    // The bar says where each exchange stands.
    comes_to_say(&mut app, "open-orders-venue-hyperliquid", "2");
    assert!(says(&app, "open-orders-venue-lighterxyz", "off"));
    assert!(says(&app, "open-orders-cancel-all", "Cancel all"));
    assert!(!app.screen().matches(KEEP).unwrap());

    // The account is followed live: an order placed elsewhere and the exit
    // of a position show as the exchange says them, with no request made.
    eventually("the account's orders being followed", || {
        let followed = |topic: &Value| topic["type"] == "openOrders" && topic["user"] == ACCOUNT;
        exchange.subscribed().iter().any(followed)
    });
    let polls = asked(&network, "frontendOpenOrders");
    exchange.rest(7003, "BTC", "A", "65000.0", "0.02");
    app.wait_for(&row(7003)).unwrap();
    exchange.exit(7004, "BTC", "A", "58000.0", false);
    app.wait_for(&row(7004)).unwrap();
    for cell in ["Stop Market", "Position", "58000.0", "65000.0", "0.02"] {
        assert!(says(&app, "open-orders-table", cell), "{cell}");
    }
    assert!(
        app.screen()
            .matches("label:Cancel Sell BTC position at 58000.0")
            .unwrap()
    );
    comes_to_say(&mut app, "open-orders-venue-hyperliquid", "4");
    assert_eq!(asked(&network, "frontendOpenOrders"), polls);
    assert!(acted(&network).is_empty());

    // × cancels its row's order: the action as Hyperliquid reads it, the
    // row gone, and what came of it said over the table.
    app.press(&cancels(7001)).unwrap();
    app.wait_for("Cancelled: Buy 0.01 BTC at 60000.0.").unwrap();
    app.wait_for_gone(&row(7001), WAIT).unwrap();
    assert_eq!(
        acted(&network),
        [json!({ "type": "cancel", "cancels": [{ "a": 0, "o": 7001 }] })]
    );
    // What was said is taken away with ×.
    app.press("id:open-orders-said-dismiss").unwrap();
    app.wait_for_gone("id:open-orders-said", WAIT).unwrap();

    // An order that is gone by the time it is cancelled (the exchange has
    // not said so yet): its refusal is said in the exchange's words.
    exchange
        .book
        .lock()
        .unwrap()
        .resting
        .retain(|order| order["oid"] != 7002);
    app.press(&cancels(7002)).unwrap();
    app.wait_until("the exchange's refusal", WAIT, |screen| {
        let refused = |text: &&str| text.starts_with("Not cancelled: ") && text.contains("filled");
        screen.texts().iter().any(refused)
    })
    .unwrap();
    assert_eq!(cancelled(&network), [json!(7001), json!(7002)]);
    exchange.push_orders();
    app.wait_for_gone(&row(7002), WAIT).unwrap();

    // Cancel all asks again in place, with how many: nothing is sent by the
    // first press, and × lets the question go.
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 2 orders?");
    app.wait_for(KEEP).unwrap();
    app.wait_for_gone("id:open-orders-said", WAIT).unwrap();
    app.press(KEEP).unwrap();
    app.wait_for_gone(KEEP, WAIT).unwrap();
    assert!(says(&app, "open-orders-cancel-all", "Cancel all"));
    assert_eq!(cancelled(&network).len(), 2);

    // The question is about the orders as they stood: one more lets it go.
    app.press(ALL).unwrap();
    app.wait_for(KEEP).unwrap();
    exchange.rest(7005, "ETH", "B", "1800.0", "1");
    app.wait_for(&row(7005)).unwrap();
    app.wait_for_gone(KEEP, WAIT).unwrap();
    assert!(says(&app, "open-orders-cancel-all", "Cancel all"));
    assert_eq!(cancelled(&network).len(), 2);

    // The second press cancels them, in the table's order and by one
    // action, and the table says there is none left.
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 3 orders?");
    app.press(ALL).unwrap();
    app.wait_for("Cancelled 3 orders.").unwrap();
    app.wait_for("No open orders").unwrap();
    assert_eq!(
        cancelled(&network)[2..],
        [json!(7005), json!(7004), json!(7003)]
    );
    assert_eq!(batches(&network), [1, 1, 3]);
    assert!(says(&app, "open-orders-cancel-all", "Cancel all"));
    comes_to_say(&mut app, "open-orders-venue-hyperliquid", "0");

    // Another account in the wallet: the orders listed were the first
    // one's, the question about them is let go, and nothing is cancelled.
    exchange.rest(7006, "BTC", "B", "59000.0", "0.01");
    app.wait_for(&row(7006)).unwrap();
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 1 order?");
    app.press("the wallet changes account").unwrap();
    app.wait_for("id:open-orders-ask").unwrap();
    assert!(!app.screen().matches("id:open-orders-bar").unwrap());
    assert!(!app.screen().matches(&row(7006)).unwrap());
    assert_eq!(cancelled(&network).len(), 5);
}

#[test]
fn cancelling_every_order_is_not_asked_again_when_the_settings_say_so() {
    let exchange = Exchange::new();
    exchange.rest(7001, "BTC", "B", "60000.0", "0.01");
    exchange.rest(7002, "ETH", "A", "2000.0", "0.5");
    let Bench {
        mut app, network, ..
    } = start_on(
        nsh_testing::windowed_root::<Unasked>(),
        1280.0,
        &exchange,
        BTreeMap::new(),
        Clock::system(),
    );
    enable(&mut app);
    app.wait_for(&row(7001)).unwrap();

    // One press cancels them all.
    app.press(ALL).unwrap();
    app.wait_for("Cancelled 2 orders.").unwrap();
    app.wait_for("No open orders").unwrap();
    assert_eq!(cancelled(&network), [json!(7002), json!(7001)]);

    // Its settings: the one check, which the cell follows at once.
    exchange.rest(7003, "BTC", "A", "65000.0", "0.02");
    app.wait_for(&row(7003)).unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:open-orders-settings").unwrap();
    assert!(app.shows("Confirm Cancel All"));
    app.press("id:open-orders-confirm").unwrap();
    app.press("label:Close Open Orders settings").unwrap();
    app.wait_for_gone("id:open-orders-settings", WAIT).unwrap();
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 1 order?");
    assert_eq!(cancelled(&network).len(), 2);
}

/// The widget over an exchange `orders` of whose orders rest, numbered from
/// 1, with their cancels going wrong as `mishaps` say, on a clock that
/// moves only as the test waits; one press cancels them all.
fn listing(orders: u64, mishaps: impl IntoIterator<Item = Option<Mishap>>) -> Bench {
    let exchange = Exchange::new();
    for id in 1..=orders {
        exchange.rest(id, "BTC", "B", "60000.0", "0.01");
    }
    exchange.book.lock().unwrap().mishaps.extend(mishaps);
    let mut bench = start_on(
        nsh_testing::windowed_root::<Unasked>(),
        1280.0,
        &exchange,
        BTreeMap::new(),
        Clock::manual(SystemTime::now()),
    );
    enable(&mut bench.app);
    bench.app.wait_for(&row(orders)).unwrap();
    bench
}

/// Waits for what cancelling every order came to, which starts with
/// `start`: long enough for a request limit's minute to pass.
fn comes_to(app: &mut Headless, start: &str) -> String {
    let found = |screen: &nsh_testing::Screen| {
        let texts = screen.texts().into_iter();
        let mut said = texts.filter(|text| text.starts_with(start));
        said.next().map(str::to_owned)
    };
    app.wait_until(start, Duration::from_secs(150), |screen| {
        found(screen).is_some()
    })
    .unwrap();
    found(app.screen()).unwrap()
}

/// The ids from `newest` down to 1: a table's order.
fn down_from(newest: u64) -> Vec<Value> {
    (1..=newest).rev().map(|id| json!(id)).collect()
}

#[test]
fn many_orders_are_cancelled_a_hundred_at_a_time_and_none_placed_since() {
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = listing(250, [Some(Mishap::Slow(Duration::from_secs(5)))]);
    let polls = asked(&network, "frontendOpenOrders");
    app.press(ALL).unwrap();
    eventually("the first cancels", || batches(&network).len() == 1);
    // While the first are answered, another order comes to rest, and is
    // listed.
    exchange.rest(251, "BTC", "B", "59000.0", "0.01");
    app.wait_for(&row(251)).unwrap();
    assert_eq!(batches(&network), [100]);

    comes_to(&mut app, "Cancelled 250 orders.");
    assert_eq!(batches(&network), [100, 100, 50]);
    assert_eq!(cancelled(&network), down_from(250));
    app.wait_for_gone(&row(1), WAIT).unwrap();
    assert!(app.screen().matches(&row(251)).unwrap());
    // What it changed is asked for once.
    eventually("the orders being asked for", || {
        asked(&network, "frontendOpenOrders") > polls
    });
    app.settle();
    assert_eq!(asked(&network, "frontendOpenOrders"), polls + 1);
}

#[test]
fn an_order_gone_meanwhile_is_told_and_keeps_none_of_the_rest() {
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = listing(3, []);
    // Filled, which the exchange has not said yet.
    let mut book = exchange.book.lock().unwrap();
    book.resting.retain(|order| order["oid"] != 2);
    drop(book);
    app.press(ALL).unwrap();
    comes_to(
        &mut app,
        "Cancelled 2 of 3 orders. Not cancelled: Buy 0.01 BTC at 60000.0: Order was never placed",
    );
    assert_eq!(batches(&network), [3]);
    assert!(exchange.book.lock().unwrap().resting.is_empty());
}

#[test]
fn cancels_whose_answer_is_lost_are_told_as_unknown_and_not_sent_again() {
    let Bench {
        mut app, network, ..
    } = listing(250, [None, Some(Mishap::Lost)]);
    app.press(ALL).unwrap();
    let said = comes_to(
        &mut app,
        "Cancelled 150 of 250 orders. No answer for 100 orders (",
    );
    assert!(said.ends_with("), which may still be open."), "{said}");
    // The rest went on, and every order was sent once.
    assert_eq!(batches(&network), [100, 100, 50]);
    assert_eq!(cancelled(&network), down_from(250));
    // What became of them is read from the exchange: it had taken them.
    app.wait_for("No open orders").unwrap();
}

#[test]
fn cancels_over_the_request_limit_are_told_and_keep_none_of_the_rest() {
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = listing(250, [None, Some(Mishap::Limited)]);
    app.press(ALL).unwrap();
    comes_to(
        &mut app,
        "Cancelled 150 of 250 orders. Not cancelled: Buy 0.01 BTC at 60000.0: Hyperliquid \
         refused it",
    );
    assert_eq!(cancelled(&network), down_from(250));
    let left = exchange.book.lock().unwrap().resting.len();
    assert_eq!(left, 100);
}

#[test]
fn another_account_in_the_wallet_stops_the_cancels_not_sent_yet() {
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = listing(250, [Some(Mishap::Slow(Duration::from_secs(10)))]);
    app.press(ALL).unwrap();
    eventually("the first cancels", || batches(&network).len() == 1);
    app.press("the wallet changes account").unwrap();
    app.wait_for("id:open-orders-ask").unwrap();
    app.run_for(Duration::from_secs(120)).unwrap();
    assert_eq!(batches(&network), [100]);
    assert_eq!(exchange.book.lock().unwrap().resting.len(), 150);
}

#[test]
fn a_long_table_shows_on_a_desktop_and_cancels_the_order_pressed() {
    let exchange = Exchange::new();
    for id in 1..=300 {
        exchange.rest(id, "BTC", "B", "60000.0", "0.01");
    }
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = start_on(
        nsh_testing::windowed_root::<Listed>(),
        1280.0,
        &exchange,
        BTreeMap::new(),
        Clock::system(),
    );
    // As a desktop runs it: a scroll view makes what it holds as it comes
    // near.
    app.engine().control().set_content_culling(true);
    enable(&mut app);
    app.wait_for(&row(300)).unwrap();
    assert!(says(&app, "open-orders-table", "60000.0"));
    // The rows of the orders in view, and no more than those near them.
    assert!(!app.screen().matches(&row(1)).unwrap());

    // Down the list, an order arrives over it and another is filled: each
    // row's control goes on cancelling its own order.
    let table = "id:open-orders-table";
    app.wheel(table, point(px(0.0), px(31.0 * 100.0))).unwrap();
    app.wait_for(&row(195)).unwrap();
    let was = placed(&app, "open-orders-order-hyperliquid-195").origin.y;
    exchange.rest(301, "BTC", "B", "59000.0", "0.01");
    comes_to_say(&mut app, "open-orders-venue-hyperliquid", "301");
    app.settle();
    let is = placed(&app, "open-orders-order-hyperliquid-195").origin.y;
    assert_eq!(is, was);
    exchange.fill(300);
    comes_to_say(&mut app, "open-orders-venue-hyperliquid", "300");
    app.press(&cancels(195)).unwrap();
    app.wait_for_gone(&row(195), WAIT).unwrap();
    assert_eq!(cancelled(&network), [json!(195)]);

    // The question before all are cancelled is about all of them, in view
    // or not.
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 299 orders?");
    app.wheel(table, point(px(0.0), px(1.0e6))).unwrap();
    app.wait_for(&row(1)).unwrap();
    assert!(says(&app, "open-orders-cancel-all", "Cancel 299 orders?"));
}

#[test]
fn the_widget_is_blocks_that_meet_edge_to_edge() {
    let exchange = Exchange::new();
    exchange.rest(7001, "BTC", "B", "60000.0", "0.01");
    let run = |width: f32| {
        let bench = start_on(
            nsh_testing::windowed_root::<Listed>(),
            width,
            &exchange,
            BTreeMap::new(),
            Clock::system(),
        );
        let mut app = bench.app;
        enable(&mut app);
        app.wait_for(&row(7001)).unwrap();
        app
    };
    let left = |cell: Bounds<Points>| cell.origin.x.0;
    let right = |cell: Bounds<Points>| cell.origin.x.0 + cell.size.width.0;
    let bottom = |cell: Bounds<Points>| cell.origin.y.0 + cell.size.height.0;
    let meet = |a: f32, b: f32| (a - b).abs() < 0.5;

    let mut app = run(1280.0);
    // The bar fills the widget's width: the exchanges' cells from its left
    // edge, one against the next, and Cancel all at its right.
    let (whole, bar) = (placed(&app, "open-orders"), placed(&app, "open-orders-bar"));
    assert_eq!(bar.size.height, px(29.0));
    assert!(meet(left(bar), left(whole)) && meet(right(bar), right(whole)));
    let [first, second] = ["hyperliquid", "lighterxyz"]
        .map(|venue| placed(&app, &format!("open-orders-venue-{venue}")));
    assert!(meet(left(first), left(bar)) && meet(right(first), left(second)));
    assert!(says(&app, "open-orders-venue-hyperliquid", "Hyperliquid"));
    let all = placed(&app, "open-orders-cancel-all");
    assert!(meet(right(all), right(bar)));
    // Each cell is as high as the bar above its line.
    for cell in [first, second, all] {
        assert_eq!(cell.size.height, px(28.0));
    }

    // The table starts under the bar and fills the width; a row is 30 and
    // its line, under titles of 28 and theirs, and the cell that cancels
    // ends it.
    let table = placed(&app, "open-orders-table");
    assert!(meet(bottom(bar), table.origin.y.0));
    assert!(meet(left(table), left(whole)) && meet(right(table), right(whole)));
    let (market, cancel) = (
        placed(&app, "open-orders-order-hyperliquid-7001"),
        placed(&app, "open-orders-cancel-hyperliquid-7001"),
    );
    assert!(meet(left(market), left(table)));
    assert!(meet(market.origin.y.0, table.origin.y.0 + 29.0));
    assert_eq!(market.size.height, px(31.0));
    assert!(meet(right(cancel), right(table)));
    // The cell is 30 wide and 31 high; what is pressed is all of it inside
    // its two lines.
    assert_eq!(
        (cancel.size.width, cancel.size.height),
        (px(29.0), px(30.0))
    );
    assert!(meet(cancel.origin.y.0, market.origin.y.0));

    // Asked again: the question, then × at the bar's edge, edge to edge.
    app.press(ALL).unwrap();
    app.wait_for(KEEP).unwrap();
    let (all, keep) = (
        placed(&app, "open-orders-cancel-all"),
        placed(&app, "open-orders-keep"),
    );
    assert!(meet(right(all), left(keep)) && meet(right(keep), right(bar)));
    assert_eq!(keep.size.width, px(28.0));

    // A narrow pane leaves the exchanges' names out, and the bar still
    // fits: nothing wraps or is pushed out of it.
    let mut app = run(340.0);
    let (whole, bar) = (placed(&app, "open-orders"), placed(&app, "open-orders-bar"));
    assert!(whole.size.width.0 <= 340.0, "{whole:?}");
    assert!(!says(&app, "open-orders-venue-hyperliquid", "Hyperliquid"));
    assert!(says(&app, "open-orders-venue-hyperliquid", "1"));
    assert!(says(&app, "open-orders-venue-lighterxyz", "off"));
    app.press(ALL).unwrap();
    app.wait_for(KEEP).unwrap();
    let (second, all, keep) = (
        placed(&app, "open-orders-venue-lighterxyz"),
        placed(&app, "open-orders-cancel-all"),
        placed(&app, "open-orders-keep"),
    );
    assert_eq!(bar.size.height, px(29.0));
    assert!(right(second) <= left(all) + 0.5, "{second:?} {all:?}");
    assert!(meet(right(all), left(keep)) && meet(right(keep), right(bar)));
    assert!(meet(right(bar), right(whole)));
    // The table is wider than the pane, and scrolls sideways under it.
    let table = placed(&app, "open-orders-table");
    assert!(table.size.width.0 >= whole.size.width.0 - 0.5);
}

/// A workspace of one Open Orders widget over services that also list
/// Paper, an exchange that is none and has nothing a venue may leave out,
/// with a control under it for what no widget here does: an order comes to
/// rest on Paper (in its memory: nothing real).
#[component]
fn OnPaper() -> impl IntoElement {
    let workspace = trade_bench::workspace_with_paper(WidgetKind::OpenOrders, None);
    let trading = DataServices::get().trading;
    let rests = move || {
        let order = OrderRequest {
            instrument: "BTC-PERP".to_owned(),
            side: Side::Buy,
            size: 1.0,
            kind: OrderKind::Limit {
                price: 105.0,
                time_in_force: TimeInForce::GoodTilCancelled,
            },
            reduce_only: false,
            exits: Exits::default(),
        };
        let placing = trading.place(paper::VENUE, order);
        spawn(async move { drop(placing.await) });
    };
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .role(AccessibilityRole::Button)
                .label("an order rests on Paper")
                .on_press(rests)
                .child(text("an order rests on Paper")),
        )
        .child(view().flex_1().min_h(px(0.0)).child(workspace))
}

#[test]
fn another_exchanges_orders_are_listed_and_cancelled_through_the_same_table() {
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = start_on(
        nsh_testing::windowed_root::<OnPaper>(),
        1280.0,
        &Exchange::new(),
        BTreeMap::new(),
        Clock::system(),
    );
    const ENABLE_PAPER: &str = "label:Enable trading on Paper";

    // Trading is enabled exchange by exchange: this one alone.
    app.wait_for("id:open-orders-ask").unwrap();
    app.press("Connect wallet").unwrap();
    app.wait_for(ENABLE_PAPER).unwrap();
    app.press(ENABLE_PAPER).unwrap();
    app.wait_for("paper is Ready").unwrap();
    app.wait_for("No open orders").unwrap();
    assert!(app.shows("hyperliquid is Locked"));
    comes_to_say(&mut app, "open-orders-venue-paper", "0");
    assert!(says(&app, "open-orders-venue-hyperliquid", "off"));

    // Its orders, as it lists them.
    app.press("an order rests on Paper").unwrap();
    app.wait_for("id:open-orders-order-paper-1").unwrap();
    for cell in ["BTC-PERP", "BUY", "Limit", "105.000"] {
        assert!(says(&app, "open-orders-table", cell), "{cell}");
    }
    app.press("an order rests on Paper").unwrap();
    app.wait_for("id:open-orders-order-paper-2").unwrap();
    comes_to_say(&mut app, "open-orders-venue-paper", "2");

    // One is cancelled, then what is left.
    app.press("id:open-orders-cancel-paper-1").unwrap();
    app.wait_for("Cancelled: Buy 1 BTC-PERP at 105.000.")
        .unwrap();
    app.wait_for_gone("id:open-orders-order-paper-1", WAIT)
        .unwrap();
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 1 order?");
    app.press(ALL).unwrap();
    app.wait_for("Cancelled 1 order.").unwrap();
    app.wait_for("No open orders").unwrap();

    // None of it asked Hyperliquid anything, over either of its ways.
    assert!(sent(&network, "info").is_empty());
    assert!(sent(&network, "exchange").is_empty());
    assert!(exchange.socket.sent().is_empty());
}

#[test]
fn every_exchanges_orders_are_cancelled_each_as_its_exchange_takes_them() {
    let exchange = Exchange::new();
    for id in 7001..=7003 {
        exchange.rest(id, "BTC", "B", "60000.0", "0.01");
    }
    // Hyperliquid's answer is lost: Paper's are cancelled all the same.
    let mishaps = [Some(Mishap::Lost)];
    exchange.book.lock().unwrap().mishaps.extend(mishaps);
    let Bench {
        mut app, network, ..
    } = start_on(
        nsh_testing::windowed_root::<OnPaper>(),
        1280.0,
        &exchange,
        BTreeMap::new(),
        Clock::system(),
    );
    app.wait_for("id:open-orders-ask").unwrap();
    app.press("Connect wallet").unwrap();
    app.wait_for(ENABLE).unwrap();
    app.press("the account enables trading").unwrap();
    app.press("the account enables trading on Paper").unwrap();
    app.wait_for(&row(7001)).unwrap();
    app.wait_for("paper is Ready").unwrap();
    for id in 1..=2 {
        app.press("an order rests on Paper").unwrap();
        app.wait_for(&format!("id:open-orders-order-paper-{id}"))
            .unwrap();
    }
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 5 orders?");
    app.press(ALL).unwrap();
    comes_to(
        &mut app,
        "Cancelled 2 of 5 orders. No answer for 3 orders (",
    );
    assert_eq!(batches(&network), [3]);
    app.wait_for("No open orders").unwrap();
}

/// A row is told apart by its account and its order, never by its place.
#[test]
fn a_rows_key_is_its_order_after_its_account() {
    let portfolio = Portfolio::new([]);
    let whose = account("hyperliquid");
    let mark = Mark::of(&portfolio, &whose);
    let key = Mark::key(Some(&mark), "7");
    let orders = [order("7")];
    let rows = rows_of(&[Part {
        mark: Some(mark),
        whose: whose.short_address(),
        account: &whose,
        own: true,
        cancels: true,
        orders: orders.iter().collect(),
        held: Vec::new(),
        names: None,
    }]);
    assert_eq!(rows[0].key, key);
    assert_eq!(rows[0].key, Rc::from(format!("hyperliquid\n{ACCOUNT}\n7")));
}

#[test]
fn an_order_only_read_is_no_row_to_cancel_and_a_whole_position_says_its_size() {
    let exit = OpenOrder {
        side: Side::Sell,
        size: Some(0.0),
        reduce_only: true,
        trigger_price: Some(58_000.0),
        whole_position: true,
        ..order("7")
    };
    let held = |instrument: &str, direction, size| Position {
        instrument: instrument.to_owned(),
        direction,
        size,
        entry_price: None,
        mark_price: None,
        value: None,
        unrealized_pnl: None,
        return_on_equity: None,
        liquidation_price: None,
        margin_used: None,
        leverage: None,
    };
    let whose = account("hyperliquid");
    let row = |cancels: bool, positions: Vec<Position>| {
        let part = Part {
            mark: None,
            whose: whose.short_address(),
            account: &whose,
            own: cancels,
            cancels,
            orders: vec![&exit],
            held: vec![Rc::new(MarginAccount {
                positions,
                ..MarginAccount::default()
            })],
            names: None,
        };
        rows_of(&[part]).remove(0)
    };
    let long = held("BTC", Direction::Long, 0.25);
    let (own, read) = (row(true, vec![long.clone()]), row(false, vec![long]));
    assert_eq!((own.cancels, own.whose.as_str()), (true, "Yours"));
    assert_eq!((read.cancels, read.whose.as_str()), (false, "0x1479…9325"));
    // The same order is another row once it can be cancelled: a row's cells
    // are made once.
    assert_ne!(own.key, read.key);
    // The position's size, never the order's zero; of the position it
    // closes alone.
    assert_eq!((own.size.as_str(), read.size.as_str()), ("0.25", "0.25"));
    let others = vec![
        held("ETH", Direction::Long, 3.0),
        held("BTC", Direction::Short, 4.0),
    ];
    assert_eq!(row(false, others).size, "Position");
    assert_eq!(row(false, Vec::new()).size, "Position");

    // What is said of reports that are only read.
    let refused = Standing::Unavailable(Unavailable::NotReported);
    assert_eq!(
        followed_line(&refused, "Lighter"),
        Some((
            Voice::Waiting,
            "Lighter does not report open orders.".to_owned()
        ))
    );
    assert_eq!(builders_line(&Standing::Loading), None);
    assert!(builders_line(&Standing::Failed("offline".to_owned())).is_some());
}

/// What the settings save to follow `listed` (`venue`, `address`).
fn naming(listed: &[(&str, &str)]) -> Value {
    let accounts = listed
        .iter()
        .map(|(venue, address)| json!({ "venue": venue, "address": address }));
    json!({ "accounts": accounts.collect::<Vec<_>>() })
}

/// The widget following [`DESK`], over the stand-in wallet.
#[component]
fn Following() -> impl IntoElement {
    let saved = naming(&[("hyperliquid", DESK)]);
    trade_bench::workspace(WidgetKind::OpenOrders, Some(saved))
}

/// The same, with the wallet's own account named too, and an account on an
/// exchange that tells nobody its orders.
#[component]
fn FollowingAll() -> impl IntoElement {
    let saved = naming(&[
        ("hyperliquid", ACCOUNT),
        ("hyperliquid", DESK),
        ("lighterxyz", DESK),
    ]);
    trade_bench::workspace(WidgetKind::OpenOrders, Some(saved))
}

/// An order as Hyperliquid lists it.
fn open_order(id: u64, coin: &str, price: &str, size: &str) -> Value {
    json!({ "coin": coin, "side": "B", "limitPx": price, "sz": size, "origSz": size, "oid": id,
            "timestamp": id, "reduceOnly": false, "orderType": "Limit", "isTrigger": false,
            "triggerPx": "0.0" })
}

fn over(root: nsh_core::element::Root, width: f32, exchange: &Exchange) -> Bench {
    start_on(root, width, exchange, BTreeMap::new(), Clock::system())
}

#[test]
fn a_followed_wallets_orders_show_with_no_wallet_and_nothing_to_cancel_them_with() {
    let exchange = Exchange::new();
    let mut stop = open_order(8001, "BTC", "52200.0", "0.0");
    for (member, value) in [
        ("side", json!("A")),
        ("reduceOnly", json!(true)),
        ("isTrigger", json!(true)),
        ("triggerPx", json!("58000.0")),
        ("orderType", json!("Stop Market")),
        ("isPositionTpsl", json!(true)),
    ] {
        stop[member] = value;
    }
    exchange.hold("BTC", "0.25", "60000.0", "15250.0", "10.0");
    exchange.others(
        DESK,
        vec![stop, open_order(8002, "xyz:SILVER", "31.5", "40")],
    );
    let Bench {
        mut app, network, ..
    } = over(nsh_testing::windowed_root::<Following>(), 1280.0, &exchange);

    app.wait_for(&row(8001)).unwrap();
    assert!(app.screen().matches(&row(8002)).unwrap());
    assert!(!app.screen().matches("id:open-orders-ask").unwrap());
    for cell in ["xyz:SILVER", "0x0000…00de", "WALLET", "Stop Market"] {
        assert!(says(&app, "open-orders-table", cell), "{cell}");
    }
    // The stop is for all of the position: its size, not zero.
    comes_to_say(&mut app, "open-orders-table", "0.25");
    assert!(!says(&app, "open-orders-table", "0"));

    // Nothing here cancels: no cell in a row, none over the table.
    for id in [8001, 8002] {
        assert!(!app.screen().matches(&cancels(id)).unwrap());
    }
    for id in [ALL, KEEP] {
        assert!(!app.screen().matches(id).unwrap(), "{id}");
    }
    assert!(!says(&app, "open-orders-bar", "Hyperliquid"));
    // Whose they are, and how many: the bar's cell, which opens the
    // settings.
    assert!(says(&app, "open-orders-account", "0x0000…00de"));
    assert!(says(&app, "open-orders-account", "2"));
    app.press("id:open-orders-account").unwrap();
    app.wait_for("id:open-orders-settings").unwrap();
    assert!(app.shows("Show My Wallet"));
    // One request for all of it, and nothing sent.
    let asked: Vec<Value> = sent(&network, "info")
        .into_iter()
        .filter(|body| body["type"] == "frontendOpenOrders")
        .collect();
    assert_eq!(
        asked,
        [json!({ "type": "frontendOpenOrders", "user": DESK, "dex": "ALL_DEXS" })]
    );
    assert!(sent(&network, "exchange").is_empty());
}

#[test]
fn cancel_all_is_about_the_wallets_own_that_trading_lists_and_no_other() {
    let exchange = Exchange::new();
    exchange.rest(7001, "BTC", "B", "60000.0", "0.01");
    // The wallet's own on an exchange trading does not reach.
    exchange.rest(7002, "xyz:SILVER", "B", "30.0", "10");
    exchange.others(
        DESK,
        vec![
            open_order(8001, "BTC", "59000.0", "2"),
            open_order(8002, "ETH", "1500.0", "3"),
        ],
    );
    let Bench {
        mut app,
        network,
        exchange,
        ..
    } = over(
        nsh_testing::windowed_root::<FollowingAll>(),
        1280.0,
        &exchange,
    );

    // Before trading is enabled the wallet's account, named in the
    // settings, is read as any other.
    app.wait_for(&row(8001)).unwrap();
    app.wait_for(&row(7001)).unwrap();
    assert!(!app.screen().matches(&cancels(7001)).unwrap());
    assert!(!app.screen().matches(ALL).unwrap());
    app.wait_until("Lighter being said", WAIT, |screen| {
        let texts = screen.texts();
        let mut said = texts.iter();
        said.any(|text| text.contains("Lighter 0x0000…00de: its exchange does not report this"))
    })
    .unwrap();

    // How many there are is not claimed while one tells nothing.
    comes_to_say(&mut app, "open-orders-account", NONE);

    app.press("the wallet connects").unwrap();
    app.press("the account enables trading").unwrap();
    app.wait_for(&cancels(7001)).unwrap();
    app.wait_for(&row(7002)).unwrap();
    assert!(
        app.screen()
            .matches("label:Cancel all of your open orders, except on builder markets")
            .unwrap()
    );
    // Each order once, and one of the four that can be cancelled.
    for id in [7001, 7002, 8001, 8002] {
        assert_eq!(app.screen().count(&row(id)).unwrap(), 1, "{id}");
    }
    for id in [7002, 8001, 8002] {
        assert!(!app.screen().matches(&cancels(id)).unwrap(), "{id}");
    }
    assert!(says(&app, "open-orders-table", "Yours"));
    assert!(says(&app, "open-orders-venue-hyperliquid", "1"));

    // The question counts one, and stays when only what is read changes.
    app.press(ALL).unwrap();
    comes_to_say(&mut app, "open-orders-cancel-all", "Cancel 1 order?");
    app.press(ALL).unwrap();
    app.wait_for("Cancelled 1 order.").unwrap();
    app.wait_for_gone(&row(7001), WAIT).unwrap();
    assert_eq!(
        acted(&network),
        [json!({ "type": "cancel", "cancels": [{ "a": 0, "o": 7001 }] })]
    );
    // The rest is still there, and `Cancel all` has nothing to do.
    for id in [7002, 8001, 8002] {
        assert!(app.screen().matches(&row(id)).unwrap(), "{id}");
    }
    drop(app.press(ALL));
    app.settle();
    assert!(!app.screen().matches(KEEP).unwrap());
    assert_eq!(cancelled(&network), [json!(7001)]);

    // The wallet left out: its own account, still named, is read again.
    exchange.rest(7003, "BTC", "B", "59500.0", "0.01");
    app.wait_for(&cancels(7003)).unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:open-orders-show-wallet").unwrap();
    app.press("id:open-orders-show-wallet").unwrap();
    app.wait_for_gone(&cancels(7003), WAIT).unwrap();
    app.wait_for_gone(ALL, WAIT).unwrap();
    assert!(app.screen().matches(&row(8001)).unwrap());
    assert_eq!(cancelled(&network), [json!(7001)]);
}

#[test]
fn a_followed_wallet_fits_a_narrow_pane() {
    let exchange = Exchange::new();
    exchange.rest(7001, "BTC", "B", "60000.0", "0.01");
    exchange.others(DESK, vec![open_order(8001, "BTC", "59000.0", "2")]);
    let mut app = over(nsh_testing::windowed_root::<Following>(), 340.0, &exchange).app;
    app.wait_for(&row(8001)).unwrap();
    app.press("the wallet connects").unwrap();
    app.press("the account enables trading").unwrap();
    app.wait_for(&row(7001)).unwrap();
    app.press(ALL).unwrap();
    app.wait_for(KEEP).unwrap();
    let right = |cell: Bounds<Points>| cell.origin.x.0 + cell.size.width.0;
    let (followed, all, keep) = (
        placed(&app, "open-orders-account"),
        placed(&app, "open-orders-cancel-all"),
        placed(&app, "open-orders-keep"),
    );
    assert!(
        right(followed) <= all.origin.x.0 + 0.5,
        "{followed:?} {all:?}"
    );
    assert!(right(keep) <= right(placed(&app, "open-orders")) + 0.5);
}

/// The widget following an account with nothing open, and one on an exchange
/// that tells nobody its orders.
#[component]
fn FollowingUntold() -> impl IntoElement {
    let saved = naming(&[("hyperliquid", DESK), ("lighterxyz", DESK)]);
    trade_bench::workspace(WidgetKind::OpenOrders, Some(saved))
}

#[test]
fn nothing_open_is_not_claimed_of_an_account_that_tells_nobody() {
    let exchange = Exchange::new();
    exchange.others(DESK, Vec::new());
    let root = nsh_testing::windowed_root::<FollowingUntold>();
    let Bench {
        mut app, network, ..
    } = over(root, 1280.0, &exchange);
    app.wait_until("Lighter being said", WAIT, |screen| {
        let texts = screen.texts();
        let mut said = texts.iter();
        said.any(|text| text.starts_with("Not every account is shown. Lighter "))
    })
    .unwrap();
    assert!(!app.shows("No open orders"));
    assert!(says(&app, "open-orders-account", NONE));
    // Nobody trades in spot: its names are not asked for.
    assert!(
        sent(&network, "info")
            .iter()
            .all(|body| body["type"] != "spotMeta")
    );
}

#[test]
fn a_spot_order_is_called_by_its_pair() {
    let exchange = Exchange::new();
    exchange.others(
        DESK,
        vec![
            open_order(8001, "@107", "30.5", "12"),
            open_order(8002, "@108", "1.5", "7"),
            open_order(8003, "#895860", "0.5", "100"),
        ],
    );
    let root = nsh_testing::windowed_root::<Following>();
    let Bench {
        mut app, network, ..
    } = over(root, 1280.0, &exchange);
    app.wait_for("HYPE/USDC").unwrap();
    // One that is not listed, and an outcome's, keep the exchange's name.
    assert!(!app.shows("@107") && app.shows("@108") && app.shows("#895860"));
    let names = sent(&network, "info");
    let names = names.iter().filter(|body| body["type"] == "spotMeta");
    assert_eq!(names.count(), 1);
}

/// The widget following an address on GMX and a wallet on Phoenix.
#[component]
fn FollowingOnchain() -> impl IntoElement {
    let saved = naming(&[("gmx", USER), ("phoenix", SOLANA)]);
    testing::workspace_of(WidgetKind::OpenOrders, Some(saved))
}

#[test]
fn exits_on_gmx_and_phoenix_say_the_size_of_their_positions() {
    let (mut app, _network) = testing::start(nsh_testing::windowed_root::<FollowingOnchain>());
    for shown in [
        "ETH/USD [WETH-USDC]",
        "Take Profit",
        "799.9098",
        "1200.00",
        "0.1033",
        "50500.0",
        "28.79",
        "73.500",
    ] {
        app.wait_for(shown)
            .unwrap_or_else(|_| panic!("{shown}: {:?}", app.screen().texts()));
    }
}
