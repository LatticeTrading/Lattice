use std::{rc::Rc, sync::Arc};

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{self, Comparing, Line, Listing},
    settings::{Column, DepthCoin, Group, MarketTotalsSettings},
    view,
};
use crate::{
    data::ferris::{exchange_comparison::Comparison, market_totals::Totals},
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            Shared,
            choice::Choice as _,
            ferris_bench::{FERRIS, Routes, answer, asked, start, workspace_of},
            figures::NONE,
            table::{Rows, TableSettings as _, Tone, order_of},
        },
    },
};

/// The exchanges, as the contract answers them: Bybit has not been recorded
/// for a day, TxFlow publishes no volume, and Nado is silent.
fn exchanges() -> Value {
    json!({
        "source": "ferris", "recordedAt": 1_798_340_820_000_u64, "stale": false,
        "by": "exchange",
        "total": { "oiUsd": 31_200_000_000.0, "oi24h": 1.9, "volume24hUsd": 88_400_000_000.0,
                   "exchanges": 13, "keys": 13 },
        "silent": ["nado"],
        "rows": [
            { "key": "binance", "oiUsd": 12_000_000_000.0, "oiShare": 38.46, "oi24h": 1.21,
              "volume24hUsd": 40_000_000_000.0, "volumeShare": 45.25, "fundingApr": 7.3,
              "markets": 867, "exchanges": 1,
              "largest": { "exchange": "binance", "marketId": "BTC" } },
            { "key": "bybit", "oiUsd": 7_200_000_000.0, "oiShare": 23.08, "oi24h": null,
              "volume24hUsd": 9_100_000_000.0, "volumeShare": 10.29, "fundingApr": -0.5,
              "markets": 640 },
            { "key": "txflow", "oiUsd": null, "oiShare": null, "oi24h": null,
              "volume24hUsd": null, "volumeShare": null, "fundingApr": null, "markets": 4 },
        ],
    })
}

/// The coins, BTC with the most open interest.
fn coins() -> Value {
    json!({
        "source": "ferris", "recordedAt": 1_798_340_820_000_u64, "stale": false, "by": "coin",
        "total": { "oiUsd": 31_200_000_000.0, "oi24h": 1.9, "volume24hUsd": 88_400_000_000.0,
                   "exchanges": 13, "keys": 1156 },
        "silent": ["nado", "txflow"],
        "rows": [
            { "key": "BTC", "oiUsd": 9_360_000_000.0, "oiShare": 30.0, "oi24h": 0.7,
              "volume24hUsd": 30_900_000_000.0, "volumeShare": 35.0, "fundingApr": 6.12,
              "markets": 31, "members": [["binance", 41.2, 7.3], ["hyperliquid", 13.1, 2.1]] },
            { "key": "ETH", "oiUsd": 5_000_000_000.0, "oiShare": 16.0, "markets": 29 },
            { "key": "PEPE", "oiUsd": 60_000_000.0, "oiShare": 0.19, "markets": 15 },
        ],
    })
}

/// The exchanges beside each other: Bybit's book is short, and TxFlow gives
/// neither open interest nor candles.
fn compared() -> Value {
    json!({
        "source": "ferris", "sourceUrl": null, "stale": false, "coin": "BTC",
        "exchanges": [
            { "exchange": "binance", "perpVolume24hUsd": 40_000_000_000.0,
              "openInterestUsd": 12_500_000_000.0, "openInterestMissing": 3, "spreadBps": 0.02,
              "depth10BpsUsd": 14_200_000.0, "depthIsFloor": false, "volumeTiming": 0.55,
              "volumeTimingAgainst": "bybit" },
            { "exchange": "bybit", "perpVolume24hUsd": 9_100_000_000.0,
              "openInterestUsd": 7_000_000_000.0, "openInterestMissing": 0, "spreadBps": 0.03,
              "depth10BpsUsd": 1_200_000.0, "depthIsFloor": true, "volumeTiming": 0.6,
              "volumeTimingAgainst": "binance" },
            { "exchange": "txflow", "perpVolume24hUsd": 5_000_000.0, "openInterestUsd": null,
              "openInterestMissing": 4, "spreadBps": null, "depth10BpsUsd": null,
              "depthIsFloor": false, "volumeTiming": null, "volumeTimingAgainst": null },
        ],
    })
}

fn listed(reply: &Value, comparing: &Comparing) -> Listing {
    let totals = Rc::new(Totals::read(reply).unwrap());
    Listing::of(totals, comparing, DepthCoin::Btc)
}

fn listing(reply: &Value) -> Listing {
    listed(reply, &Comparing::Loading)
}

