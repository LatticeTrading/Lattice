use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{
        DayFigure, EMPTY, EpochBoard, EpochFigure, LOADING, REVENUE_LOADING, REVENUE_UNAVAILABLE,
        UNAVAILABLE, day_cells, span,
    },
    settings::{BitcoinHashrateSettings, Measure},
    view,
};
use crate::{
    data::ferris::bitcoin::{
        DayRewards, Epoch, Hashrate, MiningHistory, MiningSeries, Overview, Period, Revenue,
    },
    format,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            bitcoin::{
                period_plot::{PeriodMeasure, PeriodSettings, Readout},
                testing::{self, HASHRATE_STEP, LATEST_HASHRATE, Mood, hashrate_days},
            },
            choice::Choice,
            ferris_bench::{asked, asked_times, reads, start, start_manual, tabbed, workspace_of},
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
    assert!(defaults.figures() && defaults.grid());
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
    assert!(!settings.figures() && !settings.grid());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_period(Period::Y1)
                .with_measure(Measure::Hashrate)
                .with_figures(true)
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
    let plotted = |measure: Measure, hashrate: &Hashrate| {
        measure.bars(&MiningHistory::Hashrate(hashrate.clone()))
    };

    // The hashrate: a bar a day.
    let bars = plotted(Measure::Hashrate, &hashrate);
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
    let steps: Vec<f64> = plotted(Measure::Difficulty, &hashrate)
        .iter()
        .map(|bar| bar.close)
        .collect();
    assert_eq!(steps.len(), 10);
    assert!(steps[..4].iter().all(|step| (step - 1.2e14).abs() < 1.0));
    assert!(steps[4..8].iter().all(|step| *step == 1.5e14));
    assert!(steps[8..].iter().all(|step| *step == 1.35e14));
    let readout = Readout::of(
        Measure::Difficulty,
        &plotted(Measure::Difficulty, &hashrate),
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
    let bars = plotted(Measure::Difficulty, &flat);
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
    assert!(plotted(Measure::Difficulty, &unknown).is_empty());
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
        view::summary(&MiningHistory::Hashrate(hashrate), ClockPrefs::default()),
        "921.8 EH/s · difficulty 134.7T · as of Dec 20 09:32"
    );
    assert_eq!(
        view::summary(
            &MiningHistory::Hashrate(Hashrate::read(&json!({ "hashrates": [] })).unwrap()),
            ClockPrefs::default()
        ),
        ""
    );
}

#[test]
fn what_miners_earn_plots_in_bitcoin_a_block_and_a_share_moves_in_points() {
    let revenue = MiningHistory::Revenue(
        Revenue::read(&testing::answered("blocks/revenue", "1y").unwrap()).unwrap(),
    );
    let read = |measure: Measure| {
        let bars = measure.bars(&revenue);
        assert_eq!(bars.len(), 365);
        let readout = Readout::of(measure, &bars);
        (readout.value, readout.change, readout.sign)
    };
    let said = |value: &str, change: &str| (value.to_owned(), change.to_owned(), Sign::Down);
    assert_eq!(read(Measure::Revenue), said("3.138 BTC a block", "-0.24%"));
    assert_eq!(read(Measure::Fees), said("0.0125 BTC a block", "-37.50%"));
    // From 0.64% of the reward to 0.40%: 0.24 points, not a third of it.
    assert_eq!(read(Measure::FeeShare), said("0.40%", "-0.24 pts"));
    assert_eq!(
        view::summary(&revenue, ClockPrefs::default()),
        "~50 blocks a point · as of Dec 20 09:32"
    );

    // A measure plots nothing of the other's reply, which it is given until
    // its own comes.
    assert!(Measure::Hashrate.bars(&revenue).is_empty());
    assert!(
        Measure::Fees
            .bars(&MiningHistory::Hashrate(hashrate()))
            .is_empty()
    );
    // A share that began at nothing moved all the same; one point did not.
    let shares = |percents: &[f64]| {
        let points: Vec<_> = percents
            .iter()
            .enumerate()
            .map(|(day, percent)| json!({ "timestamp": day as f64 * DAY, "feeSharePercent": percent }))
            .collect();
        let history = MiningHistory::Revenue(Revenue::read(&json!({ "points": points })).unwrap());
        Readout::of(Measure::FeeShare, &Measure::FeeShare.bars(&history)).change
    };
    assert_eq!(shares(&[0.0, 1.5]), "+1.50 pts");
    assert_eq!(shares(&[1.5]), NONE);
}

