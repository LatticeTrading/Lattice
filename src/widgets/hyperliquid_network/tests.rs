use std::sync::Arc;

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubNetwork, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Cell, Figure, UNSERVED, cells_of},
    settings::HyperliquidNetworkSettings,
};
use crate::{
    data::ferris::hyperliquid_network::Network,
    widgets::{
        WidgetKind,
        common::{
            ferris_bench::{FERRIS, Routes, answer, asked, reads, start, workspace_of},
            figures::NONE,
            request::Standing,
        },
    },
};

/// The contract's example.
fn reply() -> Value {
    json!({
        "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz",
        "fetchedAt": 1_798_344_000_000_u64, "stale": false,
        "assistanceFund": {
            "hype": 50_569_664.85, "costUsd": 1_543_516_155.47, "bought24hUsd": 659_250.59,
        },
        "supply": { "circulating": 300_393_728.56, "total": 998_509_215.84 },
        "staking": {
            "hype": 438_290_873.46, "aprPercent": 2.15, "validators": 35, "active": 27,
            "jailed": 6,
        },
        "revenue": {
            "source": "defillama", "day": 1_798_243_200_000_u64, "dayUsd": 1_320_612,
            "days30Usd": 84_930_006,
        },
        "auctions": [
            { "kind": "perp", "startedAt": 1_798_322_400_000_u64, "durationMs": 111_600_000,
              "startHype": 1205.95568, "currentHype": 1064.587005 },
            { "kind": "spot", "startedAt": 1_798_322_400_000_u64, "durationMs": 111_600_000,
              "startHype": 500, "currentHype": 500 },
        ],
    })
}

/// The cells of `reply`.
fn cells(reply: &Value) -> Vec<Cell> {
    cells_of(Some(&Network::read(reply).unwrap()), &Standing::Ready)
}

fn cell(cells: &[Cell], figure: Figure) -> &Cell {
    &cells[Figure::ALL.iter().position(|at| *at == figure).unwrap()]
}

#[test]
fn it_saves_no_settings() {
    let read = HyperliquidNetworkSettings::from(json!({ "period": "7d" }));
    assert_eq!(serde_json::to_value(read).unwrap(), json!({}));
}

#[test]
fn the_figures_read_as_the_contracts_example() {
    // When the reply was made, 6 hours into the auctions.
    const NOW: i64 = 1_798_344_000;
    let cells = cells(&reply());
    let read: Vec<(&str, String)> = cells
        .iter()
        .map(|cell| (cell.text.as_str(), cell.note(|| NOW)))
        .collect();
    let read: Vec<(&str, &str)> = read
        .iter()
        .map(|(text, note)| (*text, note.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            ("50.57M HYPE", "@ $30.52"),
            ("$659.3K", ""),
            ("$1.321M", "Dec 26 2026"),
            ("$84.93M", ""),
            ("438.3M HYPE", "2.15% APR"),
            ("300.4M HYPE", "of 998.5M"),
            ("1,064.6 HYPE", "1d 1h left"),
            ("500 HYPE", "1d 1h left"),
        ]
    );
    // More is staked than circulates, so its share is of all there is.
    assert!(
        cell(&cells, Figure::Staked)
            .hint
            .ends_with("43.9% of all HYPE, 35 validators, 27 active, 6 jailed")
    );

    // The time left is counted down here, and an auction that is over says
    // so until the next one is known.
    let perp = cell(&cells, Figure::PerpAuction);
    const ENDS: i64 = 1_798_434_000;
    assert_eq!(perp.note(|| ENDS - 754), "12m 34s left");
    assert_eq!(perp.note(|| ENDS), "ended");
}

