use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{self, EMPTY, LOADING, Readout, UNAVAILABLE},
    settings::{BitcoinMempoolSettings, DEFAULT_PERIOD, Measure},
    view,
};
use crate::{
    data::ferris::bitcoin::{MempoolHistory, Period},
    format,
    widgets::{
        WidgetKind,
        common::{
            bitcoin::testing::{
                self, Mood, VSIZE_DAY_AGO, VSIZE_HOURS_AGO, VSIZE_LONG_AGO, VSIZE_NOW,
            },
            choice::Choice,
            ferris_bench::{asked, asked_times, start, start_manual, tabbed, workspace_of},
            figures::NONE,
            plot::Times,
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: the backlog over a day, with the grid.
    let defaults = BitcoinMempoolSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.period(), defaults.measure()),
        (Period::H24, Measure::Backlog)
    );
    assert_eq!(DEFAULT_PERIOD, Period::H24);
    assert!(defaults.grid());
    let written = json!({ "period": "24h", "measure": "vsize", "showGrid": true });
    assert_eq!(BitcoinMempoolSettings::from(written), defaults);

    // Each choice under its id.
    let saved = json!({ "period": "1w", "measure": "minFee", "showGrid": false });
    let settings = BitcoinMempoolSettings::from(saved.clone());
    assert_eq!(
        (settings.period(), settings.measure()),
        (Period::W1, Measure::MinFee)
    );
    assert!(!settings.grid());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_period(Period::H24)
                .with_measure(Measure::Backlog)
                .with_grid(true)
        )
        .unwrap(),
        json!({})
    );

    // What it does not know, of the wrong type, or a period the history
    // does not take (three days) is the default.
    let damaged = BitcoinMempoolSettings::from(json!({
        "period": "3d", "measure": 7, "showGrid": "no",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(
        BitcoinMempoolSettings::from(json!({ "period": "5y", "measure": "fees" })),
        defaults
    );
    assert_eq!(BitcoinMempoolSettings::from(json!("1w")), defaults);
    assert_eq!(defaults.clone().with_period(Period::D3), defaults);
    assert!(
        Measure::ALL
            .iter()
            .all(|measure| Measure::from_id(measure.id()) == Some(*measure))
    );
}

/// A history as Ferris sends a day's: a point a minute, newest first as
/// mempool.space has them, one with a member missing and one of the wrong
/// type.
fn history() -> MempoolHistory {
    MempoolHistory::read(&json!({
        "source": "mempool.space", "sourceUrl": "https://mempool.space/graphs/mempool",
        "fetchedAt": 1_797_759_126_700_u64, "stale": false, "period": "24h",
        "points": [
            { "timestamp": 1_797_758_698_000_u64, "count": 104_640, "vsize": 39_651_989,
              "vbytesPerSecond": 567, "minFee": 0.1, "totalFee": 6_027_355 },
            { "timestamp": 1_797_758_638_000_u64, "count": 104_508, "vsize": "many",
              "vbytesPerSecond": 513, "minFee": 0.1 },
            { "timestamp": 1_797_758_578_000_u64, "count": null, "vsize": 44_000_000,
              "vbytesPerSecond": 640, "minFee": 0.1 },
            { "timestamp": 1_797_672_298_000_u64, "count": 109_029, "vsize": 49_801_778,
              "vbytesPerSecond": 884, "minFee": 0.105 },
        ],
        "feeLevels": [],
    }))
    .unwrap()
}

#[test]
fn a_measure_plots_the_points_that_say_it_and_reads_how_far_it_moved() {
    let history = history();

    // The backlog: a bar a point that has one, oldest first, whole
    // seconds, one value each.
    let backlog = session::bars_of(&history, Measure::Backlog);
    let read: Vec<(f64, f64)> = backlog.iter().map(|bar| (bar.time, bar.close)).collect();
    assert_eq!(
        read,
        [
            (1_797_672_298.0, 49_801_778.0),
            (1_797_758_578.0, 44_000_000.0),
            (1_797_758_698.0, 39_651_989.0),
        ]
    );
    assert!(
        backlog
            .iter()
            .all(|bar| bar.open == bar.close && bar.high == bar.low)
    );
    // Another measure skips other points.
    let counts = session::bars_of(&history, Measure::Count);
    assert_eq!(counts.len(), 3);
    assert_eq!(counts[1].close, 104_508.0);
    assert_eq!(session::bars_of(&history, Measure::Inflow).len(), 4);

    // The latest figure in its unit, and how far it moved over the period.
    let readout = Readout::of(Measure::Backlog, &backlog);
    assert_eq!(readout.value, "39.65 MvB");
    assert_eq!(
        readout.change,
        format::signed_percent((39_651_989.0 - 49_801_778.0) / 49_801_778.0)
    );
    assert_eq!(readout.change, "-20.38%");
    assert_eq!(readout.points, 3);
    assert_eq!(Readout::of(Measure::Count, &counts).value, "104,640 txs");
    let inflow = session::bars_of(&history, Measure::Inflow);
    assert_eq!(Readout::of(Measure::Inflow, &inflow).value, "567 vB/s");
    // A fee rate keeps its fraction.
    let floor = session::bars_of(&history, Measure::MinFee);
    let readout = Readout::of(Measure::MinFee, &floor);
    assert_eq!(
        (readout.value.as_str(), readout.change.as_str()),
        ("0.1 sat/vB", "-4.76%")
    );
    // One point or none: no change.
    let lone = Readout::of(Measure::Backlog, &backlog[..1]);
    assert_eq!(
        (lone.value.as_str(), lone.change.as_str()),
        ("49.80 MvB", NONE)
    );
    let nothing = Readout::of(Measure::Backlog, &[]);
    assert_eq!(
        (
            nothing.value.as_str(),
            nothing.change.as_str(),
            nothing.points
        ),
        (NONE, NONE, 0)
    );

    // Points minutes or hours apart are named by day and time, days by
    // their date.
    assert_eq!(view::times_of(Period::H24), Times::DayTime);
    assert_eq!(view::times_of(Period::M1), Times::DayTime);
    assert_eq!(view::times_of(Period::M3), Times::Date);
    assert_eq!(view::times_of(Period::All), Times::Date);
}

/// One charting the backlog over a day.
#[component]
fn Charting() -> impl IntoElement {
    workspace_of(WidgetKind::BitcoinMempool, None)
}

/// One saved charting the transactions over a year.
#[component]
fn Yearly() -> impl IntoElement {
    workspace_of(
        WidgetKind::BitcoinMempool,
        Some(json!({ "period": "1y", "measure": "count" })),
    )
}

/// Two charting the same period, in one pane.
#[component]
fn Twice() -> impl IntoElement {
    tabbed(WidgetKind::BitcoinMempool, WidgetKind::BitcoinMempool)
}

/// One behind a Bitcoin Fees in the same pane.
#[component]
fn Behind() -> impl IntoElement {
    tabbed(WidgetKind::BitcoinMempool, WidgetKind::BitcoinFees)
}

/// Whether the part `id` of the widget reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:bitcoin-mempool-{id} >> text:{read}"))
        .unwrap()
}

/// How far the stubbed backlog moved to now from `began`, as the widget
/// writes it.
fn moved_from(began: f64) -> String {
    format::signed_percent((VSIZE_NOW - began) / began)
}

#[test]
fn the_plot_shows_the_period_and_the_measure_its_badges_pick() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Well),
    );

    // The backlog over a day by default: its latest figure and how far it
    // moved since the period began.
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    assert!(reads(&app, "value", "Backlog"));
    assert!(reads(&app, "period", "24H"));
    assert!(reads(&app, "measure", "Backlog"));
    assert!(
        reads(&app, "change", &moved_from(VSIZE_DAY_AGO)),
        "{}",
        moved_from(VSIZE_DAY_AGO)
    );
    assert!(reads(&app, "summary", "5 points · as of Dec 20 09:32"));
    assert!(reads(&app, "credit", "mempool.space"));
    assert!(!app.shows(LOADING) && !app.shows(EMPTY) && !app.shows(UNAVAILABLE));
    assert!(!app.shows("mempool.space is not answering"));
    assert_eq!(asked(&network), ["/v1/bitcoin/mempool/history?period=24h"]);

    // Another measure is read off the same reply.
    app.press("id:bitcoin-mempool-measure").unwrap();
    app.wait_for("id:bitcoin-mempool-measure-menu").unwrap();
    app.press("id:bitcoin-mempool-measure-count").unwrap();
    app.wait_for_gone("id:bitcoin-mempool-measure-menu", WAIT)
        .unwrap();
    app.wait_for("id:bitcoin-mempool-value >> text:104,640 txs")
        .unwrap();
    assert!(reads(&app, "value", "Transactions"));
    assert_eq!(asked(&network), ["/v1/bitcoin/mempool/history?period=24h"]);

    // Another period is another request.
    app.press("id:bitcoin-mempool-measure").unwrap();
    app.press("id:bitcoin-mempool-measure-vsize").unwrap();
    app.press("id:bitcoin-mempool-period").unwrap();
    app.wait_for("id:bitcoin-mempool-period-menu").unwrap();
    // Every period the history takes, and not the one it does not.
    assert!(
        app.screen()
            .matches("id:bitcoin-mempool-period-all")
            .unwrap()
    );
    assert!(
        !app.screen()
            .matches("id:bitcoin-mempool-period-3d")
            .unwrap()
    );
    app.press("id:bitcoin-mempool-period-2h").unwrap();
    app.wait_for_gone("id:bitcoin-mempool-period-menu", WAIT)
        .unwrap();
    app.wait_for(&format!(
        "id:bitcoin-mempool-change >> text:{}",
        moved_from(VSIZE_HOURS_AGO)
    ))
    .unwrap();
    assert!(reads(&app, "period", "2H"));
    assert_eq!(
        asked(&network),
        [
            "/v1/bitcoin/mempool/history?period=24h",
            "/v1/bitcoin/mempool/history?period=2h"
        ]
    );

    // And from the settings panel: a month.
    app.press("Widget settings").unwrap();
    app.wait_for("id:bitcoin-mempool-settings").unwrap();
    app.press("id:bitcoin-mempool-settings >> label:Period")
        .unwrap();
    app.press("role:option[1M]").unwrap();
    app.wait_for(&format!(
        "id:bitcoin-mempool-change >> text:{}",
        moved_from(VSIZE_LONG_AGO)
    ))
    .unwrap();
    app.press("label:Close Bitcoin Mempool settings").unwrap();
    app.wait_for_gone("id:bitcoin-mempool-settings", WAIT)
        .unwrap();
    assert_eq!(
        asked_times(&network, "/v1/bitcoin/mempool/history?period=1m"),
        1
    );

    // The credit opens mempool.space's own chart.
    app.press("label:Open mempool.space").unwrap();
    app.wait_until("the credit's page to open", WAIT, |screen| {
        !screen.opened_urls().is_empty()
    })
    .unwrap();
    assert_eq!(
        app.screen().opened_urls(),
        ["https://mempool.space/graphs/mempool"]
    );
}