#[test]
fn the_day_reads_what_miners_earned_and_what_a_hashrate_did() {
    let rewards = DayRewards::read(&testing::answered("mining/rewards", "").unwrap()).unwrap();
    let now = Overview::read(&testing::answered("overview", "").unwrap()).unwrap();
    let texts = |rewards: Option<&DayRewards>, now: Option<&Overview>| -> Vec<String> {
        day_cells(rewards, now)
            .into_iter()
            .map(|cell| cell.text)
            .collect()
    };
    // 451.69 BTC over 870.2 EH/s.
    assert_eq!(
        texts(Some(&rewards), Some(&now)),
        ["451.69 BTC", "0.37%", "0.0117 BTC", "0.5191 BTC"]
    );
    assert_eq!(day_cells(Some(&rewards), None)[0].note, "144 blocks");
    // Without one of its two figures, what a hashrate earned is not known.
    assert_eq!(
        texts(Some(&rewards), None),
        ["451.69 BTC", "0.37%", "0.0117 BTC", NONE]
    );
    assert_eq!(texts(None, Some(&now)), [NONE; 4]);
    assert_eq!(texts(None, None).len(), DayFigure::ALL.len());
}

#[test]
fn only_the_plotted_measures_figures_show() {
    let settings = BitcoinHashrateSettings::default();
    let shown = |settings: &BitcoinHashrateSettings| {
        [MiningSeries::Hashrate, MiningSeries::Revenue].map(|series| settings.figures_of(series))
    };
    assert_eq!(shown(&settings), [true, false]);
    let fees = settings.with_measure(Measure::Fees);
    assert_eq!(shown(&fees), [false, true]);
    assert_eq!(shown(&fees.with_figures(false)), [false, false]);
}

#[test]
fn a_stretch_of_time_reads_in_its_two_largest_units() {
    assert_eq!(span(618_326.0), "10m 18s");
    assert_eq!(span(547_218_510.0), "6d 8h");
    assert_eq!(span(11_520_000.0), "3h 12m");
    assert_eq!(span(42_000.0), "42s");
    assert_eq!(span(-1.0), NONE);
}