#[test]
fn a_missing_figure_is_a_dash_with_its_reason() {
    let mut reply = reply();
    reply["revenue"] = Value::Null;
    reply["auctions"] = json!([reply["auctions"][0]]);
    reply["assistanceFund"]["costUsd"] = Value::Null;
    let cells = cells(&reply);
    for (figure, reason) in [
        (Figure::Revenue, "DefiLlama did not say."),
        (Figure::Revenue30, "DefiLlama did not say."),
        (Figure::SpotAuction, "Hyperliquid did not say."),
    ] {
        let cell = cell(&cells, figure);
        assert_eq!((cell.text.as_str(), cell.known), (NONE, false));
        assert_eq!(cell.note(|| 0), "");
        assert!(cell.hint.ends_with(reason), "{}", cell.hint);
    }
    // What the fund holds is known without what it cost.
    let fund = cell(&cells, Figure::Fund);
    assert_eq!(
        (fund.text.as_str(), fund.note(|| 0)),
        ("50.57M HYPE", String::new())
    );

    // Without any reply, the reason is how the request stands.
    let failed = cells_of(None, &Standing::Failed("offline".to_owned()));
    assert!(failed.iter().all(|cell| cell.text == NONE));
    assert!(failed[0].hint.ends_with("Could not load it: offline"));
    assert!(
        cells_of(None, &Standing::Missing)[0]
            .hint
            .ends_with(UNSERVED)
    );
}

#[component]
fn Showing() -> impl IntoElement {
    workspace_of(WidgetKind::HyperliquidNetwork, None)
}

/// The widget over a Ferris that answers `body` with `status`.
fn started(status: u16, body: Value) -> (Headless, Arc<StubNetwork>) {
    let routes: Routes = vec![(
        format!("{FERRIS}/*"),
        StubRoute::Handler(Arc::new(move |_, reply| answer(reply, status, &body))),
    )];
    start(nsh_testing::windowed_root::<Showing>(), routes)
}

#[test]
fn a_part_that_failed_shows_dashes_and_the_others_their_figures() {
    let mut body = reply();
    body["staking"] = Value::Null;
    let (mut app, network) = started(200, body);
    app.wait_for("id:hyperliquid-network-fund-value >> text:50.57M HYPE")
        .unwrap();
    assert!(reads(&app, "hyperliquid-network-staked-value", NONE));
    assert!(reads(
        &app,
        "hyperliquid-network-supply-value",
        "300.4M HYPE"
    ));
    assert!(reads(
        &app,
        "hyperliquid-network-perp-auction-value",
        "1,064.6 HYPE"
    ));
    assert!(reads(
        &app,
        "hyperliquid-network-summary",
        "as of Dec 27 04:00"
    ));
    // One part missing is no failure of the whole.
    assert!(!app.shows("Could not load") && !app.shows("is not answering"));
    assert_eq!(asked(&network), ["/v1/hyperliquid/network"]);

    // Both sources are named, and their sites open.
    for name in ["Hyperliquid", "DefiLlama"] {
        app.press(&format!("label:Open {name}")).unwrap();
    }
    app.wait_until("both pages to open", WAIT, |screen| {
        screen.opened_urls().len() == 2
    })
    .unwrap();
    assert_eq!(
        app.screen().opened_urls(),
        ["https://app.hyperliquid.xyz", "https://defillama.com"]
    );
}

#[test]
fn a_stale_copy_keeps_its_figures_under_a_warning() {
    let mut body = reply();
    body["stale"] = json!(true);
    let (mut app, _) = started(200, body);
    app.wait_for(
        "text:Hyperliquid or DefiLlama is not answering: these are the last figures Lattice's \
         backend has.",
    )
    .unwrap();
    assert!(reads(&app, "hyperliquid-network-bought-value", "$659.3K"));
}

#[test]
fn a_server_without_the_figures_is_said_so() {
    let (mut app, _) = started(404, json!({ "detail": "Not Found" }));
    app.wait_for(&format!("text:{UNSERVED}")).unwrap();
    assert!(reads(&app, "hyperliquid-network-fund-value", NONE));
}
