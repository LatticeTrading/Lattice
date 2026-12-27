use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubNetwork, StubRoute};
use serde_json::{Value, json};

use super::{
    board::{Board, Place, expiry_of, expiry_text},
    interest::{Interest, figure},
    settings::{ARRANGING, BarMeasure, BarUnit, Column, OptionsChainSettings, Prices, Shows},
    view::{dated, left_out},
};
use crate::{
    data::ferris::{
        MarketSelection,
        options::{OptionSide, OptionsChain},
    },
    layout,
    link::LinkColor,
    shell::clock::ClockPrefs,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            choice::Choice,
            ferris_bench::{
                FERRIS, Routes, answer, asked, reads, route_of, start, workspace, workspace_of,
            },
            figures::NONE,
            options::UNSERVED,
            table::columns::Side,
            xy_plot::Layer,
        },
    },
};

const HOUR: u64 = 3_600_000;
/// 27 December 2026, 04:07 UTC.
const NOW: u64 = 1_798_344_466_107;
/// The expiries: in 5 days and in 33.
const NEAR: u64 = 1_798_790_400_000;
const FAR: u64 = 1_801_209_600_000;

/// A chain of `coin` at `forward`, five strikes about it, a call and a put
/// each; the highest strike's put is not listed.
fn chain(coin: &str, forward: f64) -> Value {
    let strikes = [0.8, 0.9, 1.0, 1.1, 1.2].map(|share| (forward * share / 100.0).round() * 100.0);
    let mut contracts = Vec::new();
    for expiry in [NEAR, FAR] {
        for (at, strike) in strikes.iter().enumerate() {
            for side in ["C", "P"] {
                if (at, side) == (4, "P") {
                    continue;
                }
                contracts.push(json!([
                    format!("{coin}-{expiry}-{strike}-{side}"),
                    expiry,
                    strike,
                    side,
                    58.44,
                    null,
                    58.82,
                    if side == "C" { 3242.22 } else { 2742.22 },
                    null,
                    3266.57,
                    1934.9,
                    0.0,
                    if side == "C" { 0.51208 } else { -0.48792 },
                    0.0000461,
                    59.49,
                    -52.42
                ]));
            }
        }
    }
    let expiry = |ms: u64, days: f64| {
        json!({ "expiry": ms, "days": days, "forward": forward, "atmIv": 58.81,
                "maxPain": strikes[2], "callOpenInterest": 1.0, "putOpenInterest": null })
    };
    json!({
        "source": "Deribit", "sourceUrl": "https://www.deribit.com", "fetchedAt": NOW,
        "stale": false, "venue": "deribit", "underlying": coin, "coin": coin, "settle": coin,
        "quote": "USD", "indexPrice": forward, "openInterestAt": NOW - 8 * HOUR,
        "expiries": [expiry(NEAR, 5.16), expiry(FAR, 33.16)],
        "columns": ["id", "expiry", "strike", "type", "markIv", "bidIv", "askIv", "mark", "bid",
            "ask", "openInterest", "volume24h", "delta", "gamma", "vega", "theta"],
        "contracts": contracts,
    })
}

fn btc() -> OptionsChain {
    OptionsChain::read(&chain("BTC", 49_493.55)).unwrap()
}

fn settings(saved: Value) -> OptionsChainSettings {
    OptionsChainSettings::from(saved)
}

#[test]
fn the_first_expiry_a_week_away_shows_until_one_is_picked() {
    let chain = btc();
    let shown = |picked| expiry_of(&chain, picked).unwrap().expiry_ms as u64;
    assert_eq!(shown(None), FAR);
    assert_eq!(shown(Some(NEAR)), NEAR);
    // One that is gone is as none.
    assert_eq!(shown(Some(NEAR - HOUR)), FAR);
    let mut last = chain.clone();
    last.expiries.truncate(1);
    assert_eq!(expiry_of(&last, None).unwrap().expiry_ms as u64, NEAR);
    last.expiries.clear();
    assert!(expiry_of(&last, None).is_none());

    let mut far = chain.expiries[1].clone();
    assert_eq!(expiry_text(&far), "29 Jan 27 · 33d");
    far.days = 0.5;
    assert_eq!(expiry_text(&far), "29 Jan 27 · 12h");
}

