//! The Running TWAPs' tests: what its settings save, what its rows and sums
//! say of a list, and the widget over a stubbed Ferris.

use std::{sync::Arc, time::Duration};

use nsh_core::prelude::*;
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubNetwork, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Board, UNAVAILABLE, board_of, nothing},
    settings::{Least, RunningTwapsSettings, Sides},
    view::watching,
};
use crate::{
    data::{ferris::twaps::Twaps, portfolio::short_address},
    layout,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::ferris_bench::{
            FERRIS, Routes, answer, asked, start, start_manual, tabbed, workspace, workspace_of,
        },
    },
};

const WALLET: &str = "0x0123456789abcdef0123456789abcdef01234567";
/// When the lists of these tests were made.
const AT: f64 = 1_798_337_000_000.0;
const MINUTE: f64 = 60_000.0;

/// An order of 100 coins worth `notional`, `filled` of them traded, half of
/// whose two hours are gone at `at`.
fn order(id: u32, coin: &str, side: &str, notional: f64, filled: Value, at: f64) -> Value {
    json!({
        "id": id, "address": WALLET, "coin": coin, "side": side, "size": 100.0,
        "filledSize": filled, "averagePrice": if filled.is_null() { Value::Null } else { json!(806.4) },
        "notional": notional, "reduceOnly": false, "randomize": true,
        "startedAt": at - 60.0 * MINUTE, "endsAt": at + 60.0 * MINUTE, "lastSliceAt": at,
    })
}

fn listed(at: f64, twaps: &[Value]) -> Value {
    json!({
        "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz",
        "fetchedAt": at, "stale": false, "watchingSince": at - 90.0 * MINUTE, "twaps": twaps,
    })
}

/// Three orders: the largest is nearly done, so the others have more left.
fn three(at: f64) -> Value {
    listed(
        at,
        &[
            order(1, "BTC", "buy", 1_000_000.0, json!(95.0), at),
            order(2, "ZEC", "sell", 400_000.0, json!(45.0), at),
            order(3, "xyz:SILVER", "buy", 200_000.0, json!(20.0), at),
        ],
    )
}

fn board(reply: &Value, sides: Sides, now: f64) -> Board {
    let list = Twaps::read(reply).unwrap();
    board_of(&list, sides, now, short_address, str::to_owned)
}

fn markets(board: &Board) -> Vec<&str> {
    board.rows.iter().map(|row| row.market.as_str()).collect()
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let read = |value: Value| RunningTwapsSettings::from(value);
    let saved = |settings: &RunningTwapsSettings| serde_json::to_value(settings).unwrap();
    let defaults = read(json!({}));
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(defaults.least().dollars(), 100_000);
    assert_eq!(defaults.sides(), Sides::Both);
    let chosen = json!({ "minNotional": 0, "side": "sell", "linkColor": "red" });
    assert_eq!(saved(&read(chosen.clone())), chosen);
    // What is no choice is the default; a figure between two is the lower.
    let odd = json!({ "minNotional": "1M", "side": "long", "linkColor": 7 });
    assert_eq!(saved(&read(odd)), json!({}));
    assert_eq!(
        read(json!({ "minNotional": 750_000 })).least(),
        Least::HalfMillion
    );
}

#[test]
fn rows_go_by_what_is_left_and_the_sums_are_theirs() {
    let all = board(&three(AT), Sides::Both, AT);
    assert_eq!(markets(&all), ["ZEC", "xyz:SILVER", "BTC"]);
    let left: Vec<&str> = all.rows.iter().map(|row| row.left.as_str()).collect();
    assert_eq!(left, ["$220.0K", "$160.0K", "$50.00K"]);
    let near = |sum: Option<f64>, is: f64| (sum.unwrap() - is).abs() < 0.01;
    assert!(near(all.buys.left, 210_000.0) && near(all.sells.left, 220_000.0));

    // Half of the time is gone: 45% is on schedule, 20% is not.
    let behind: Vec<bool> = all.rows.iter().map(|row| row.behind).collect();
    assert_eq!(behind, [false, true, false]);

    // One side alone, and its sum with it.
    let sells = board(&three(AT), Sides::Sells, AT);
    assert_eq!(markets(&sells), ["ZEC"]);
    assert_eq!(sells.buys.left, Some(0.0));
}

