use std::{rc::Rc, sync::Arc};

use nsh_core::prelude::*;
use nsh_engine::HttpRequest;
use nsh_testing::{Headless, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{
        self, Holding, change_cell, change_says, holdings, leaning, moves, notes, position_cell,
        position_says,
    },
    settings::{ChangeColumn, LargePositionsSettings, Least, List, PositionColumn},
    view::{held_summary, moved_summary},
};
use crate::{
    data::{
        Shared,
        ferris::census::{Census, Changes, Positions},
    },
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            ferris_bench::{self, FERRIS, Routes, answer, asked, asked_times, member, route_of},
            table::{TableSettings, Tone, order_of},
        },
        liquidation_map::session::UNAVAILABLE,
    },
};

const WHALE: &str = "0x0400ad96331e0a3d41e75a1d7950b93e466d1173";
const OTHER: &str = "0x1111111111111111111111111111111111111111";
const VENUES: [&str; 2] = ["lighterxyz", "hyperliquid"];

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &LargePositionsSettings| serde_json::to_value(settings).unwrap();
    let read = LargePositionsSettings::from;
    let defaults = LargePositionsSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!((defaults.asset(), defaults.venues()), (None, &VENUES[..]));
    assert_eq!(defaults.list(), List::Positions);
    assert_eq!(defaults.least().dollars(), 100_000);
    for damaged in [
        json!(null),
        json!({ "asset": " ", "venues": ["dydx"], "view": 7, "minNotional": "x",
                "positions": [], "changes": { "sort": "size", "columns": ["none"] },
                "linkColor": "teal" }),
    ] {
        assert_eq!(read(damaged), defaults);
    }

    let other = json!({
        "asset": "ETH", "venues": ["hyperliquid"], "view": "changes", "minNotional": 1_000_000,
        "positions": { "sort": "pnl30d", "reversed": true,
                       "columns": ["market", "value", "pnl30d"],
                       "columnOrder": ["wallet", "pnl30d", "market", "side", "value", "entry",
                                       "liquidation", "leverage"] },
        "changes": { "sort": "value" }, "linkColor": "",
    });
    let settings = read(other.clone());
    assert_eq!(saved(&settings), other);
    // Each table has an order of its own.
    assert_eq!(settings.positions().sort(), PositionColumn::Pnl);
    assert_eq!(settings.changes().sort(), ChangeColumn::Value);

    // A least between two offered is the lower one, and the least of all is
    // the least Ferris keeps changes from.
    for (typed, least) in [
        (1.0, Least::K50),
        (240_000.0, Least::K100),
        (1e9, Least::M5),
    ] {
        assert_eq!(read(json!({ "minNotional": typed })).least(), least);
    }
    // One exchange always shows, and they keep their order.
    let one = defaults.toggled("lighterxyz");
    assert_eq!(one.venues(), ["hyperliquid"]);
    assert_eq!(one.clone().toggled("hyperliquid"), one);
    assert_eq!(one.toggled("lighterxyz"), LargePositionsSettings::default());
    // A table is not left ordered by a column that went.
    let hidden = settings.positions().toggled(PositionColumn::Pnl).unwrap();
    assert_eq!(hidden.sort(), PositionColumn::Value);
}

/// A lean of `long` and `short` dollars over `wallets`.
fn held(long: f64, short: f64, wallets: u32) -> Value {
    json!({ "long": long, "short": short, "wallets": wallets })
}

/// A made-up count. On Hyperliquid three wallets hold BTC: one long 30M that
/// made money, one short 40M that did too, and one long 30M whose profit is
/// not known; one of them holds ETH. On Lighter one is long 100M and lost
/// money.
fn census() -> Value {
    let btc = json!({ "all": held(60e6, 40e6, 3), "inProfit30d": held(30e6, 40e6, 2) });
    let eth = json!({ "all": held(0.0, 100e6, 1), "inProfit30d": held(0.0, 100e6, 1) });
    let covers = |long: f64, short: f64| json!({ "long": long, "short": short });
    json!({ "venues": [
        {
            "exchange": "hyperliquid", "state": "ready", "stale": false, "wallets": 3,
            "fetchedAt": 1_798_344_600_000_u64,
            "lean": { "all": held(60e6, 140e6, 3), "inProfit30d": held(30e6, 140e6, 2) },
            "markets": [
                { "market": "BTC", "base": "BTC", "markPrice": 50_000.0, "openInterest": 200e6,
                  "coverage": covers(0.30, 0.20), "lean": btc },
                { "market": "ETH", "base": "ETH", "markPrice": 2_000.0, "openInterest": 200e6,
                  "coverage": covers(0.0, 0.5), "lean": eth },
            ],
        },
        {
            "exchange": "lighterxyz", "state": "filling", "stale": false, "wallets": 1,
            "lean": { "all": held(100e6, 0.0, 1), "inProfit30d": held(0.0, 0.0, 0) },
            "markets": [
                { "market": "1", "base": "BTC", "markPrice": 50_100.0, "openInterest": 200e6,
                  "coverage": covers(0.50, 0.0),
                  "lean": { "all": held(100e6, 0.0, 1), "inProfit30d": held(0.0, 0.0, 0) } },
            ],
        },
    ] })
}