#[test]
fn a_strike_s_call_and_put_share_its_row() {
    let board = Board::of(&btc(), &settings(json!({})));
    let strikes: Vec<f64> = board.rows.iter().map(|row| row.strike).collect();
    assert_eq!(strikes, [39_600.0, 44_500.0, 49_500.0, 54_400.0, 59_400.0]);
    // The forward is between 44,500 and 49,500: under it the calls are in
    // the money, over it the puts.
    assert_eq!(board.start, 2);
    let line: Vec<bool> = board.rows.iter().map(|row| row.at_forward).collect();
    assert_eq!(line, [false, false, true, false, false]);
    let sides: Vec<_> = board.rows.iter().map(|row| row.in_money).collect();
    let (call, put) = (Some(OptionSide::Call), Some(OptionSide::Put));
    assert_eq!(sides, [call, call, put, put, put]);

    let row = &board.rows[2];
    assert_eq!(row.reads(Place::Strike), "49,500");
    assert_eq!(row.reads(Place::Call(Column::Iv)), "58.4%");
    assert_eq!(row.reads(Place::Call(Column::Delta)), "0.51");
    assert_eq!(row.reads(Place::Put(Column::Delta)), "-0.49");
    assert_eq!(row.reads(Place::Call(Column::Gamma)), "0.0000461");
    assert_eq!(row.reads(Place::Call(Column::Vega)), "59.49");
    assert_eq!(row.reads(Place::Put(Column::OpenInterest)), "1,934.9");
    // Nothing bid is a dash, nothing traded a zero.
    assert_eq!(row.reads(Place::Call(Column::Bid)), NONE);
    assert_eq!(row.reads(Place::Call(Column::Volume)), "0");
    // A side that is not listed has no figure at all.
    assert!(board.rows[4].put.is_none());
    assert_eq!(board.rows[4].reads(Place::Put(Column::Mark)), NONE);
}

#[test]
fn prices_are_in_the_coin_where_the_chain_settles_in_it() {
    let read = |chain: &OptionsChain, saved: Value| {
        let board = Board::of(chain, &settings(saved));
        board.rows[2].reads(Place::Call(Column::Mark))
    };
    let mut chain = btc();
    let dollars = read(&chain, json!({}));
    assert!(dollars.starts_with("3,242."), "{dollars}");
    // 3,242.22 over the forward of 49,493.55.
    assert_eq!(read(&chain, json!({ "prices": "coin" })), "0.0655");
    chain.settle = "USDC".to_owned();
    assert_eq!(read(&chain, json!({ "prices": "coin" })), dollars);
}