#[test]
fn an_order_lags_from_ten_points_on_as_of_the_list() {
    let lags = |filled: f64, now: f64| {
        let reply = listed(AT, &[order(1, "BTC", "buy", 1e6, json!(filled), AT)]);
        board(&reply, Sides::Both, now).rows[0].behind
    };
    assert!(lags(40.0, AT) && !lags(41.0, AT));
    // Time that passed since the list was made is not held against it.
    assert!(!lags(45.0, AT + 30.0 * MINUTE));
    // Nor is any while the list is not kept up.
    let mut stale = listed(AT, &[order(1, "BTC", "buy", 1e6, json!(0.0), AT)]);
    stale["stale"] = json!(true);
    assert!(!board(&stale, Sides::Both, AT).rows[0].behind);
}

#[test]
fn fills_not_read_yet_are_a_dash_and_in_no_sum() {
    let unread = order(1, "BTC", "buy", 9e6, Value::Null, AT);
    let known = order(2, "ETH", "buy", 200_000.0, json!(50.0), AT);
    let both = board(&listed(AT, &[unread.clone(), known]), Sides::Both, AT);
    assert_eq!(markets(&both), ["ETH", "BTC"]);
    let row = &both.rows[1];
    assert_eq!(
        [&row.left, &row.filled, &row.average].map(String::as_str),
        ["—"; 3]
    );
    assert_eq!((row.worth.as_str(), row.behind), ("$9.000M", false));
    assert_eq!((both.buys.left, both.buys.unknown), (Some(100_000.0), 1));
    // With no other order the sum is not nothing: it is not known.
    let alone = board(&listed(AT, &[unread]), Sides::Both, AT);
    assert_eq!((alone.buys.left, alone.sells.left), (None, Some(0.0)));
}

#[test]
fn time_counts_down_and_an_order_goes_when_it_is_up() {
    let time = |now: f64| {
        let board = board(&three(AT), Sides::Both, now);
        board.rows.first().map(|row| row.time.clone())
    };
    assert_eq!(time(AT).as_deref(), Some("01:00:00"));
    assert_eq!(time(AT + 1_000.0).as_deref(), Some("00:59:59"));
    assert_eq!(time(AT + 60.0 * MINUTE), None);
}

#[test]
fn what_is_said_of_none_and_of_the_watch() {
    let none = |least, sides| nothing(least, sides);
    assert_eq!(
        none(Least::HundredThousand, Sides::Both),
        "No TWAP worth 100K or more is running."
    );
    assert_eq!(
        none(Least::Nothing, Sides::Sells),
        "No sell TWAP is running."
    );
    let says = |since, now, cut| watching(since, cut, now, ClockPrefs::default());
    const SHOWS: &str = "A TWAP shows after its first slices.";
    assert_eq!(
        says(Some(AT), AT + MINUTE, false),
        format!("Watching since 02:03. {SHOWS}")
    );
    assert_eq!(
        says(Some(AT), AT + 24.0 * 60.0 * MINUTE, false),
        format!("Watching since Dec 27 02:03. {SHOWS}")
    );
    assert_eq!(says(None, AT, false), SHOWS);
    assert!(says(None, AT, true).ends_with("Only the 500 with the most left are listed."));
}

/// Ferris answering the list `reply` makes at the time it is asked, and
/// Hyperliquid's catalog of one market.
fn routes(reply: impl Fn(f64) -> (u16, Value) + Send + Sync + 'static) -> Routes {
    let every = json!({
        "state": "supported", "supportedProducts": ["perp"], "marketScope": "marketSpecific",
    });
    let capabilities = json!({ "exchanges": [
        { "exchange": "hyperliquid", "features": { "fetchMarkets": every } },
    ] });
    vec![
        (
            format!("GET {FERRIS}/v1/hyperliquid/twaps*"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, to: StubReply| {
                let (status, body) = reply(nsh_core::time::unix_ms());
                answer(to, status, &body);
            })),
        ),
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, to: StubReply| {
                answer(to, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, to: StubReply| {
                assert!(matches!(request.body, HttpBody::Bytes(_)));
                let zec = json!({
                    "symbol": "ZEC/USDC", "base": "ZEC", "quote": "USDC", "type": "perp",
                    "active": true, "marketId": "perp:ZEC", "exchangeMarketId": "ZEC",
                    "settle": "USDC", "info": { "exchangeSymbol": "ZEC" },
                });
                answer(to, 200, &json!([zec]));
            })),
        ),
    ]
}