/// The line of `list` at `at`.
fn line(list: &Listing, at: usize) -> &Line {
    &Rows::rows(list)[at]
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let defaults = MarketTotalsSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(defaults.by(), Group::Exchange);
    assert_eq!(
        (defaults.sort(), defaults.descending()),
        (Column::OpenInterest, true)
    );
    assert_eq!(defaults.columns(), Column::ALL);

    let saved = json!({
        "by": "coin", "sort": "funding", "reversed": true, "linkColor": "red",
        "columns": ["openInterest", "funding"],
        "columnOrder": ["name", "funding", "openInterest", "openInterestShare",
                        "openInterest24h", "volume", "volumeShare", "markets", "turnover",
                        "spread", "depth", "volumeTiming"],
    });
    let settings = MarketTotalsSettings::from(saved.clone());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    assert_eq!(
        settings.columns(),
        [Column::Name, Column::Funding, Column::OpenInterest]
    );
    // Hiding the column the rows are ordered by orders them as at first, and
    // the last column stays.
    let hidden = settings.toggled(Column::Funding).unwrap();
    assert_eq!(
        (hidden.sort(), hidden.descending()),
        (Column::OpenInterest, true)
    );
    assert_eq!(hidden.toggled(Column::OpenInterest), None);

    let damaged = json!({ "by": "chain", "sort": 7, "columns": ["gone"], "columnOrder": {} });
    assert_eq!(MarketTotalsSettings::from(damaged), defaults);
    assert_eq!(MarketTotalsSettings::from(json!("coin")), defaults);
}

#[test]
fn cells_read_what_is_recorded_and_say_why_there_is_none() {
    let list = listing(&exchanges());
    let line = |at: usize| line(&list, at);
    let read = |at: usize, column: Column| session::cell_of(line(at), column);
    let cell = |text: &str, tone: Tone| (text.to_owned(), tone);
    assert_eq!(read(0, Column::Name), cell("Binance", Tone::Plain));
    assert_eq!(read(0, Column::OpenInterest), cell("$12.00B", Tone::Plain));
    assert_eq!(
        read(0, Column::OpenInterestShare),
        cell("38.46%", Tone::Plain)
    );
    assert_eq!(read(0, Column::OpenInterest24h), cell("+1.21%", Tone::Up));
    assert_eq!(read(0, Column::Funding), cell("7.30%", Tone::Up));
    assert_eq!(read(1, Column::Funding), cell("-0.50%", Tone::Down));
    assert_eq!(read(1, Column::Markets), cell("640", Tone::Muted));
    // What is not there is a dash that says why.
    for (at, column, why) in [
        (1, Column::OpenInterest24h, "has not been recorded yet"),
        (2, Column::Volume, "TxFlow publishes no 24h volume"),
        (2, Column::VolumeShare, "TxFlow publishes no 24h volume"),
        (2, Column::OpenInterest, "no open interest of TxFlow"),
        (2, Column::Funding, "both a funding rate and open interest"),
    ] {
        assert_eq!(read(at, column), cell(NONE, Tone::Faint), "{column:?}");
        let says = session::says_of(line(at), column);
        assert!(says.contains(why), "{says}");
    }
    // It comes last whichever way the rows run.
    for descending in [true, false] {
        let order = order_of(&list, Column::Volume, descending, |_| true);
        assert_eq!(order.last(), Some(&2));
    }
    let coins = listing(&coins());
    let says = session::says_of(self::line(&coins, 0), Column::Funding);
    assert!(says.contains("Binance  41.2% of it at 7.30%"), "{says}");
}

#[test]
fn a_coins_key_is_never_shown_and_its_ticker_finds_it() {
    let mut reply = coins();
    let rows = reply["rows"].as_array_mut().unwrap();
    rows.push(json!({ "key": "CVX.stock", "oiUsd": 3.0 }));
    rows.push(json!({ "key": "PRL@kucoin", "oiUsd": null }));
    let list = listing(&reply);
    let shown = |at: usize| {
        let line = line(&list, at);
        (session::cell_of(line, Column::Name).0, line.apart.clone())
    };
    assert_eq!(shown(0), ("BTC".to_owned(), None));
    assert_eq!(shown(3), ("CVX".to_owned(), Some("stock".to_owned())));
    assert_eq!(shown(4), ("PRL".to_owned(), Some("KuCoin".to_owned())));
    assert_eq!(
        session::says_of(line(&list, 4), Column::OpenInterest),
        "There is no open interest of PRL (KuCoin)."
    );
    let found = |typed: &str| {
        Rows::rows(&list)
            .iter()
            .filter(|line| line.has(typed))
            .count()
    };
    assert_eq!((found("CVX"), found("STOCK"), found("KUCOIN")), (1, 1, 1));
}