#[test]
fn a_saved_period_and_measure_are_charted_as_saved() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Yearly>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-mempool-value >> text:104,640 txs")
        .unwrap();
    assert!(reads(&app, "period", "1Y"));
    assert!(reads(&app, "measure", "Transactions"));
    assert_eq!(asked(&network), ["/v1/bitcoin/mempool/history?period=1y"]);
}

#[test]
fn a_stale_copy_is_shown_with_a_hint_and_no_copy_says_why() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Stale),
    );
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    app.wait_for("id:bitcoin-mempool-warning >> text:mempool.space is not answering: showing the last mempool history Lattice's backend has.")
        .unwrap();

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Limited),
    );
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Could not load the mempool history")
                && text.contains("mempool.space's request budget is spent"))
    );
    assert!(reads(&app, "value", NONE));
}

#[test]
fn a_day_is_asked_again_every_minute_and_a_longer_period_every_ten() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    const DAY: &str = "/v1/bitcoin/mempool/history?period=24h";
    assert_eq!(asked_times(&network, DAY), 1);
    app.run_for(Duration::from_secs(45)).unwrap();
    assert_eq!(asked_times(&network, DAY), 1);
    app.run_for(Duration::from_secs(20)).unwrap();
    assert_eq!(asked_times(&network, DAY), 2);

    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Yearly>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-mempool-value >> text:104,640 txs")
        .unwrap();
    const YEAR: &str = "/v1/bitcoin/mempool/history?period=1y";
    app.run_for(Duration::from_secs(9 * 60)).unwrap();
    assert_eq!(asked_times(&network, YEAR), 1);
    app.run_for(Duration::from_secs(70)).unwrap();
    assert_eq!(asked_times(&network, YEAR), 2);
}

#[test]
fn two_widgets_share_one_request_and_a_hidden_one_draws_once_revealed() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Twice>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    app.press("id:pane-tab-1-1").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    assert_eq!(asked(&network), ["/v1/bitcoin/mempool/history?period=24h"]);

    // Behind another tab it asks for its data all the same.
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Behind>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-fees-rate-hour-value >> text:0.235")
        .unwrap();
    app.wait_until("the hidden widget's request", WAIT, |_| {
        asked_times(&network, "/v1/bitcoin/mempool/history?period=24h") == 1
    })
    .unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    assert!(!app.shows("39.65 MvB"));
    // Revealed, it draws what came meanwhile, with nothing asked again.
    app.press("id:pane-tab-1-1").unwrap();
    app.wait_for("id:bitcoin-mempool-value >> text:39.65 MvB")
        .unwrap();
    assert_eq!(
        asked_times(&network, "/v1/bitcoin/mempool/history?period=24h"),
        1
    );
}