#[test]
fn the_puts_mirror_the_calls_and_move_with_them() {
    let start = settings(json!({}));
    let side = (ARRANGING.shown)(&start);
    let shown = Place::all(&side);
    assert_eq!(shown.len(), 13);
    assert_eq!(shown[6], Place::Strike);
    // A side's quotes are beside the strike.
    assert_eq!(
        shown[5..8],
        [
            Place::Call(Column::Bid),
            Place::Strike,
            Place::Put(Column::Bid)
        ]
    );
    assert_eq!(shown[0], Place::Call(Column::OpenInterest));
    assert_eq!(shown[12], Place::Put(Column::OpenInterest));

    let moved = Rc::new(Cell::new(None::<(Column, Column, Side)>));
    let last = moved.clone();
    let mover = Place::mover(Rc::new(move |source, target, side| {
        last.set(Some((source, target, side)));
    }));
    // Left of a call is outward from the strike.
    mover(
        Place::Call(Column::Bid),
        Place::Call(Column::Mark),
        Side::Before,
    );
    assert_eq!(moved.get(), Some((Column::Bid, Column::Mark, Side::After)));
    mover(
        Place::Put(Column::Bid),
        Place::Put(Column::Mark),
        Side::After,
    );
    assert_eq!(moved.get(), Some((Column::Bid, Column::Mark, Side::After)));
    moved.set(None);
    mover(Place::Strike, Place::Put(Column::Mark), Side::After);
    assert_eq!(moved.get(), None);
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &OptionsChainSettings| serde_json::to_value(settings).unwrap();
    let defaults = OptionsChainSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    let shown = (ARRANGING.shown)(&defaults);
    let labels: Vec<&str> = shown.iter().map(|column| column.label()).collect();
    assert_eq!(labels, ["Bid", "Mark", "Ask", "IV", "Delta", "OI"]);
    let written = json!({
        "venue": "deribit", "underlying": "BTC", "prices": "usd", "linkColor": "blue",
        "columns": ["bid", "mark", "ask", "iv", "delta", "oi"],
    });
    assert_eq!(settings(written), defaults);

    let value = json!({
        "venue": "bybit", "underlying": "ETH", "expiry": FAR, "prices": "coin", "view": "oi",
        "allExpiries": true, "barMeasure": "volume", "barUnit": "usd",
        "columns": ["bid", "ask", "gamma"], "linkColor": "",
        "columnOrder": ["ask", "bid", "mark", "bidIv", "iv", "askIv", "delta", "gamma", "vega",
            "theta", "oi", "volume"],
    });
    assert_eq!(saved(&settings(value.clone())), value);
    for damaged in [
        json!({ "venue": 1, "expiry": "soon", "prices": "gold", "view": 2,
                "allExpiries": "yes", "barMeasure": "x", "barUnit": 1, "columns": [], "columnOrder": 3 }),
        json!(null),
    ] {
        assert_eq!(settings(damaged), defaults);
    }

    // Another chain keeps the expiry; a market changes the coin alone.
    let picked = settings(value);
    let mut ether = MarketSelection::bybit_btc_usdt();
    ether.base = "SOL".to_owned();
    let sent = picked.clone().with_linked_market(ether);
    assert_eq!(sent.pick().underlying(), "SOL");
    assert_eq!(
        (sent.pick().venue(), sent.expiry()),
        (picked.pick().venue(), Some(FAR))
    );
    assert_eq!(sent.prices(), Prices::Coin);
    assert_eq!(
        (sent.view(), sent.all_expiries()),
        (Shows::OpenInterest, true)
    );
    assert_eq!(
        (sent.measure(), sent.unit()),
        (BarMeasure::Volume, BarUnit::Dollars)
    );

    let kind = WidgetKind::from_id("options-chain").expect("the widget is registered");
    assert_eq!(
        (kind.title(), kind.category()),
        ("Options Chain", Category::Market)
    );
    assert_eq!(
        WidgetSettings::new(kind).link(),
        Some(Some(LinkColor::DEFAULT))
    );
}

/// A chain of three strikes about its forward and one far under and far
/// over it, of the open interest `(calls, puts)`.
fn open(strikes: &[(f64, Option<f64>, Option<f64>)]) -> OptionsChain {
    let mut chain = btc();
    let one = chain.contracts[0].clone();
    chain.contracts.clear();
    for (strike, calls, puts) in strikes {
        for (side, amount) in [(OptionSide::Call, calls), (OptionSide::Put, puts)] {
            let mut contract = one.clone();
            contract.expiry_ms = FAR as f64;
            (contract.strike, contract.side) = (*strike, side);
            (contract.open_interest, contract.volume) = (*amount, Some(1.0));
            chain.contracts.push(contract);
        }
    }
    chain
}

fn fixed() -> OptionsChain {
    open(&[
        (20_000.0, Some(40.0), Some(1_200.0)),
        (45_000.0, Some(100.0), Some(300.0)),
        (50_000.0, Some(500.0), Some(250.0)),
        (52_000.0, Some(400.0), None),
        (150_000.0, Some(900.0), Some(2.0)),
    ])
}

#[test]
fn the_bars_and_both_edges_add_up_to_the_total() {
    let mut chain = fixed();
    chain.expiries[1].max_pain = Some(52_000.0);
    let shown = Interest::of(&chain, &settings(json!({ "view": "oi" })));
    let figure = figure(&shown);
    // The marker is at the reply's max pain, not at one worked out here.
    let marks: Vec<(f64, &str)> = figure
        .markers
        .iter()
        .map(|marker| (marker.x, marker.label.as_str()))
        .collect();
    assert_eq!(
        marks,
        [
            (49_493.55, "Forward 49,493.6"),
            (52_000.0, "Max pain 52,000")
        ]
    );

    let (from, to) = (49_493.55 * 0.5, 49_493.55 * 2.0);
    let [Layer::Bars(calls), Layer::Bars(puts)] = &figure.layers[..] else {
        panic!("calls and puts");
    };
    // Calls stand up and puts hang down; one that did not say has no bar.
    assert_eq!(calls.points[2], (50_000.0, Some(500.0)));
    assert_eq!(puts.points[2], (50_000.0, Some(-250.0)));
    assert_eq!(puts.points[3], (52_000.0, None));
    let on = calls.points.iter().chain(&puts.points);
    let on: f64 = on
        .filter(|(strike, _)| (from..=to).contains(strike))
        .filter_map(|(_, amount)| amount.map(f64::abs))
        .sum();
    let (below, above) = shown.beyond((from, to));
    assert_eq!((on, below, above), (1_550.0, 1_240.0, 902.0));
    let (all_calls, all_puts) = shown.sums();
    assert_eq!(on + below + above, all_calls + all_puts);
    assert_eq!(
        shown.edges((from, to)),
        ["1,240 BTC below", "902 BTC above"]
    );
    assert_eq!(shown.edges((0.0, 1e9)), ["", ""]);

    assert_eq!(shown.put_call(), Some(1_752.0 / 1_940.0));
    assert_eq!(shown.unknown, 1);
    assert_eq!(
        left_out(&shown).unwrap(),
        "1 contract without open interest left out"
    );
}