#[test]
fn a_wallet_of_unknown_profit_counts_in_the_first_lean_and_not_in_the_second() {
    let census = Census::read(&census()).unwrap();
    let lean = leaning(&census, &["hyperliquid"], Some("BTC"));
    // 60 of 100 long, a half of that by the wallet nobody knows the profit
    // of; without it 30 of 70.
    assert_eq!(
        lean.says(),
        "Tracked: 60% long · In profit over 30 days: 43% long · covers 30% of longs, 20% of \
         shorts"
    );
    let detail = lean.detail();
    assert!(detail.contains("by value, over 3 wallets."), "{detail}");
    assert!(detail.contains("over the 2 wallets known to have made money"));

    // Of both exchanges together: what they cover is of what is open on
    // both, 160 of 400 long.
    let lean = leaning(&census, &VENUES, Some("BTC"));
    assert_eq!((lean.tracked, lean.wallets), (Some(0.8), Some(4.0)));
    assert_eq!(lean.in_profit, Some(30.0 / 70.0));
    let [longs, shorts] = lean
        .covers
        .map(|covered| (covered.unwrap() * 100.0).round());
    assert_eq!((longs, shorts), (40.0, 10.0));

    // Of every coin the exchange's own lean counts, which has each wallet
    // once.
    let lean = leaning(&census, &["hyperliquid"], None);
    assert_eq!((lean.tracked, lean.wallets), (Some(0.3), Some(3.0)));

    // Nobody in profit is no lean, not one of nothing.
    let lean = leaning(&census, &["lighterxyz"], Some("BTC"));
    assert!(lean.says().contains("In profit over 30 days: — long"));
    let lean = leaning(&census, &VENUES, Some("DOGE"));
    assert_eq!(lean, session::Leaning::default());
}

#[test]
fn an_exchange_that_is_still_read_or_lacks_the_coin_says_so() {
    let census = Census::read(&census()).unwrap();
    assert_eq!(
        notes(&census, &VENUES, Some("BTC")),
        ["Lighter: Reading positions, 50% of longs so far."]
    );
    assert_eq!(
        notes(&census, &VENUES, Some("ETH")),
        ["Lighter: no positions in this market are followed."]
    );
    assert_eq!(
        notes(&Census::default(), &["hyperliquid"], None),
        ["Hyperliquid: Lattice's server has not counted it."]
    );
}

/// The positions of an exchange: rows of its market, its wallet, its
/// account's number, its profit, its size and what is said of its
/// liquidation.
fn positions(rows: &[(&str, Value, Value, Value, f64, Value)]) -> Value {
    let rows: Vec<Value> = rows
        .iter()
        .map(|(market, address, account, pnl, size, liquidation)| {
            let priced = if liquidation.is_number() {
                "price"
            } else {
                "notRead"
            };
            json!([
                market,
                address,
                account,
                pnl,
                size,
                48_000.0,
                liquidation,
                priced,
                20,
                "cross"
            ])
        })
        .collect();
    json!({
        "columns": ["market", "address", "accountId", "pnl30d", "size", "entryPrice",
                    "liquidationPrice", "liquidation", "leverage", "marginMode"],
        "positions": rows,
        "rest": { "long": 1_250_000.0, "short": 940_000.0, "positions": 812 },
    })
}

fn on_hyperliquid() -> Value {
    positions(&[
        (
            "BTC",
            json!(WHALE),
            json!(null),
            json!(412_000.5),
            -800.0,
            json!(60_000.0),
        ),
        (
            "ETH",
            json!(OTHER),
            json!(null),
            json!(null),
            5_000.0,
            json!(null),
        ),
    ])
}