#[test]
fn the_strips_say_the_totals_and_name_the_silent_exchanges() {
    let read = |reply: &Value| Totals::read(reply).unwrap();
    let utc = ClockPrefs::default();
    assert_eq!(
        view::summary(&read(&exchanges()), utc),
        "13 exchanges, one side counted · OI $31.20B (+1.90% in 24h) · 24h volume $88.40B · \
         as of Dec 27 03:07"
    );
    assert_eq!(view::summary(&Totals::default(), utc), "");
    let silence = |reply: &Value| view::silence(&read(reply)).unwrap();
    assert_eq!(
        silence(&exchanges()),
        "Nado has sent nothing for 10 minutes and is in no total."
    );
    assert_eq!(
        silence(&coins()),
        "Nado and TxFlow have sent nothing for 10 minutes and are in no total."
    );
    assert_eq!(view::silence(&Totals::default()), None);
}

fn routes() -> Routes {
    vec![
        (
            format!("GET {FERRIS}/v1/exchanges?*"),
            StubRoute::Handler(Arc::new(|_, reply| answer(reply, 200, &compared()))),
        ),
        (
            format!("GET {FERRIS}/v1/market-totals?*"),
            StubRoute::Handler(Arc::new(|request, reply| {
                let coin = request.url.contains("by=coin");
                answer(reply, 200, &if coin { coins() } else { exchanges() });
            })),
        ),
    ]
}

#[component]
fn Adding() -> impl IntoElement {
    workspace_of(WidgetKind::MarketTotals, None)
}

/// Those of `names` shown, from the top down.
fn rows(app: &Headless, names: &[&str]) -> Vec<String> {
    let place = |name: &str| {
        let layout = app
            .screen()
            .layout(&format!("id:market-totals-table >> text:{name}"));
        layout.ok().flatten().map(|at| at.bounds.origin.y.0)
    };
    let mut shown: Vec<(f32, &str)> = names
        .iter()
        .filter_map(|name| Some((place(name)?, *name)))
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().map(|(_, name)| name.to_owned()).collect()
}

#[test]
fn the_table_adds_up_exchanges_and_coins() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Adding>(), routes());
    app.wait_for("$12.00B").unwrap();
    const EXCHANGES: [&str; 3] = ["Binance", "Bybit", "TxFlow"];
    assert_eq!(rows(&app, &EXCHANGES), EXCHANGES);
    assert!(app.shows("Nado has sent nothing for 10 minutes and is in no total."));
    // An exchange is no button, and there is nothing to search.
    assert_eq!(app.screen().count("role:button >> text:Binance"), Ok(0));
    assert!(!app.shows("Search coins…"));
    // Ordered by what TxFlow lacks, it is the last both ways.
    app.press("id:market-totals-title-volume").unwrap();
    app.wait_for("24h Vol ▾").unwrap();
    assert_eq!(rows(&app, &EXCHANGES), EXCHANGES);
    app.press("id:market-totals-title-volume").unwrap();
    app.wait_for("24h Vol ▴").unwrap();
    assert_eq!(rows(&app, &EXCHANGES), ["Bybit", "Binance", "TxFlow"]);
    app.press("id:market-totals-title-openInterest").unwrap();

    // Coins: BTC first, with its share.
    app.press("label:List").unwrap();
    app.press("role:option[Coins]").unwrap();
    app.wait_for("30.00%").unwrap();
    const COINS: [&str; 3] = ["BTC", "ETH", "PEPE"];
    assert_eq!(rows(&app, &COINS), COINS);
    // A search is over the coins there are, and asks nothing.
    app.type_text("id:market-totals-search", "pe").unwrap();
    app.wait_for_gone("30.00%", WAIT).unwrap();
    assert_eq!(rows(&app, &COINS), ["PEPE"]);
    app.type_text("id:market-totals-search", "zz").unwrap();
    app.wait_for("No coins match.").unwrap();
    assert_eq!(
        asked(&network)
            .into_iter()
            .filter(|url| url.contains("market-totals"))
            .collect::<Vec<_>>(),
        [
            "/v1/market-totals?by=exchange",
            "/v1/market-totals?by=coin&limit=2000"
        ]
    );
}

#[test]
fn a_column_is_hidden_from_the_gears_panel() {
    let (mut app, _) = start(nsh_testing::windowed_root::<Adding>(), routes());
    app.wait_for("38.46%").unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-totals-settings").unwrap();
    app.press("id:market-totals-settings >> text:OI share")
        .unwrap();
    app.wait_for_gone("38.46%", WAIT).unwrap();
}