#[test]
fn every_expiry_adds_up_with_the_index_and_no_max_pain() {
    let mut chain = fixed();
    let near = chain.contracts.clone().into_iter().map(|mut contract| {
        contract.expiry_ms = NEAR as f64;
        contract
    });
    chain.contracts.extend(near.collect::<Vec<_>>());
    chain.index_price = Some(50_000.0);
    let one = Interest::of(&chain, &settings(json!({ "view": "oi" })));
    let all = Interest::of(
        &chain,
        &settings(json!({ "view": "oi", "allExpiries": true })),
    );
    assert_eq!(all.strikes.len(), one.strikes.len());
    assert_eq!(all.sums().0, one.sums().0 * 2.0);
    assert_eq!((all.price, all.max_pain), (Some(50_000.0), None));
    let labels: Vec<String> = figure(&all)
        .markers
        .into_iter()
        .map(|mark| mark.label)
        .collect();
    assert_eq!(labels, ["Index 50,000"]);

    // Dollars are at the index price; volume is another measure.
    let dollars = Interest::of(&chain, &settings(json!({ "barUnit": "usd" })));
    assert_eq!(dollars.strikes[2].calls, Some(25_000_000.0));
    let volume = Interest::of(&chain, &settings(json!({ "barMeasure": "volume" })));
    assert_eq!((volume.sums(), volume.unknown), ((5.0, 5.0), 0));
    // Picking one expiry ends the sum of all.
    let picked = settings(json!({ "allExpiries": true })).with_expiry(NEAR);
    assert!(!picked.all_expiries());
}

#[test]
fn no_open_interest_is_said_and_never_drawn_as_zero() {
    let of = |chain: &OptionsChain| Interest::of(chain, &settings(json!({ "view": "oi" })));
    let none = of(&open(&[(50_000.0, Some(0.0), Some(0.0))]));
    assert!(none.is_empty() && figure(&none).layers.is_empty());
    assert_eq!(none.nothing(), "No open interest at this expiry");
    let unread = of(&open(&[(50_000.0, None, None)]));
    assert_eq!(unread.nothing(), "The venue did not give its open interest");
    assert_eq!((unread.put_call(), unread.unknown), (None, 2));
}

#[test]
fn the_strip_says_how_old_the_open_interest_is() {
    let utc = ClockPrefs::default();
    let mut chain = btc();
    assert_eq!(
        dated(&chain, utc),
        "Open interest is 8 hours old: Dec 26 20:07"
    );
    chain.open_interest_at_ms = chain.credit.fetched_at_ms;
    assert_eq!(dated(&chain, utc), "Open interest as of Dec 27 04:07");
    chain.open_interest_at_ms = None;
    assert_eq!(dated(&chain, utc), "Open interest could not be read");
}

#[component]
fn Harness() -> impl IntoElement {
    workspace_of(WidgetKind::OptionsChain, None)
}