#[test]
fn the_epoch_reads_how_far_it_is_and_what_the_next_retarget_brings() {
    // The stubbed epoch under way.
    let epoch = Epoch::read(&testing::answered("difficulty-adjustment", "").unwrap()).unwrap();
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

/// One saved charting what miners earn.
#[component]
fn Earning() -> impl IntoElement {
    workspace_of(
        WidgetKind::BitcoinHashrate,
        Some(json!({ "measure": "revenue" })),
    )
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
    assert!(reads(&app, "bitcoin-hashrate-value", "Hashrate"));
    assert!(reads(&app, "bitcoin-hashrate-period", "1Y"));
    assert!(reads(&app, "bitcoin-hashrate-measure", "Hashrate"));
    assert!(
        reads(&app, "bitcoin-hashrate-change", &rose_over("1y")),
        "{}",
        rose_over("1y")
    );
    assert!(reads(
        &app,
        "bitcoin-hashrate-summary",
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
    assert!(reads(&app, "bitcoin-hashrate-estimate-value", "-2.88%"));
    assert!(reads(&app, "bitcoin-hashrate-estimate", "at 981,792"));
    assert!(reads(&app, "bitcoin-hashrate-due-value", "6d 8h"));
    assert!(reads(&app, "bitcoin-hashrate-due", "Dec 26 17:32"));
    assert!(reads(&app, "bitcoin-hashrate-previous-value", "-7.18%"));
    assert!(reads(&app, "bitcoin-hashrate-block-time-value", "10m 18s"));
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
    assert!(reads(&app, "bitcoin-hashrate-value", "Difficulty"));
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
    assert!(reads(&app, "bitcoin-hashrate-period", "3M"));
    assert_eq!(asked_times(&network, "/v1/bitcoin/hashrate?period=3m"), 1);
    assert_eq!(
        asked_times(&network, "/v1/bitcoin/difficulty-adjustment"),
        1
    );

    // The settings panel hides the epoch.
    app.press("Widget settings").unwrap();
    app.wait_for("id:bitcoin-hashrate-settings").unwrap();
    app.press("id:bitcoin-hashrate-settings >> label:Show Figures")
        .unwrap();
    app.wait_for_gone("id:bitcoin-hashrate-epoch", WAIT)
        .unwrap();
    app.press("label:Close Bitcoin Mining settings").unwrap();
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
    assert!(reads(&app, "bitcoin-hashrate-period", "3M"));
    assert!(reads(&app, "bitcoin-hashrate-measure", "Difficulty"));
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
    assert!(reads(&app, "bitcoin-hashrate-due-value", "6d 8h"));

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
    assert!(reads(&app, "bitcoin-hashrate-value", NONE));
    assert!(reads(&app, "bitcoin-hashrate-due-value", NONE));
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
    app.press("id:bitcoin-hashrate-settings >> label:Show Figures")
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
    app.press("id:bitcoin-hashrate-settings >> label:Show Figures")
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
fn a_hidden_widget_draws_what_came_once_revealed() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Twice>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    // The one behind, revealed, draws its plot and its epoch.
    app.press("id:pane-tab-1-1").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.wait_for("id:bitcoin-hashrate-due-value >> text:6d 8h")
        .unwrap();
}

#[test]
fn miner_revenue_is_plotted_without_asking_for_the_hashrate() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Earning>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("id:bitcoin-hashrate-value >> text:3.138 BTC a block")
        .unwrap();
    assert!(reads(&app, "bitcoin-hashrate-measure", "Miner Revenue"));
    app.wait_for("id:bitcoin-hashrate-day-per-hashrate-value >> text:0.5191 BTC")
        .unwrap();
    assert!(reads(
        &app,
        "bitcoin-hashrate-day-revenue-value",
        "451.69 BTC"
    ));
    assert!(reads(&app, "bitcoin-hashrate-day-revenue", "144 blocks"));
    assert!(!app.screen().matches("id:bitcoin-hashrate-epoch").unwrap());
    assert!(!app.shows(REVENUE_LOADING));

    // Neither the hashrate nor its epoch was asked for.
    let mut requests = asked(&network);
    requests.sort();
    assert_eq!(
        requests,
        [
            "/v1/bitcoin/blocks/revenue?period=1y",
            "/v1/bitcoin/mining/rewards",
            "/v1/bitcoin/overview",
        ]
    );

    // The fees and their share are read off the same reply.
    for (measure, value) in [("fees", "0.0125 BTC a block"), ("feeShare", "0.40%")] {
        app.press("id:bitcoin-hashrate-measure").unwrap();
        app.wait_for("id:bitcoin-hashrate-measure-menu").unwrap();
        app.press(&format!("id:bitcoin-hashrate-measure-{measure}"))
            .unwrap();
        app.wait_for(&format!("id:bitcoin-hashrate-value >> text:{value}"))
            .unwrap();
    }
    assert_eq!(asked(&network).len(), 3);

    // Another period asks for the revenue alone.
    app.press("id:bitcoin-hashrate-period").unwrap();
    app.wait_for("id:bitcoin-hashrate-period-menu").unwrap();
    app.press("id:bitcoin-hashrate-period-3m").unwrap();
    app.wait_until("the revenue of three months", WAIT, |_| {
        asked_times(&network, "/v1/bitcoin/blocks/revenue?period=3m") == 1
    })
    .unwrap();
    assert_eq!(asked(&network).len(), 4);

    // The hashrate is asked for once it is plotted, with its epoch.
    app.press("id:bitcoin-hashrate-measure").unwrap();
    app.wait_for("id:bitcoin-hashrate-measure-menu").unwrap();
    app.press("id:bitcoin-hashrate-measure-hashrate").unwrap();
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.wait_for("id:bitcoin-hashrate-due-value >> text:6d 8h")
        .unwrap();
    assert!(!app.screen().matches("id:bitcoin-hashrate-day").unwrap());
    assert_eq!(asked_times(&network, "/v1/bitcoin/hashrate?period=3m"), 1);
}

#[test]
fn revenue_that_did_not_come_says_why_in_its_own_words() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Earning>(),
        testing::routes(Mood::Limited),
    );
    app.wait_for(REVENUE_UNAVAILABLE).unwrap();
    app.wait_until("the warnings", WAIT, |screen| {
        screen.texts().iter().any(|text| {
            text.contains("Could not load the miner revenue")
                && text.contains("Could not load the last day's rewards")
                && text.contains("Could not load the network hashrate")
        })
    })
    .unwrap();
    assert!(reads(&app, "bitcoin-hashrate-day-revenue-value", NONE));
    assert!(reads(&app, "bitcoin-hashrate-day-per-hashrate-value", NONE));
}

#[test]
fn choosing_miner_revenue_lets_the_hashrate_go() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Charting>(),
        testing::routes(Mood::Well),
    );
    const HASHRATE: &str = "/v1/bitcoin/hashrate?period=1y";
    const EPOCH: &str = "/v1/bitcoin/difficulty-adjustment";
    const REVENUE: &str = "/v1/bitcoin/blocks/revenue?period=1y";
    app.wait_for("id:bitcoin-hashrate-value >> text:893.3 EH/s")
        .unwrap();
    app.press("id:bitcoin-hashrate-measure").unwrap();
    app.wait_for("id:bitcoin-hashrate-measure-menu").unwrap();
    app.press("id:bitcoin-hashrate-measure-revenue").unwrap();
    app.wait_for("id:bitcoin-hashrate-value >> text:3.138 BTC a block")
        .unwrap();

    // Past the time each is asked again at, only the revenue is.
    let times = |route: &str| asked_times(&network, route);
    let before = (times(HASHRATE), times(EPOCH), times(REVENUE));
    assert_eq!((before.0, before.2), (1, 1));
    app.run_for(Duration::from_secs(11 * 60)).unwrap();
    assert_eq!(
        (times(HASHRATE), times(EPOCH), times(REVENUE)),
        (before.0, before.1, 2)
    );
}
