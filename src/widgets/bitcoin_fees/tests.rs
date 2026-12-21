use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{Board, LOADING, NO_BLOCKS, Tier, Waiting},
    settings::BitcoinFeesSettings,
};
use crate::{
    data::ferris::bitcoin::{Fees, Mempool},
    widgets::{
        WidgetKind,
        common::{
            bitcoin::testing::{self, Mood},
            ferris_bench::{asked, asked_times, start, start_manual, tabbed, workspace_of},
            figures::NONE,
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // The default saves nothing: the projected blocks show.
    let defaults = BitcoinFeesSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert!(defaults.blocks());
    assert_eq!(
        BitcoinFeesSettings::from(json!({ "showBlocks": true })),
        defaults
    );

    let saved = json!({ "showBlocks": false });
    let settings = BitcoinFeesSettings::from(saved.clone());
    assert!(!settings.blocks());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default it is not saved.
    assert_eq!(
        serde_json::to_value(settings.with_blocks(true)).unwrap(),
        json!({})
    );

    // What is of the wrong type, or is no record at all, is the default.
    assert_eq!(
        BitcoinFeesSettings::from(json!({ "showBlocks": "no" })),
        defaults
    );
    assert_eq!(BitcoinFeesSettings::from(json!([false])), defaults);
}

/// The fee market as mempool.space had it on 2026-12-20: rates under one
/// satoshi a virtual byte, and a queue whose last block stands for the
/// rest of it.
fn fees() -> Fees {
    Fees::read(&json!({
        "source": "mempool.space", "sourceUrl": "https://mempool.space",
        "fetchedAt": 1_797_759_126_700_u64, "stale": false,
        "recommended": {
            "fastest": 1, "halfHour": 0.5, "hour": 0.235, "economy": 0.2, "minimum": 0.1,
        },
        "projectedBlocks": [
            { "blockSize": 1_860_374, "blockVsize": 997_877.75, "txCount": 5344,
              "totalFees": 791_090, "medianFee": 0.236_266_666_666_666_74,
              "feeRange": [0.234_472_542_588_085_92, 0.236, 0.236, 0.236,
                           0.236_266_666_666_666_68, 1.202_846_975_088_967_9,
                           30.160_427_807_486_63] },
            { "blockSize": 1_644_709, "blockVsize": 997_994.5, "txCount": 7784,
              "totalFees": 234_505, "medianFee": 0.236,
              "feeRange": [0.225_865_209_471_766_86, 0.236] },
            { "blockSize": 106_532_864, "blockVsize": 32_142_506.75, "txCount": 52_942,
              "totalFees": 3_842_845, "medianFee": 0.12,
              "feeRange": [0.1, 0.12, 0.175] },
        ],
    }))
    .unwrap()
}

fn mempool() -> Mempool {
    Mempool::read(&json!({
        "count": 102_949, "vsize": 39_103_561, "totalFee": 5_929_574,
        "feeHistogram": [
            [30.160_427, 3_561], [1.202_846, 400_000], [0.5, 600_000],
            [0.236, 3_100_000], [0.2, 5_000_000], [0.12, 29_971_448], [0.0, 28_552],
        ],
    }))
    .unwrap()
}

#[test]
fn the_board_reads_rates_with_their_fractions_and_what_is_ahead_of_them() {
    let (fees, mempool) = (fees(), mempool());
    let board = Board::of(Some(&fees), Some(&mempool));

    // A rate under one satoshi a virtual byte keeps its fraction.
    let rates: Vec<&str> = board.rates.iter().map(|rate| rate.text.as_str()).collect();
    assert_eq!(rates, ["1", "0.5", "0.235", "0.2", "0.1"]);
    assert!(board.rates.iter().all(|rate| rate.note == "sat/vB"));
    // Its tooltip says what paying it gets, and how much of the queue pays
    // as much or more.
    let hour = board.rate(Tier::Hour).unwrap();
    assert_eq!(
        hour.hint,
        "The rate to confirm within about an hour.\n4.104 MvB waits at 0.235 sat/vB or more \
         (5 blocks)."
    );
    let fastest = board.rate(Tier::Fastest).unwrap();
    assert!(
        fastest
            .hint
            .ends_with("403.6 kvB waits at 1 sat/vB or more (1 block)."),
        "{}",
        fastest.hint
    );

    // What waits, in its units.
    let read = |figure: Waiting| {
        let figure = board.waits(figure).unwrap();
        (figure.text.clone(), figure.note.clone())
    };
    assert_eq!(
        read(Waiting::Count),
        ("102,949".to_owned(), "txs".to_owned())
    );
    assert_eq!(
        read(Waiting::Size),
        ("39.10 MvB".to_owned(), "40 blocks".to_owned())
    );
    assert_eq!(
        read(Waiting::Fees),
        ("0.0593 BTC".to_owned(), String::new())
    );
    assert_eq!(
        read(Waiting::NextBlock),
        ("791,090 sats".to_owned(), "median 0.236".to_owned())
    );

    // A projected block a row: when it is due at ten minutes a block, and
    // the last, which stands for the rest of the queue, later.
    let rows: Vec<(&str, &str, &str, &str, &str, &str)> = board
        .blocks
        .iter()
        .map(|row| {
            (
                row.due.as_str(),
                row.median.as_str(),
                row.range.as_str(),
                row.fees.as_str(),
                row.transactions.as_str(),
                row.size.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "~10m",
                "0.236",
                "0.234 – 30.2",
                "791,090 sats",
                "5,344",
                "997.9 kvB"
            ),
            (
                "~20m",
                "0.236",
                "0.226 – 0.236",
                "234,505 sats",
                "7,784",
                "998.0 kvB"
            ),
            (
                "Later",
                "0.12",
                "0.1 – 0.175",
                "0.0384 BTC",
                "52,942",
                "32.14 MvB"
            ),
        ]
    );
    assert_eq!(
        board.blocks[2].hint,
        "Everything left in the queue: about 33 blocks more."
    );
}

#[test]
fn the_board_reads_dashes_for_what_is_missing() {
    // Nothing came yet.
    let nothing = Board::of(None, None);
    assert!(nothing.rates.iter().all(|rate| rate.text == NONE));
    assert!(nothing.waiting.iter().all(|figure| figure.text == NONE));
    assert!(nothing.blocks.is_empty());
    assert_eq!(nothing.rates.len(), Tier::ALL.len());
    assert_eq!(nothing.waiting.len(), Waiting::ALL.len());

    // The rates without the queue: no word of what is ahead.
    let fees = fees();
    let board = Board::of(Some(&fees), None);
    assert_eq!(
        board.rate(Tier::Hour).unwrap().hint,
        "The rate to confirm within about an hour."
    );
    assert_eq!(board.waits(Waiting::Count).unwrap().text, NONE);
    assert_eq!(
        board.waits(Waiting::NextBlock).unwrap().text,
        "791,090 sats"
    );

    // A reply with members missing or of the wrong type.
    let damaged = Fees::read(&json!({
        "recommended": { "fastest": "1", "halfHour": null, "hour": 0.235 },
        "projectedBlocks": [{ "blockVsize": 997_877.75, "medianFee": null, "feeRange": "wide" }],
    }))
    .unwrap();
    let board = Board::of(Some(&damaged), None);
    let rates: Vec<&str> = board.rates.iter().map(|rate| rate.text.as_str()).collect();
    assert_eq!(rates, [NONE, NONE, "0.235", NONE, NONE]);
    let row = &board.blocks[0];
    assert_eq!(
        (row.due.as_str(), row.median.as_str(), row.range.as_str()),
        ("~10m", NONE, NONE)
    );
    assert_eq!((row.fees.as_str(), row.size.as_str()), (NONE, "997.9 kvB"));
}

/// One showing the fee market.
#[component]
fn Watching() -> impl IntoElement {
    workspace_of(WidgetKind::BitcoinFees, None)
}

/// One saved without its projected blocks.
#[component]
fn Brief() -> impl IntoElement {
    workspace_of(
        WidgetKind::BitcoinFees,
        Some(json!({ "showBlocks": false })),
    )
}

/// Two showing the fee market, in one pane.
#[component]
fn Twice() -> impl IntoElement {
    tabbed(WidgetKind::BitcoinFees, WidgetKind::BitcoinFees)
}

/// One behind a Bitcoin Mempool in the same pane.
#[component]
fn Behind() -> impl IntoElement {
    tabbed(WidgetKind::BitcoinFees, WidgetKind::BitcoinMempool)
}

/// Whether the part `id` of the widget reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:bitcoin-fees-{id} >> text:{read}"))
        .unwrap()
}

#[test]
fn the_widget_shows_the_rates_the_backlog_and_the_projected_blocks() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Watching>(),
        testing::routes(Mood::Well),
    );

    // The recommended rates, their fractions kept.
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    for (tier, rate) in [
        ("fastest", "1"),
        ("half-hour", "0.5"),
        ("economy", "0.2"),
        ("minimum", "0.1"),
    ] {
        assert!(reads(&app, &format!("rate-{tier}-value"), rate), "{tier}");
    }
    assert!(reads(&app, "rate-fastest", "FASTEST"));
    assert!(reads(&app, "rate-fastest", "sat/vB"));
    assert!(app.screen().matches("label:Hour: 0.235").unwrap());

    // What waits.
    app.wait_for("id:bitcoin-fees-waiting-count-value >> text:102,949")
        .unwrap();
    assert!(reads(&app, "waiting-size-value", "39.10 MvB"));
    assert!(reads(&app, "waiting-size", "40 blocks"));
    assert!(reads(&app, "waiting-fees-value", "0.0593 BTC"));
    assert!(reads(&app, "waiting-next-block-value", "791,090 sats"));
    assert!(reads(&app, "waiting-next-block", "median 0.236"));

    // The projected blocks, the next one first.
    for shown in ["~10m", "0.234 – 30.2", "5,344", "997.9 kvB"] {
        assert!(reads(&app, "block-0", shown), "{shown}");
    }
    assert!(reads(&app, "block-1", "~20m"));
    for shown in ["Later", "0.12", "0.1 – 0.175", "0.0384 BTC", "32.14 MvB"] {
        assert!(reads(&app, "block-2", shown), "{shown}");
    }
    assert!(!app.screen().matches("id:bitcoin-fees-block-3").unwrap());
    // The view that scrolls them sideways holds the last row, its line
    // included.
    let nodes = app.screen().layout_nodes();
    let node = |id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap()
    };
    let bottom =
        |node: &nsh_testing::LayoutNode| node.bounds.origin.y.0 + node.bounds.size.height.0;
    let mut sideways = node("bitcoin-fees-blocks");
    while !sideways
        .scroll
        .as_ref()
        .is_some_and(|scroll| scroll.horizontal)
    {
        sideways = nodes
            .iter()
            .find(|node| node.id == sideways.parent)
            .unwrap();
    }
    assert!(bottom(node("bitcoin-fees-block-2")) <= bottom(sideways));

    // When the rates are from, and whose they are.
    assert!(reads(
        &app,
        "summary",
        "Fee rates in sat/vB · as of Dec 20 09:32"
    ));
    assert!(reads(&app, "credit", "mempool.space"));
    assert!(!app.shows(LOADING) && !app.shows(NO_BLOCKS));
    assert!(!app.shows("Could not load") && !app.shows("mempool.space is not answering"));

    // One request each.
    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(requests, ["/v1/bitcoin/fees", "/v1/bitcoin/mempool"]);

    // The credit opens mempool.space.
    app.press("label:Open mempool.space").unwrap();
    app.wait_until("the credit's page to open", WAIT, |screen| {
        !screen.opened_urls().is_empty()
    })
    .unwrap();
    assert_eq!(app.screen().opened_urls(), ["https://mempool.space"]);
}