#[test]
fn an_exchange_is_compared_and_what_it_lacks_is_last_both_ways() {
    let comparison = Shared::new(Comparison::read(&compared()).unwrap());
    let list = listed(&exchanges(), &Comparing::Got(comparison));
    let read = |at: usize, column: Column| session::cell_of(line(&list, at), column).0;
    let says = |at: usize, column: Column| session::says_of(line(&list, at), column);
    assert_eq!(read(0, Column::Turnover), "3.20");
    assert_eq!(read(1, Column::Spread), "0.03");
    assert_eq!(read(0, Column::Depth), "$14.20M");
    // A book too short to reach is a floor, and says so.
    assert_eq!(read(1, Column::Depth), "≥ $1.200M");
    assert!(says(1, Column::Depth).contains("at least this"));
    assert!(!says(0, Column::Depth).contains("at least this"));
    assert!(says(0, Column::Turnover).contains("no open interest: 3"));
    // The timing says what was measured, against whom, and claims no more.
    assert_eq!(read(0, Column::Timing), "0.55");
    let timing = says(0, Column::Timing);
    assert!(timing.contains("Binance's BTC volume, minute by minute, moves with Bybit's"));
    assert!(timing.contains("not proof"));

    // TxFlow's open interest is unknown: a dash that says so, last both ways.
    for (column, why) in [
        (Column::Turnover, "TxFlow gives no open interest"),
        (Column::Spread, "no BTC book of TxFlow"),
        (Column::Depth, "no BTC book of TxFlow"),
        (Column::Timing, "TxFlow serves no one-minute candles"),
    ] {
        assert_eq!(read(2, column), NONE, "{column:?}");
        assert!(says(2, column).contains(why), "{}", says(2, column));
        for descending in [true, false] {
            let order = order_of(&list, column, descending, |_| true);
            assert_eq!(order.last(), Some(&2), "{column:?}");
        }
    }

    // With no comparison the four say why, and the rest is as it was.
    for (comparing, why) in [
        (Comparing::Loading, "being compared"),
        (Comparing::Failed("offline".to_owned()), "offline"),
        (
            Comparing::Got(Shared::new(Comparison::default())),
            "Binance is not among",
        ),
    ] {
        let list = listed(&exchanges(), &comparing);
        assert_eq!(session::cell_of(line(&list, 0), Column::Spread).0, NONE);
        let says = session::says_of(line(&list, 0), Column::Spread);
        assert!(says.contains(why), "{says}");
        assert_eq!(
            session::cell_of(line(&list, 0), Column::OpenInterest).0,
            "$12.00B"
        );
    }
}

#[test]
fn coins_are_not_compared() {
    let by_spread = json!({ "sort": "spread", "depthCoin": "SOL" });
    let settings = MarketTotalsSettings::from(by_spread.clone());
    assert_eq!(serde_json::to_value(&settings).unwrap(), by_spread);
    assert_eq!(settings.compares(), Some(DepthCoin::Sol));
    // Coins have none of the four, so they are ordered as at first.
    let coins = settings.with_by(Group::Coin);
    assert_eq!(
        (coins.compares(), coins.sort()),
        (None, Column::OpenInterest)
    );
    assert!(!coins.columns().iter().any(|column| column.compares()));
}

/// How often the comparison was asked for, and by which coins.
fn comparisons(network: &nsh_testing::StubNetwork) -> Vec<String> {
    let mut asked = asked(network);
    asked.retain(|url| url.contains("/v1/exchanges"));
    asked
}

#[component]
fn Uncompared() -> impl IntoElement {
    let columns = json!({ "columns": ["openInterest", "volume"] });
    workspace_of(WidgetKind::MarketTotals, Some(columns))
}

#[test]
fn the_comparison_is_asked_only_while_a_column_shows_it() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Uncompared>(), routes());
    app.wait_for("$12.00B").unwrap();
    app.settle();
    assert!(comparisons(&network).is_empty());

    app.press("Widget settings").unwrap();
    app.wait_for("id:market-totals-settings").unwrap();
    let panel = "id:market-totals-settings >> text";
    app.press(&format!("{panel}:Vol/OI")).unwrap();
    app.wait_for("3.20").unwrap();
    assert_eq!(comparisons(&network), ["/v1/exchanges?coin=BTC"]);
    app.press("label:Spread and depth of").unwrap();
    app.press("role:option[ETH]").unwrap();
    app.wait_until("ETH's books", WAIT, |_| comparisons(&network).len() == 2)
        .unwrap();
    assert_eq!(comparisons(&network)[1], "/v1/exchanges?coin=ETH");
    // Coins have no such column, in the table or the panel.
    app.press("label:Close Market Totals settings").unwrap();
    app.press("label:List").unwrap();
    app.press("role:option[Coins]").unwrap();
    app.wait_for("PEPE").unwrap();
    assert!(!app.shows("Vol/OI"));
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-totals-settings").unwrap();
    assert!(app.shows("OI share") && !app.shows("Vol/OI") && !app.shows("Spread and depth of"));
}