fn on_lighter() -> Value {
    positions(&[(
        "1",
        json!(null),
        json!(281),
        json!(-1_500.0),
        2_000.0,
        json!(45_090.0),
    )])
}

fn all_holdings() -> session::Holdings {
    let read = |reply: Value| Some(Shared(Rc::new(Positions::read(&reply).unwrap())));
    let answers = vec![
        ("lighterxyz", read(on_lighter())),
        ("hyperliquid", read(on_hyperliquid())),
    ];
    holdings(&Census::read(&census()).unwrap(), &answers)
}

#[test]
fn positions_of_every_exchange_are_one_list_priced_at_their_marks() {
    let list = all_holdings();
    let of = |row: &Holding| (row.exchange, row.coin.clone(), row.value.unwrap());
    let rows: Vec<_> = list.rows.iter().map(of).collect();
    assert_eq!(
        rows,
        [
            ("lighterxyz", "BTC".to_owned(), 100_200_000.0),
            ("hyperliquid", "BTC".to_owned(), 40_000_000.0),
            ("hyperliquid", "ETH".to_owned(), 10_000_000.0),
        ]
    );
    let read = |row: usize, column| position_cell(&list.rows[row], column).0;
    use PositionColumn::{Leverage, Liquidation, Pnl, Side, Value as Worth};
    assert_eq!(
        [Side, Worth, Liquidation, Leverage, Pnl].map(|column| read(1, column)),
        ["Short", "$40.00M", "+20.00%", "20x", "+$412.0K"]
    );
    assert_eq!(read(0, Liquidation), "-10.00%");
    assert_eq!(
        position_cell(&list.rows[0], Pnl),
        ("-$1.500K".to_owned(), Tone::Down)
    );

    // A profit that is not known is a dash, and says so; so is a price that
    // was not read.
    assert_eq!([Pnl, Liquidation].map(|column| read(2, column)), ["—", "—"]);
    assert!(position_says(&list.rows[2], Pnl).contains("not among those in profit"));
    assert!(position_says(&list.rows[2], Liquidation).contains("is not known"));
    // It comes last whichever way the column runs.
    for descending in [true, false] {
        assert_eq!(order_of(&list, Pnl, descending, |_| true)[2], 2);
    }
    assert_eq!(
        held_summary(&list, Least::K100),
        "3 positions of $100K or more · 1,624 smaller: $2.500M long, $1.880M short"
    );
}

/// A change of `kind` in BTC, from `from` to `to`, noticed at `before`.
fn change(kind: &str, from: f64, to: f64, before: f64) -> Value {
    json!({ "market": "BTC", "address": WHALE, "accountId": null, "name": null, "pnl30d": null,
            "kind": kind, "from": from, "to": to, "notional": 5_900_000.0, "markPrice": 50_000.0,
            "after": before - 600_000.0, "before": before })
}

#[test]
fn changes_say_what_was_done_and_between_which_times() {
    const AT: f64 = 1_798_344_300_000.0;
    let reply = json!({ "changes": [
        change("add", -300.0, -418.5, AT), change("close", 12.0, 0.0, AT - 60_000.0),
    ] });
    let mut lighter = change("flip", 5.0, -5.0, AT - 30_000.0);
    lighter["market"] = json!("1");
    let lighter = json!({ "changes": [lighter] });
    let read = |reply: &Value| Some(Shared(Rc::new(Changes::read(reply).unwrap())));
    let answers = vec![
        ("lighterxyz", read(&lighter)),
        ("hyperliquid", read(&reply)),
    ];
    let mut list = moves(&Census::read(&census()).unwrap(), &answers);
    let did: Vec<_> = list
        .rows
        .iter()
        .map(|row| (row.did(), row.coin.as_str()))
        .collect();
    assert_eq!(
        did,
        [("Added", "BTC"), ("Flipped", "BTC"), ("Closed", "BTC")]
    );

    let utc = ClockPrefs::default();
    let cell = |row: usize, column| change_cell(&list.rows[row], column, utc);
    use ChangeColumn::{From, Pnl, Time, To, Value as Worth};
    assert_eq!(cell(0, Time).0, "Dec 27 04:05");
    assert_eq!(
        [cell(0, From), cell(0, To)],
        [
            ("-300".to_owned(), Tone::Down),
            ("-418.5".to_owned(), Tone::Down)
        ]
    );
    // A size too long for its cell is told in short, and whole on hover.
    let mut many = list.rows[0].clone();
    many.change.from = -55_190_630.5;
    assert_eq!(change_cell(&many, From, utc).0, "-55.19M");
    assert!(change_says(&many, From, utc).contains("From -55,190,630.5 to"));
    // What was closed is nothing now, which is known.
    assert_eq!(cell(2, To), ("0".to_owned(), Tone::Muted));
    assert_eq!(
        (cell(0, Worth).0, cell(0, Pnl).0),
        ("$5.900M".into(), "—".into())
    );
    assert_eq!(
        change_says(&list.rows[0], Time, utc),
        "Between Dec 27 03:55 and Dec 27 04:05: the two times the wallet was read."
    );
    let says = |list: &session::Moves| moved_summary(list, Least::M1);
    assert_eq!(says(&list), "3 changes of $1M or more in 24 hours");
    list.cut = true;
    assert!(says(&list).ends_with("the newest: there were more"));
}