#[test]
fn the_projected_blocks_are_hidden_and_shown_from_the_settings_panel() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Brief>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    assert!(!app.screen().matches("id:bitcoin-fees-blocks").unwrap());
    assert!(app.screen().matches("id:bitcoin-fees-waiting").unwrap());

    app.press("Widget settings").unwrap();
    app.wait_for("id:bitcoin-fees-settings").unwrap();
    app.press("id:bitcoin-fees-settings >> label:Projected Blocks")
        .unwrap();
    app.wait_for("id:bitcoin-fees-block-0 >> text:~10m")
        .unwrap();
    app.press("id:bitcoin-fees-settings >> label:Projected Blocks")
        .unwrap();
    app.wait_for_gone("id:bitcoin-fees-blocks", WAIT).unwrap();
    app.press("label:Close Bitcoin Fees settings").unwrap();
    app.wait_for_gone("id:bitcoin-fees-settings", WAIT).unwrap();
}

#[test]
fn a_stale_copy_is_shown_with_a_hint_and_no_copy_says_why() {
    // Ferris's last good copy: everything shows, under a hint.
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Watching>(),
        testing::routes(Mood::Stale),
    );
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    app.wait_for("id:bitcoin-fees-warning >> text:mempool.space is not answering: showing the last fee rates and mempool Lattice's backend has.")
        .unwrap();
    assert!(reads(&app, "waiting-count-value", "102,949"));
    assert!(reads(&app, "block-0", "~10m"));

    // No copy at all: dashes, and what Ferris said.
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Watching>(),
        testing::routes(Mood::Limited),
    );
    app.wait_for("id:bitcoin-fees-warning").unwrap();
    app.wait_until("the warning", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.contains("Could not load the fee rates"))
    })
    .unwrap();
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("mempool.space's request budget is spent"))
    );
    assert!(reads(&app, "rate-hour-value", NONE));
    assert!(reads(&app, "waiting-count-value", NONE));
    assert!(!app.shows(LOADING));
}