#[component]
fn Default() -> impl IntoElement {
    workspace_of(WidgetKind::RunningTwaps, None)
}

/// One beside a widget that takes the markets sent to its color.
#[component]
fn Linked() -> impl IntoElement {
    workspace(|workspace| {
        layout::spawn(workspace, WidgetKind::RunningTwaps);
        layout::spawn(workspace, WidgetKind::CorrelationFinder);
    })
}

/// One behind another widget's tab.
#[component]
fn Hidden() -> impl IntoElement {
    tabbed(WidgetKind::RunningTwaps, WidgetKind::BitcoinFees)
}

fn started(status: u16, reply: fn(f64) -> Value) -> (Headless, Arc<StubNetwork>) {
    start(
        nsh_testing::windowed_root::<Default>(),
        routes(move |now| (status, reply(now))),
    )
}

/// How often the list was asked for.
fn polls(network: &StubNetwork) -> usize {
    let asked = asked(network);
    asked
        .iter()
        .filter(|route| route.starts_with("/v1/hyperliquid/twaps"))
        .count()
}

#[test]
fn the_rows_and_their_sums_show_and_a_wallet_opens_its_card() {
    let (mut app, network) = started(200, three);
    app.wait_for("id:running-twaps-sells >> text:$220.0K")
        .unwrap();
    app.wait_for("id:running-twaps-buys >> text:$210.0K")
        .unwrap();
    assert!(
        asked(&network).contains(&"/v1/hyperliquid/twaps?minNotional=100000&limit=500".to_owned())
    );
    // Top to bottom, the most left first.
    let mut shown: Vec<(f32, String)> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter_map(|node| {
            let text = node.text.as_ref()?.text.text.to_string();
            let market = ["BTC", "ZEC", "xyz:SILVER"].contains(&text.as_str());
            market.then_some((node.bounds.origin.y.0, text))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    // What sizes the column is over them, unseen.
    let rows = &shown[shown.len() - 3..];
    let shown: Vec<&str> = rows.iter().map(|(_, market)| market.as_str()).collect();
    assert_eq!(shown, ["ZEC", "xyz:SILVER", "BTC"]);
    assert!(app.shows("BEHIND SCHEDULE"));

    app.press("label:Wallet 0x0123…4567 >> nth=0").unwrap();
    app.wait_for(&format!("id:wallet-card >> text:{WALLET}"))
        .unwrap();
}

#[test]
fn a_press_on_the_market_sends_it_to_the_link_color() {
    let (mut app, _) = start(
        nsh_testing::windowed_root::<Linked>(),
        routes(|now| (200, three(now))),
    );
    app.wait_for("id:running-twaps >> text:ZEC").unwrap();
    app.wait_for("id:running-twaps >> role:button >> text:ZEC")
        .unwrap();
    app.press("id:running-twaps >> text:ZEC").unwrap();
    app.wait_for("id:correlation-finder >> text:ZEC/USDC")
        .unwrap();
}

#[test]
fn it_asks_every_fifteen_seconds_while_it_shows_and_never_behind_a_tab() {
    let root = nsh_testing::windowed_root::<Default>();
    let (mut app, network) = start_manual(root, routes(|now| (200, three(now))));
    app.wait_for("text:BEHIND SCHEDULE").unwrap();
    assert_eq!(polls(&network), 1);
    app.run_for(Duration::from_secs(31)).unwrap();
    app.wait_until("two more polls", WAIT, |_| polls(&network) == 3)
        .unwrap();

    let root = nsh_testing::windowed_root::<Hidden>();
    let (mut app, network) = start_manual(root, routes(|now| (200, three(now))));
    app.run_for(Duration::from_secs(20)).unwrap();
    assert_eq!(polls(&network), 0);
}

#[test]
fn nothing_running_and_a_server_without_the_list_are_said() {
    let (mut app, _) = started(200, |now| listed(now, &[]));
    app.wait_for("text:No TWAP worth 100K or more is running.")
        .unwrap();

    let (mut app, _) = started(404, |_| json!({ "detail": "Not Found" }));
    app.wait_for(&format!("text:{UNAVAILABLE}")).unwrap();
    assert!(!app.shows("No TWAP worth 100K or more is running."));
}