fn routes(served: bool) -> Routes {
    let route = StubRoute::Handler(Arc::new(move |request: HttpRequest, reply: StubReply| {
        let (path, query) = route_of(&request);
        let body = match path.as_str() {
            _ if !served => return answer(reply, 404, &Value::Null),
            "/v1/census" => census(),
            "/v1/census/hyperliquid/positions" => {
                let mut body = on_hyperliquid();
                if let Some(market) = member(&query, "market") {
                    let rows = body["positions"].as_array_mut().unwrap();
                    rows.retain(|row| row[0] == market);
                }
                body
            }
            "/v1/census/lighterxyz/positions" => on_lighter(),
            "/v1/census/hyperliquid/changes" => {
                json!({ "changes": [change("open", 0.0, 118.0, 1_798_344_300_000.0)] })
            }
            "/v1/census/lighterxyz/changes" => json!({ "changes": [] }),
            _ => return answer(reply, 404, &Value::Null),
        };
        answer(reply, 200, &body);
    }));
    vec![(format!("{FERRIS}/*"), route)]
}

#[component]
fn Harness() -> impl IntoElement {
    ferris_bench::workspace_of(WidgetKind::LargePositions, None)
}

fn app(served: bool) -> (Headless, Arc<nsh_testing::StubNetwork>) {
    ferris_bench::start(nsh_testing::windowed_root::<Harness>(), routes(served))
}

#[test]
fn the_table_shows_positions_or_changes_of_one_coin_or_all() {
    let (mut app, network) = app(true);
    app.wait_for("id:large-positions-table >> text:$100.2M")
        .unwrap();
    app.wait_for(
        "Tracked: 53% long · In profit over 30 days: 18% long · covers 27% of longs, 23% of shorts",
    )
    .unwrap();
    app.wait_for("Lighter: Reading positions, 50% of longs so far.")
        .unwrap();
    // The wallet with a number alone is called by it; the changes are not
    // asked for while they do not show.
    app.wait_for("#281").unwrap();
    let positions = |exchange: &str| format!("/v1/census/{exchange}/positions?minNotional=100000");
    for exchange in VENUES {
        assert_eq!(asked_times(&network, &positions(exchange)), 1);
    }
    assert!(
        !asked(&network)
            .iter()
            .any(|route| route.contains("changes"))
    );

    // One coin: each exchange is asked by its own id of it, and one without
    // it is not.
    app.press("id:large-positions-asset").unwrap();
    app.wait_for("id:large-positions-pick-All assets").unwrap();
    app.press("id:large-positions-pick-ETH").unwrap();
    app.wait_for("Lighter: no positions in this market are followed.")
        .unwrap();
    app.wait_for_gone("#281", WAIT).unwrap();
    app.wait_for("id:large-positions-table >> text:$10.00M")
        .unwrap();
    let eth = "/v1/census/hyperliquid/positions?market=ETH&minNotional=100000";
    assert_eq!(asked_times(&network, eth), 1);

    // The changes, of that coin.
    app.press("id:large-positions >> label:View").unwrap();
    app.press("role:option[Changes]").unwrap();
    app.wait_for("Opened").unwrap();
    app.wait_for("1 change of $100K or more in 24 hours")
        .unwrap();
    let changes = "/v1/census/hyperliquid/changes?minNotional=100000&limit=1000&market=ETH";
    assert_eq!(asked_times(&network, changes), 1);
}

