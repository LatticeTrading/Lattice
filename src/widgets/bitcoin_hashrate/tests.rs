use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{self, EMPTY, EpochBoard, EpochFigure, LOADING, Readout, UNAVAILABLE},
    settings::{BitcoinHashrateSettings, DEFAULT_PERIOD, Measure},
    view,
};
use crate::{
    data::ferris::bitcoin::{Epoch, Hashrate, Period},
    format,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            bitcoin::testing::{self, HASHRATE_STEP, LATEST_HASHRATE, Mood, hashrate_days},
            choice::Choice,
            ferris_bench::{asked, asked_times, start, start_manual, tabbed, workspace_of},
            figures::{NONE, Sign},
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: the hashrate over a year, the epoch, the grid.
    let defaults = BitcoinHashrateSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.period(), defaults.measure()),
        (Period::Y1, Measure::Hashrate)
    );
    assert_eq!(DEFAULT_PERIOD, Period::Y1);
    assert!(defaults.epoch() && defaults.grid());
    let written = json!({
        "period": "1y", "measure": "hashrate", "showEpoch": true, "showGrid": true,
    });
    assert_eq!(BitcoinHashrateSettings::from(written), defaults);

    // Each choice under its id.
    let saved = json!({
        "period": "all", "measure": "difficulty", "showEpoch": false, "showGrid": false,
    });
    let settings = BitcoinHashrateSettings::from(saved.clone());
    assert_eq!(
        (settings.period(), settings.measure()),
        (Period::All, Measure::Difficulty)
    );
    assert!(!settings.epoch() && !settings.grid());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_period(Period::Y1)
                .with_measure(Measure::Hashrate)
                .with_epoch(true)
                .with_grid(true)
        )
        .unwrap(),
        json!({})
    );

    // What it does not know, of the wrong type, or a period the hashrate
    // does not take (a day, a week) is the default.
    let damaged = BitcoinHashrateSettings::from(json!({
        "period": "24h", "measure": null, "showEpoch": 0, "showGrid": "no",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(BitcoinHashrateSettings::from(json!(["3m"])), defaults);
    assert_eq!(defaults.clone().with_period(Period::W1), defaults);
    assert!(
        Measure::ALL
            .iter()
            .all(|measure| Measure::from_id(measure.id()) == Some(*measure))
    );
}

const DAY: f64 = 86_400_000.0;

/// Ten days of hashrate with a retarget on the fourth and the eighth, as
/// Ferris sends it.
fn hashrate() -> Hashrate {
    let hashrates: Vec<_> = (0..10)
        .map(|day| json!([f64::from(day) * DAY, 8.0e20 + f64::from(day) * 1.0e19]))
        .collect();
    Hashrate::read(&json!({
        "source": "mempool.space",
        "sourceUrl": "https://mempool.space/graphs/mining/hashrate-difficulty",
        "fetchedAt": 1_797_759_126_700_u64, "stale": false, "period": "1m",
        "currentHashrate": 9.218_451_765_141_103e20,
        "currentDifficulty": 134_676_186_573_113.9,
        "hashrates": hashrates,
        "difficulty": [
            { "timestamp": 3.5 * DAY, "height": 977_760,
              "difficulty": 1.5e14, "changePercent": 25.0 },
            { "timestamp": 7.5 * DAY, "height": 979_776,
              "difficulty": 1.35e14, "changePercent": -10.0 },
        ],
    }))
    .unwrap()
}

#[test]
fn a_measure_plots_a_point_a_day_and_reads_how_far_it_moved() {
    let hashrate = hashrate();

    // The hashrate: a bar a day.
    let bars = session::bars_of(&hashrate, Measure::Hashrate);
    assert_eq!(bars.len(), 10);
    assert_eq!((bars[0].time, bars[0].close), (0.0, 8.0e20));
    let readout = Readout::of(Measure::Hashrate, &bars);
    assert_eq!(
        (
            readout.value.as_str(),
            readout.change.as_str(),
            readout.sign
        ),
        ("890.0 EH/s", "+11.25%", Sign::Up)
    );

    // The difficulty: each day at what the last retarget before it set,
    // the days before the first at what that one moved it from.
    let steps: Vec<f64> = session::bars_of(&hashrate, Measure::Difficulty)
        .iter()
        .map(|bar| bar.close)
        .collect();
    assert_eq!(steps.len(), 10);
    assert!(steps[..4].iter().all(|step| (step - 1.2e14).abs() < 1.0));
    assert!(steps[4..8].iter().all(|step| *step == 1.5e14));
    assert!(steps[8..].iter().all(|step| *step == 1.35e14));
    let readout = Readout::of(
        Measure::Difficulty,
        &session::bars_of(&hashrate, Measure::Difficulty),
    );
    assert_eq!(
        (
            readout.value.as_str(),
            readout.change.as_str(),
            readout.sign
        ),
        ("135.0T", "+12.50%", Sign::Up)
    );

    // No retarget inside the period: the difficulty now, all along.
    let flat = Hashrate {
        retargets: Vec::new(),
        ..hashrate.clone()
    };
    let bars = session::bars_of(&flat, Measure::Difficulty);
    assert!(bars.iter().all(|bar| bar.close == 134_676_186_573_113.9));
    let readout = Readout::of(Measure::Difficulty, &bars);
    assert_eq!(
        (
            readout.value.as_str(),
            readout.change.as_str(),
            readout.sign
        ),
        ("134.7T", "0.00%", Sign::Flat)
    );
    // Nothing known of it: nothing plotted.
    let unknown = Hashrate {
        current_difficulty: None,
        ..flat
    };
    assert!(session::bars_of(&unknown, Measure::Difficulty).is_empty());
    let nothing = Readout::of(Measure::Hashrate, &[]);
    assert_eq!(
        (
            nothing.value.as_str(),
            nothing.change.as_str(),
            nothing.sign
        ),
        (NONE, NONE, Sign::Flat)
    );

    // What the strip says of it.
    assert_eq!(
        view::summary(&hashrate, ClockPrefs::default()),
        "921.8 EH/s · difficulty 134.7T · as of Dec 20 09:32"
    );
    assert_eq!(
        view::summary(
            &Hashrate::read(&json!({ "hashrates": [] })).unwrap(),
            ClockPrefs::default()
        ),
        ""
    );
}

#[test]
fn the_epoch_reads_how_far_it_is_and_what_the_next_retarget_brings() {
    // As mempool.space had it on 2026-12-20.
    let epoch = Epoch::read(&json!({
        "progressPercent": 56.101_190_476_190_474,
        "estimatedChangePercent": -2.878_052_756_435_834,
        "estimatedRetargetAt": 1_798_306_345_510_u64,
        "remainingBlocks": 885,
        "remainingTimeMs": 547_218_510_u64,
        "previousChangePercent": -7.176_806_430_652_192,
        "previousRetargetAt": 1_797_059_800_000_u64,
        "nextRetargetHeight": 981_792,
        "avgBlockTimeMs": 618_326,
    }))
    .unwrap();
    let board = EpochBoard::of(Some(&epoch));
    assert!((board.progress.unwrap() - 0.561_011_9).abs() < 1e-6);
    assert_eq!(board.progress_text, "56.1% · 885 blocks left");
    let utc = ClockPrefs::default();
    let read = |figure: EpochFigure| {
        let cell = board.cell(figure).unwrap();
        (cell.text.clone(), board.note(figure, utc), cell.sign)
    };
    assert_eq!(
        read(EpochFigure::Estimate),
        ("-2.88%".to_owned(), "at 981,792".to_owned(), Sign::Down)
    );
    assert_eq!(
        read(EpochFigure::Due),
        ("6d 8h".to_owned(), "Dec 26 17:32".to_owned(), Sign::Flat)
    );
    assert_eq!(
        read(EpochFigure::Previous),
        ("-7.18%".to_owned(), String::new(), Sign::Down)
    );
    assert_eq!(
        read(EpochFigure::BlockTime),
        ("10m 18s".to_owned(), "target 10m".to_owned(), Sign::Flat)
    );

    // Its last block, and a retarget up.
    let ending = Epoch::read(&json!({
        "progressPercent": 99.95, "remainingBlocks": 1, "estimatedChangePercent": 3.2,
    }))
    .unwrap();
    let board = EpochBoard::of(Some(&ending));
    assert_eq!(board.progress_text, "99.9% · 1 block left");
    let estimate = board.cell(EpochFigure::Estimate).unwrap();
    assert_eq!(
        (estimate.text.as_str(), estimate.sign),
        ("+3.20%", Sign::Up)
    );

    // Nothing came: dashes.
    let board = EpochBoard::of(None);
    assert_eq!(board.progress, None);
    assert_eq!(board.progress_text, NONE);
    assert!(board.cells.iter().all(|cell| cell.text == NONE));
    assert_eq!(board.note(EpochFigure::Due, utc), "");
    assert_eq!(board.cells.len(), EpochFigure::ALL.len());
    // A member of the wrong type is no figure, the rest still read.
    let damaged = Epoch::read(&json!({
        "progressPercent": "half", "remainingBlocks": 3, "avgBlockTimeMs": null,
    }))
    .unwrap();
    let board = EpochBoard::of(Some(&damaged));
    assert_eq!(board.progress, None);
    assert_eq!(board.progress_text, "3 blocks left");
    assert_eq!(board.cell(EpochFigure::BlockTime).unwrap().text, NONE);
}

/// One charting the hashrate over a year.
#[component]
fn Charting() -> impl IntoElement {
    workspace_of(WidgetKind::BitcoinHashrate, None)
}

/// One saved charting the difficulty over three months, without the epoch.
#[component]
fn Plain() -> impl IntoElement {
    workspace_of(
        WidgetKind::BitcoinHashrate,
        Some(json!({ "period": "3m", "measure": "difficulty", "showEpoch": false })),
    )
}

/// Two charting the same period, in one pane.
#[component]
fn Twice() -> impl IntoElement {
    tabbed(WidgetKind::BitcoinHashrate, WidgetKind::BitcoinHashrate)
}

/// Whether the part `id` of the widget reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:bitcoin-hashrate-{id} >> text:{read}"))
        .unwrap()
}

/// How far the stubbed hashrate rose over `period`, as the widget writes
/// it.
fn rose_over(period: &str) -> String {
    let began = LATEST_HASHRATE - (hashrate_days(period) - 1) as f64 * HASHRATE_STEP;
    format::signed_percent((LATEST_HASHRATE - began) / began)
}

#[test]
fn the_plot_shows_the_hashrate_and_the_epoch_under_way() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Well),
    );

    // The hashrate over a year by default: its latest day's and how far it
    // rose.
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    assert!(reads(&app, "value", "Hashrate"));
    assert!(reads(&app, "period", "1Y"));
    assert!(reads(&app, "measure", "Hashrate"));
    assert!(
        reads(&app, "change", &rose_over("1y")),
        "{}",
        rose_over("1y")
    );
    assert!(reads(
        &app,
        "summary",
        "921.8 EH/s · difficulty 134.7T · as of Dec 20 09:32"
    ));
    assert!(!app.shows(LOADING) && !app.shows(EMPTY) && !app.shows(UNAVAILABLE));

    // The epoch under way.
    app.wait_for("id:bitcoin-hashrate-progress >> text:56.1% · 885 blocks left")
        .unwrap();
    assert!(
        app.screen()
            .matches("label:Difficulty epoch: 56.1% · 885 blocks left")
            .unwrap()
    );
    assert!(reads(&app, "estimate-value", "-2.88%"));
    assert!(reads(&app, "estimate", "at 981,792"));
    assert!(reads(&app, "due-value", "6d 8h"));
    assert!(reads(&app, "due", "Dec 26 17:32"));
    assert!(reads(&app, "previous-value", "-7.18%"));
    assert!(reads(&app, "block-time-value", "10m 18s"));
    // The track is filled as far as the epoch is mined.
    let width = |id: &str| {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("no view `{id}`"))
            .bounds
            .size
            .width
            .0
    };
    let mined = width("bitcoin-hashrate-progress-mined") / width("bitcoin-hashrate-progress-track");
    assert!((mined - 0.561).abs() < 0.01, "{mined}");

    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(
        requests,
        [
            "/v1/bitcoin/difficulty-adjustment",
            "/v1/bitcoin/hashrate?period=1y"
        ]
    );

    // The difficulty is read off the same reply.
    app.press("id:bitcoin-hashrate-measure").unwrap();
    app.wait_for("id:bitcoin-hashrate-measure-menu").unwrap();
    app.press("id:bitcoin-hashrate-measure-difficulty").unwrap();
    app.wait_for("id:bitcoin-hashrate-value >> text:134.7T")
        .unwrap();
    assert!(reads(&app, "value", "Difficulty"));
    assert_eq!(asked(&network).len(), 2);

    // Another period is another request; the epoch is not asked again.
    app.press("id:bitcoin-hashrate-measure").unwrap();
    app.press("id:bitcoin-hashrate-measure-hashrate").unwrap();
    app.press("id:bitcoin-hashrate-period").unwrap();
    app.wait_for("id:bitcoin-hashrate-period-menu").unwrap();
    assert!(
        !app.screen()
            .matches("id:bitcoin-hashrate-period-24h")
            .unwrap()
    );
    app.press("id:bitcoin-hashrate-period-3m").unwrap();
    app.wait_for(&format!(
        "id:bitcoin-hashrate-change >> text:{}",
        rose_over("3m")
    ))
    .unwrap();
    assert!(reads(&app, "period", "3M"));
    assert_eq!(asked_times(&network, "/v1/bitcoin/hashrate?period=3m"), 1);
    assert_eq!(
        asked_times(&network, "/v1/bitcoin/difficulty-adjustment"),
        1
    );

    // The settings panel hides the epoch.
    app.press("Widget settings").unwrap();
    app.wait_for("id:bitcoin-hashrate-settings").unwrap();
    app.press("id:bitcoin-hashrate-settings >> label:Difficulty Epoch")
        .unwrap();
    app.wait_for_gone("id:bitcoin-hashrate-epoch", WAIT)
        .unwrap();
    app.press("label:Close Bitcoin Hashrate settings").unwrap();
    app.wait_for_gone("id:bitcoin-hashrate-settings", WAIT)
        .unwrap();

    // The credit opens mempool.space's own chart.
    app.press("label:Open mempool.space").unwrap();
    app.wait_until("the credit's page to open", WAIT, |screen| {
        !screen.opened_urls().is_empty()
    })
    .unwrap();
    assert_eq!(
        app.screen().opened_urls(),
        ["https://mempool.space/graphs/mining/hashrate-difficulty"]
    );
}

