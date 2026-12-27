use std::{rc::Rc, sync::Arc};

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{self, Listing},
    settings::{Column, Group, MarketTotalsSettings},
    view,
};
use crate::{
    data::ferris::market_totals::Totals,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            choice::Choice as _,
            ferris_bench::{FERRIS, Routes, answer, asked, start, workspace_of},
            figures::NONE,
            table::{TableSettings as _, Tone, order_of},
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

fn listing(reply: &Value) -> Listing {
    Listing::of(Rc::new(Totals::read(reply).unwrap()))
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
                        "openInterest24h", "volume", "volumeShare", "markets"],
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
    let line = |at: usize| &crate::widgets::common::table::Rows::rows(&list)[at];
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
    let btc = &crate::widgets::common::table::Rows::rows(&coins)[0];
    let says = session::says_of(btc, Column::Funding);
    assert!(says.contains("Binance  41.2% of it at 7.30%"), "{says}");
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
    vec![(
        format!("GET {FERRIS}/v1/market-totals?*"),
        StubRoute::Handler(Arc::new(|request, reply| {
            let coin = request.url.contains("by=coin");
            answer(reply, 200, &if coin { coins() } else { exchanges() });
        })),
    )]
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