#[test]
fn the_rates_are_asked_again_every_half_minute() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Watching>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    assert_eq!(asked_times(&network, "/v1/bitcoin/fees"), 1);
    assert_eq!(asked_times(&network, "/v1/bitcoin/mempool"), 1);

    // Not before its time.
    app.run_for(Duration::from_secs(20)).unwrap();
    assert_eq!(asked_times(&network, "/v1/bitcoin/fees"), 1);
    app.run_for(Duration::from_secs(15)).unwrap();
    assert_eq!(asked_times(&network, "/v1/bitcoin/fees"), 2);
    assert_eq!(asked_times(&network, "/v1/bitcoin/mempool"), 2);
    app.run_for(Duration::from_secs(30)).unwrap();
    assert_eq!(asked_times(&network, "/v1/bitcoin/fees"), 3);
}

#[test]
fn a_hidden_widget_keeps_its_watch_and_shows_what_came_once_revealed() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Behind>(),
        testing::routes(Mood::Well),
    );

    // The mempool's tab shows; the fees behind it asked for its data all
    // the same.
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    app.wait_until("the hidden widget's requests", WAIT, |_| {
        asked_times(&network, "/v1/bitcoin/fees") == 1
            && asked_times(&network, "/v1/bitcoin/mempool") == 1
    })
    .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(!app.shows("0.235"));

    // Revealed, it reads what came meanwhile, with nothing asked again.
    app.press("id:pane-tab-1-1").unwrap();
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    assert_eq!(asked_times(&network, "/v1/bitcoin/fees"), 1);
}

#[test]
fn two_widgets_share_one_request() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Twice>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    app.press("id:pane-tab-1-1").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(requests, ["/v1/bitcoin/fees", "/v1/bitcoin/mempool"]);
}