#[test]
fn a_saved_period_and_measure_are_charted_as_saved() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Plain>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-hashrate-value >> text:134.7T")
        .unwrap();
    assert!(reads(&app, "period", "3M"));
    assert!(reads(&app, "measure", "Difficulty"));
    assert!(!app.screen().matches("id:bitcoin-hashrate-epoch").unwrap());
    assert_eq!(asked_times(&network, "/v1/bitcoin/hashrate?period=3m"), 1);
}

#[test]
fn a_stale_copy_is_shown_with_a_hint_and_no_copy_says_why() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Stale),
    );
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.wait_for("id:bitcoin-hashrate-warning >> text:mempool.space is not answering: showing the last hashrate and difficulty epoch Lattice's backend has.")
        .unwrap();
    assert!(reads(&app, "due-value", "6d 8h"));

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Limited),
    );
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Could not load the hashrate")
                && text.contains("Could not load the difficulty epoch")
                && text.contains("mempool.space's request budget is spent"))
    );
    assert!(reads(&app, "value", NONE));
    assert!(reads(&app, "due-value", NONE));
}

#[test]
fn a_hidden_epoch_is_neither_asked_for_nor_warned_of() {
    const EPOCH: &str = "/v1/bitcoin/difficulty-adjustment";
    let warned = |app: &Headless, what: &str| {
        app.screen()
            .texts()
            .iter()
            .any(|text| text.contains(&format!("Could not load the {what}")))
    };
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Plain>(),
        testing::routes(Mood::Limited),
    );
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(warned(&app, "hashrate"));
    assert!(!warned(&app, "difficulty epoch"));
    assert_eq!(asked_times(&network, EPOCH), 0);

    // Shown from the settings panel, it is asked for, and its failure
    // said.
    app.press("Widget settings").unwrap();
    app.wait_for("id:bitcoin-hashrate-settings").unwrap();
    app.press("id:bitcoin-hashrate-settings >> label:Difficulty Epoch")
        .unwrap();
    app.wait_until("the epoch's failure to be said", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.contains("Could not load the difficulty epoch"))
    })
    .unwrap();
    assert_eq!(asked_times(&network, EPOCH), 1);

    // Hidden again, it is let go and no longer warned of.
    app.press("id:bitcoin-hashrate-settings >> label:Difficulty Epoch")
        .unwrap();
    app.wait_until("the epoch's warning to go", WAIT, |screen| {
        !screen
            .texts()
            .iter()
            .any(|text| text.contains("difficulty epoch"))
    })
    .unwrap();
    assert!(warned(&app, "hashrate"));
}

#[test]
fn the_epoch_is_asked_again_every_minute_and_the_hashrate_every_ten() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.wait_for("id:bitcoin-hashrate-due-value >> text:6d 8h")
        .unwrap();
    const EPOCH: &str = "/v1/bitcoin/difficulty-adjustment";
    const YEAR: &str = "/v1/bitcoin/hashrate?period=1y";
    assert_eq!(
        (asked_times(&network, EPOCH), asked_times(&network, YEAR)),
        (1, 1)
    );
    app.run_for(Duration::from_secs(65)).unwrap();
    assert_eq!(
        (asked_times(&network, EPOCH), asked_times(&network, YEAR)),
        (2, 1)
    );
    app.run_for(Duration::from_secs(9 * 60)).unwrap();
    assert_eq!(asked_times(&network, YEAR), 2);
    assert_eq!(asked_times(&network, EPOCH), 11);
}

#[test]
fn two_widgets_share_their_requests() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Twice>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.press("id:pane-tab-1-1").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.wait_for("id:bitcoin-hashrate-due-value >> text:6d 8h")
        .unwrap();
    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(
        requests,
        [
            "/v1/bitcoin/difficulty-adjustment",
            "/v1/bitcoin/hashrate?period=1y"
        ]
    );
}