/// Deribit with BTC and ETH, or a server without options while `old`.
fn routes(old: &Arc<AtomicBool>) -> Routes {
    let gone = json!({ "code": "HTTP_ERROR", "message": "not found" });
    let (list_old, list_gone) = (old.clone(), gone.clone());
    let list = StubRoute::Handler(Arc::new(move |_, sent| {
        if list_old.load(Ordering::Relaxed) {
            return answer(sent, 404, &list_gone);
        }
        let underlyings = json!([
            { "id": "BTC", "coin": "BTC", "settle": "BTC", "quote": "USD" },
            { "id": "ETH", "coin": "ETH", "settle": "ETH", "quote": "USD" },
        ]);
        let venues = json!([{ "venue": "deribit", "name": "Deribit", "underlyings": underlyings }]);
        answer(
            sent,
            200,
            &json!({ "fetchedAt": NOW, "stale": false, "venues": venues }),
        );
    }));
    let chains = StubRoute::Handler(Arc::new(move |request, sent| {
        let (path, _) = route_of(&request);
        match path.rsplit('/').next() {
            Some("BTC") => answer(sent, 200, &chain("BTC", 49_993.5)),
            Some("ETH") => answer(sent, 200, &chain("ETH", 3_021.4)),
            _ => answer(sent, 404, &gone),
        }
    }));
    vec![
        (format!("GET {FERRIS}/v1/options"), list),
        (format!("GET {FERRIS}/v1/options/*"), chains),
    ]
}

fn opened(old: bool) -> (Headless, Arc<StubNetwork>) {
    let root = nsh_testing::windowed_root::<Harness>();
    start(root, routes(&Arc::new(AtomicBool::new(old))))
}

/// Where the first view whose test id is `id` is.
fn left_of(app: &Headless, id: &str) -> f32 {
    crate::widgets::common::ferris_bench::span(app, id).0
}

#[test]
fn the_50_000_row_is_between_its_calls_and_its_puts() {
    let (mut app, network) = opened(false);
    app.wait_for("id:options-chain-50000").unwrap();
    assert!(reads(&app, "options-chain-50000", "50,000"));
    assert!(reads(&app, "options-chain-50000", "0.51"));
    assert!(reads(&app, "options-chain-50000", "-0.49"));
    let (call, strike, put) = (
        left_of(&app, "options-chain-title-call-delta"),
        left_of(&app, "options-chain-title-strike"),
        left_of(&app, "options-chain-title-put-delta"),
    );
    assert!(call < strike && strike < put, "{call} {strike} {put}");
    assert!(app.shows("29 Jan 27 · 33d") && app.shows("Deribit BTC"));
    assert!(app.shows("Forward 49,993.5 · ATM 58.8%"));
    assert_eq!(asked(&network).len(), 2);
}

/// The widget once ether was sent to the blue it starts linked to.
#[component]
fn Sent() -> impl IntoElement {
    workspace(|workspace| {
        layout::spawn(workspace, WidgetKind::OptionsChain);
        let mut ether = MarketSelection::bybit_btc_usdt();
        ether.base = "ETH".to_owned();
        ether.symbol = "ETH/USDT".to_owned();
        let sent = layout::link_market(workspace, LinkColor::Blue, &ether, None);
        assert_eq!(sent, 1);
    })
}

#[test]
fn a_market_sent_to_its_color_shows_that_coin() {
    let root = nsh_testing::windowed_root::<Sent>();
    let (mut app, network) = start(root, routes(&Arc::new(AtomicBool::new(false))));
    app.wait_for("id:options-chain-3000").unwrap();
    assert!(app.shows("Deribit ETH"));
    let chains = asked(&network);
    assert!(
        chains
            .iter()
            .any(|url| url.ends_with("/v1/options/deribit/ETH")),
        "{chains:?}"
    );
}

#[component]
fn ByStrike() -> impl IntoElement {
    workspace_of(WidgetKind::OptionsChain, Some(json!({ "view": "oi" })))
}

#[test]
fn the_other_view_reads_the_whole_expiry() {
    let root = nsh_testing::windowed_root::<ByStrike>();
    let (mut app, network) = start(root, routes(&Arc::new(AtomicBool::new(false))));
    // Five calls and four puts of 1,934.9 each.
    app.wait_for("17,414 BTC").unwrap();
    assert!(app.shows("0.80") && app.shows("7,740 BTC"));
    assert!(reads(&app, "options-chain-interest-pain", "50,000"));
    assert!(!app.shows("id:options-chain-table"));
    // Both views read one chain.
    app.press("id:options-chain-interest-measure").unwrap();
    app.wait_for("id:options-chain-interest-measure-menu")
        .unwrap();
    app.press("id:options-chain-interest-measure-volume")
        .unwrap();
    app.wait_for("No volume at this expiry").unwrap();
    assert_eq!(asked(&network).len(), 2);
}

#[test]
fn a_server_without_options_is_said_plainly() {
    let (mut app, network) = opened(true);
    app.wait_for(UNSERVED).unwrap();
    assert_eq!(asked(&network).len(), 1);
}