#[test]
fn a_press_on_a_wallet_opens_its_card() {
    let (mut app, _network) = app(true);
    let named = "role:button[Wallet 0x0400…1173]";
    app.wait_for(named).unwrap();
    app.press(named).unwrap();
    app.wait_for(WHALE).unwrap();
}

#[test]
fn a_server_without_a_count_is_said_to_have_none() {
    let (mut app, _network) = app(false);
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(!app.shows("Loading positions…"));
    assert!(!app.shows("0 positions of $100K or more"));
}

const SOLANA: &str = "7vfCXTUXx5WJV5JADk17DUJ4ksgau7utNKj4b963voxs";

/// [`routes`], and Jupiter, where one wallet holds SOL both ways.
fn routes_with_jupiter() -> Routes {
    let mut census = census();
    let lean = json!({ "all": held(47e6, 15e6, 2), "inProfit30d": held(0.0, 0.0, 0) });
    census["venues"].as_array_mut().unwrap().push(json!({
        "exchange": "jupiter", "source": "Jupiter", "state": "ready", "stale": false,
        "wallets": 2, "lean": lean,
        "markets": [{ "market": "SOL", "base": "SOL", "markPrice": 100.0, "openInterest": 47e6,
                      "coverage": { "long": 1.0, "short": 0.75 }, "lean": lean }],
    }));
    let row = |size: f64, price: f64| {
        let (address, none) = (json!(SOLANA), Value::Null);
        ("SOL", address, none.clone(), none, size, json!(price))
    };
    let held = positions(&[row(30_000.0, 80.0), row(-20_000.0, 130.0)]);
    let mut routes = routes(true);
    let answers = |body: Value| {
        StubRoute::Handler(Arc::new(move |_: HttpRequest, reply: StubReply| {
            answer(reply, 200, &body);
        }))
    };
    let stubs = [
        (format!("{FERRIS}/v1/census"), answers(census)),
        (
            format!("{FERRIS}/v1/census/jupiter/positions*"),
            answers(held),
        ),
    ];
    routes.splice(0..0, stubs);
    routes
}

#[test]
fn what_is_covered_of_a_side_is_of_what_is_open_on_that_side() {
    let mut census = census();
    // 15 of the 20 short, beside the 47 long that the open interest is.
    let lean = json!({ "all": held(47e6, 15e6, 2), "inProfit30d": held(0.0, 0.0, 0) });
    census["venues"].as_array_mut().unwrap().push(json!({
        "exchange": "jupiter", "state": "ready", "lean": lean,
        "markets": [{ "market": "BTC", "base": "BTC", "openInterest": 47e6,
                      "coverage": { "long": 1.0, "short": 0.75 }, "lean": lean }],
    }));
    let census = Census::read(&census).unwrap();
    let lean = leaning(&census, &["hyperliquid", "jupiter"], Some("BTC"));
    let share = |covered: Option<f64>| (covered.unwrap() * 1_000.0).round();
    // 107 of 247 long, 55 of 220 short.
    assert_eq!(lean.covers.map(share), [433.0, 250.0]);
}

#[test]
fn jupiter_is_listed_once_it_is_checked() {
    let (mut app, network) = ferris_bench::start(
        nsh_testing::windowed_root::<Harness>(),
        routes_with_jupiter(),
    );
    app.wait_for("#281").unwrap();
    let asks = |network: &nsh_testing::StubNetwork| {
        let asked = asked(network);
        asked.iter().any(|route| route.contains("jupiter"))
    };
    assert!(!asks(&network));
    app.press("Widget settings").unwrap();
    app.wait_for("id:large-positions-venue-jupiter").unwrap();
    app.press("id:large-positions-venue-jupiter").unwrap();
    // The one wallet's long and its short are a row each.
    app.wait_for("id:large-positions-table >> text:$3.000M")
        .unwrap();
    app.wait_for("id:large-positions-table >> text:$2.000M")
        .unwrap();
    assert!(asks(&network));
    // No card shows a wallet of an exchange whose accounts are not read.
    app.press_key("Escape").unwrap();
    app.wait_for("role:button[Wallet 0x0400…1173]").unwrap();
    app.wait_for("7vfCXT…voxs").unwrap();
    assert!(!app.shows("role:button[Wallet 7vfCXT…voxs]"));
}
