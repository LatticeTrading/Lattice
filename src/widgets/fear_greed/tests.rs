use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, SystemTime},
};

use nsh_core::{
    element::Root,
    platform::{Idiom, Os},
    prelude::*,
    time::Clock,
};
use nsh_engine::{EngineConfig, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    gauge::{self, Fit},
    session::{
        self, EMPTY, Earlier, LOADING, Moved, PLOT_HIGH, PLOT_LOW, Standing, Summary, UNAVAILABLE,
    },
    settings::{FearGreedSettings, Range, Show},
    view::SIDE_FROM,
};
use crate::{
    data::{
        ferris::fear_greed::{Band, FearGreed, REFRESH, Reading, SOURCE_URL},
        net::ApiError,
    },
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            defillama::workspace_of,
            figures::{NONE, Sign},
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: the gauge and the history, a year, the grid.
    let defaults = FearGreedSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.show(), defaults.range(), defaults.grid()),
        (Show::Both, Range::Year, true)
    );
    let written = json!({ "show": "both", "range": "1y", "showGrid": true });
    assert_eq!(FearGreedSettings::from(written), defaults);

    // Each choice under its id.
    let saved = json!({ "show": "gauge", "range": "all", "showGrid": false });
    let settings = FearGreedSettings::from(saved.clone());
    assert_eq!(
        (settings.show(), settings.range(), settings.grid()),
        (Show::Gauge, Range::All, false)
    );
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Back at its default a choice is not saved.
    assert_eq!(
        serde_json::to_value(
            settings
                .with_show(Show::Both)
                .with_range(Range::Year)
                .with_grid(true)
        )
        .unwrap(),
        json!({})
    );

    // What it does not know, or of the wrong type, is the default.
    let damaged = FearGreedSettings::from(json!({
        "show": "dial", "range": 30, "showGrid": "no",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(FearGreedSettings::from(json!("gauge")), defaults);
    assert!(
        Show::ALL
            .iter()
            .all(|show| Show::from_id(show.id()) == Some(*show))
    );
    assert!(
        Range::ALL
            .iter()
            .all(|range| Range::from_id(range.id()) == Some(*range))
    );
    // One of the two always shows.
    assert!(Show::ALL.iter().all(|show| show.gauge() || show.chart()));
    assert!(!Show::Gauge.chart() && !Show::Chart.gauge());
}

const DAY: f64 = 86_400_000.0;

/// A history of `points` (days since some day, values).
fn history_of(points: &[(f64, f64)]) -> Vec<Reading> {
    points
        .iter()
        .map(|(day, value)| Reading {
            time_ms: day * DAY,
            value: *value,
        })
        .collect()
}

#[test]
fn a_range_plots_back_from_the_latest_reading_and_fills_no_missing_day() {
    // 400 days, less two alternative.me skipped.
    let points: Vec<(f64, f64)> = (0..400)
        .filter(|day| *day != 380 && *day != 381)
        .map(|day| (f64::from(day), f64::from(day % 100)))
        .collect();
    let history = history_of(&points);

    // All of it: a bar a reading, whole seconds, one value each.
    let all = session::bars_of(&history, Range::All);
    assert_eq!(all.len(), 398);
    assert_eq!((all[0].time, all[0].close), (0.0, 0.0));
    assert!(
        all.iter()
            .all(|bar| bar.open == bar.close && bar.high == bar.low && bar.volume.is_none())
    );
    // A range reaches back from the latest reading, and a skipped day has
    // no bar: the one before it is followed by the one after.
    let month = session::bars_of(&history, Range::Month);
    assert_eq!(month.len(), 29);
    assert_eq!(month[0].time, 369.0 * 86_400.0);
    let times: Vec<f64> = month.iter().map(|bar| bar.time / 86_400.0).collect();
    assert!(times.contains(&379.0) && times.contains(&382.0));
    assert!(!times.contains(&380.0) && !times.contains(&381.0));
    assert_eq!(session::bars_of(&history, Range::Quarter).len(), 89);
    assert_eq!(session::bars_of(&history, Range::Year).len(), 364);
    assert!(session::bars_of(&[], Range::Year).is_empty());

    // A bar reads back as its reading.
    let last = session::shown_of(all.last().unwrap());
    assert_eq!(
        (last.text.as_str(), last.band, last.time_ms),
        ("99", Band::ExtremeGreed, 399.0 * DAY)
    );

    // How far it moved over what is plotted, in points of the index.
    let moved = Moved::of(&month);
    assert_eq!((moved.change.as_str(), moved.sign), ("+30", Sign::Up));
    let fell = session::bars_of(&history_of(&[(0.0, 60.0), (1.0, 48.0)]), Range::All);
    let moved = Moved::of(&fell);
    assert_eq!((moved.change.as_str(), moved.sign), ("-12", Sign::Down));
    let flat = session::bars_of(&history_of(&[(0.0, 50.0), (1.0, 50.0)]), Range::All);
    assert_eq!(Moved::of(&flat).change, "0");
    assert_eq!(Moved::of(&flat[..1]).change, NONE);
    assert_eq!(Moved::of(&[]).sign, Sign::Flat);
}

#[test]
fn the_plot_shows_the_whole_scale_whatever_the_readings_are() {
    // What the plot fits beside its bars opens, with the room it adds, on
    // the scale and a tenth past each end.
    let (low, high) = session::fitted_scale();
    assert!(low < 0.0 && high > 100.0);
    // (8% of what it fits, above and below, as `Prices::fitting` adds).
    let room = (high - low) * 0.08;
    let (bottom, top) = (low - room, high + room);
    assert!((bottom - PLOT_LOW).abs() < 1e-9, "{bottom}");
    assert!((top - PLOT_HIGH).abs() < 1e-9, "{top}");
    // So the grid's six rows are on round values, and nothing is written
    // past the scale's ends.
    let lines: Vec<String> = (0..=6)
        .map(|row| session::axis_text(top - f64::from(row) / 6.0 * (top - bottom)))
        .collect();
    assert_eq!(lines, ["", "90", "70", "50", "30", "10", ""]);
    assert_eq!(session::axis_text(0.2), "0");
    assert_eq!(session::axis_text(-0.3), "0");
    assert_eq!(session::axis_text(100.4), "100");
    assert_eq!(session::value_text(12.6), "13");

    // The bands meet between two whole values and cover the scale.
    let spans = Band::ALL.map(Band::span);
    assert_eq!(spans[0].0, 0.0);
    assert_eq!(spans[4].1, 100.0);
    assert!(spans.windows(2).all(|pair| pair[0].1 == pair[1].0));
}

/// An index of the readings a reply names, with no history.
fn index_of(current: f64, earlier: [Option<f64>; 3]) -> FearGreed {
    let reading = |ago: f64, value: f64| Reading {
        time_ms: (20_807.0 - ago) * DAY,
        value,
    };
    FearGreed {
        current: Some(reading(0.0, current)),
        yesterday: earlier[0].map(|value| reading(1.0, value)),
        last_week: earlier[1].map(|value| reading(7.0, value)),
        last_month: earlier[2].map(|value| reading(30.0, value)),
        next_update_at_ms: Some(20_808.0 * DAY + 300_000.0),
        history: Vec::new(),
        stale: false,
        source_url: SOURCE_URL.to_owned(),
    }
}

#[test]
fn the_summary_names_each_reading_and_says_when_the_next_is_due() {
    let index = index_of(13.0, [Some(48.0), None, Some(80.0)]);
    let summary = Summary::of(Some(&index));
    let current = summary.current.as_ref().unwrap();
    assert_eq!(
        (current.text.as_str(), current.label(), current.band),
        ("13", "Extreme Fear", Band::ExtremeFear)
    );
    assert_eq!(current.day(), "Dec 20 2026");
    let yesterday = summary.earlier(Earlier::Yesterday).unwrap();
    assert_eq!(
        (yesterday.text.as_str(), yesterday.label()),
        ("48", "Neutral")
    );
    // One the history does not reach is none.
    assert!(summary.earlier(Earlier::LastWeek).is_none());
    assert_eq!(
        summary.earlier(Earlier::LastMonth).unwrap().label(),
        "Extreme Greed"
    );

    // A reading's day is its UTC day; when the next is due is on the
    // user's clock.
    assert_eq!(
        summary.line(ClockPrefs::default()),
        "Dec 20 2026 · Next Dec 21 00:05"
    );
    let west = ClockPrefs {
        hour12: false,
        offset: -360,
    };
    assert_eq!(summary.line(west), "Dec 20 2026 · Next Dec 20 18:05");
    let undated = Summary {
        next_ms: None,
        ..summary
    };
    assert_eq!(undated.line(ClockPrefs::default()), "Dec 20 2026");
    assert_eq!(Summary::of(None), Summary::default());
    assert_eq!(Summary::default().line(ClockPrefs::default()), "");
    assert_eq!(
        Earlier::ALL.map(Earlier::label),
        ["Yesterday", "Last Week", "Last Month"]
    );
}

#[test]
fn the_standing_says_what_is_wrong_and_only_a_failure_warns() {
    let index = index_of(13.0, [None; 3]);
    let failure = ApiError::network("offline");
    let stale = FearGreed {
        stale: true,
        ..index.clone()
    };
    assert_eq!(Standing::of(None, None), Standing::Loading);
    assert_eq!(Standing::of(Some(&index), None), Standing::Ready);
    assert_eq!(Standing::of(Some(&stale), None), Standing::Stale);
    assert_eq!(
        Standing::of(Some(&index), Some(&failure)),
        Standing::Behind("offline".to_owned())
    );
    assert_eq!(
        Standing::of(None, Some(&failure)),
        Standing::Failed("offline".to_owned())
    );
    assert_eq!(Standing::Loading.said(false), LOADING);
    assert_eq!(Standing::Failed(String::new()).said(false), UNAVAILABLE);
    assert_eq!(Standing::Ready.said(false), EMPTY);
    assert_eq!(Standing::Ready.said(true), "");
    // An index that shows gets a hint; only one that does not is an error.
    assert!(Standing::Ready.notice().is_none() && Standing::Loading.notice().is_none());
    assert!(
        Standing::Stale
            .notice()
            .is_some_and(|hint| hint.contains("alternative.me is not answering"))
    );
    assert!(
        Standing::Behind("offline".to_owned())
            .notice()
            .is_some_and(|hint| hint.contains("offline"))
    );
    assert!(!Standing::Stale.is_failure() && !Standing::Behind(String::new()).is_failure());
    assert!(Standing::Failed(String::new()).is_failure());
}

#[test]
fn the_gauge_fits_its_room_and_puts_a_value_along_its_ring() {
    use std::f32::consts::PI;
    // 0 at the left, 50 at the top, 100 at the right, as a canvas counts
    // angles; a value off the scale stays at its end.
    assert_eq!(gauge::angle_of(0.0), PI);
    assert_eq!(gauge::angle_of(50.0), 1.5 * PI);
    assert_eq!(gauge::angle_of(100.0), 2.0 * PI);
    assert_eq!(gauge::angle_of(140.0), 2.0 * PI);

    // Tall room: the dial over the rows, inside the room.
    let tall = Fit::of(320.0, 300.0);
    assert!(tall.stacked && tall.named);
    assert!(tall.dial.0 <= 320.0 - 24.0 && tall.dial.1 + 3.0 * 22.0 + 12.0 <= 300.0 - 24.0);
    // The ring's ends are level with its center, inside its canvas.
    let ((x, y), radius) = tall.ring();
    assert!(x - radius > 0.0 && x + radius < tall.dial.0);
    assert!(y - radius > 0.0 && y < tall.dial.1);
    // A band over the plot: the dial beside the rows.
    let band = Fit::of(600.0, 112.0);
    assert!(!band.stacked && band.named);
    assert!(band.dial.1 <= 112.0 - 24.0, "{band:?}");
    // Narrow rows do not name their classes.
    assert!(!Fit::of(300.0, 112.0).named);
    assert!(!Fit::of(150.0, 300.0).named);
    // A huge pane does not grow the dial without end; no room does not
    // shrink it under what its reading needs.
    assert!(Fit::of(3000.0, 2000.0).dial.0 <= 2.0 * 160.0);
    assert!(Fit::of(0.0, 0.0).dial.0 >= 2.0 * 60.0);

    // Each class has its own role.
    let tints = Band::ALL.map(|band| gauge::tint(band).name());
    assert!(
        tints
            .iter()
            .enumerate()
            .all(|(at, tint)| !tints[..at].contains(tint))
    );
}

/// A Ferris no test reaches.
const FERRIS: &str = "https://ferris.test";
/// The stubbed index's latest day (2026-12-20), in days since the epoch,
/// and how many days of history it has before two it skipped.
const LATEST_DAY: u64 = 20_807;
const DAYS: u64 = 400;
/// The days before the latest the stubbed history skipped.
const SKIPPED: [u64; 2] = [40, 41];

/// The stubbed index's value `ago` days before its latest.
fn day_value(ago: u64) -> u64 {
    match ago {
        0 => 13,
        ago => 20 + ago % 60,
    }
}

fn class_of(value: u64) -> &'static str {
    Band::of(value as f64).label()
}

/// How the stubbed Ferris answers.
const FRESH: u8 = 0;
const STALE: u8 = 1;
const DOWN: u8 = 2;

/// What the stubbed Ferris says of the index, as the live one does (its
/// shape read off it on 2026-12-20).
fn reply(stale: bool) -> Value {
    let day_ms = |ago: u64| (LATEST_DAY - ago) * 86_400_000;
    let reading = |ago: u64| {
        json!({
            "timestamp": day_ms(ago),
            "value": day_value(ago),
            "classification": class_of(day_value(ago)),
        })
    };
    let history: Vec<Value> = (0..DAYS)
        .rev()
        .filter(|ago| !SKIPPED.contains(ago))
        .map(|ago| json!([day_ms(ago), day_value(ago)]))
        .collect();
    json!({
        "source": "alternative.me",
        "sourceUrl": "https://alternative.me/crypto/fear-and-greed-index/",
        "fetchedAt": day_ms(0) + 3_600_000,
        "stale": stale,
        "current": reading(0),
        "yesterday": reading(1),
        "lastWeek": reading(7),
        "lastMonth": reading(30),
        "nextUpdateAt": day_ms(0) + 86_400_000 + 300_000,
        "total": history.len(),
        "history": history,
    })
}

/// The app rooted at `root` over a stubbed Ferris, the stub network, which
/// keeps the requests made, and how the stub answers ([`FRESH`], [`STALE`]
/// or [`DOWN`]), which a test may change.
fn start(root: Root, answers: u8) -> (Headless, Arc<StubNetwork>, Arc<AtomicU8>) {
    start_on(root, answers, Clock::system())
}

/// [`start`] on a clock that moves only when the test moves it
/// (`Headless::run_for`), for what happens over minutes.
fn start_manual(root: Root, answers: u8) -> (Headless, Arc<StubNetwork>, Arc<AtomicU8>) {
    start_on(root, answers, Clock::manual(SystemTime::now()))
}

fn start_on(root: Root, answers: u8, clock: Clock) -> (Headless, Arc<StubNetwork>, Arc<AtomicU8>) {
    let answers = Arc::new(AtomicU8::new(answers));
    let stub = {
        let answers = answers.clone();
        move |_request: HttpRequest, sent: StubReply| {
            let (status, answer) = match answers.load(Ordering::SeqCst) {
                DOWN => (
                    502,
                    json!({ "code": "UPSTREAM_ERROR", "message": "alternative.me did not answer" }),
                ),
                answers => (200, reply(answers == STALE)),
            };
            let mut response = StubResponse::default();
            response.status = status;
            response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
            sent.send(response);
        }
    };
    let network = Arc::new(
        StubNetwork::new([(
            format!("GET {FERRIS}/v1/fear-greed*"),
            StubRoute::Handler(Arc::new(stub)),
        )])
        .with_clock(clock.clone()),
    );
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.clock = clock;
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let app = Headless::start(config).expect("the app starts");
    (app, network, answers)
}

/// What was asked of the stubbed Ferris so far: each request's path and
/// query, in order.
fn asked(network: &StubNetwork) -> Vec<String> {
    network
        .requests()
        .into_iter()
        .filter_map(|request| request.url.strip_prefix(FERRIS).map(str::to_owned))
        .collect()
}

/// One with its defaults: the gauge and the history.
#[component]
fn Index() -> impl IntoElement {
    workspace_of(WidgetKind::FearGreed, None)
}

/// One saved showing its gauge alone.
#[component]
fn GaugeOnly() -> impl IntoElement {
    workspace_of(WidgetKind::FearGreed, Some(json!({ "show": "gauge" })))
}

/// One saved showing three months of its history alone.
#[component]
fn ChartOnly() -> impl IntoElement {
    workspace_of(
        WidgetKind::FearGreed,
        Some(json!({ "show": "chart", "range": "90d" })),
    )
}

/// Two side by side.
#[component]
fn Pair() -> impl IntoElement {
    use crate::{
        data::{DataServices, ferris::FerrisConfig},
        layout,
        shell::clock::Clock as BarClock,
        storage::StoredWorkspace,
        widgets::picker::Picker,
    };
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(BarClock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::FearGreed);
    layout::spawn(&mut workspace, WidgetKind::FearGreed);
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    view()
        .size_full()
        .flex_col()
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// Whether the part `id` of the widget reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:fear-greed-{id} >> text:{read}"))
        .unwrap()
}

/// How much room the part `id` of the widget is laid out in: its width
/// and height, nothing for one that is not laid out.
fn room(app: &Headless, id: &str) -> (f32, f32) {
    let id = format!("fear-greed-{id}");
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id.as_str()))
        .map_or((0.0, 0.0), |node| {
            (node.bounds.size.width.0, node.bounds.size.height.0)
        })
}

/// Whether the part `id` of the widget takes room.
fn laid(app: &Headless, id: &str) -> bool {
    let (width, height) = room(app, id);
    width > 0.0 && height > 0.0
}

/// Whether alternative.me is credited where it can be seen and pressed.
fn credited(app: &Headless) -> bool {
    laid(app, "credit")
        && reads(app, "credit", "alternative.me")
        && app.screen().matches("label:Open alternative.me").unwrap()
}

#[test]
fn the_widget_shows_the_gauge_and_the_history_with_the_credit() {
    let (mut app, network, _answers) = start(nsh_testing::windowed_root::<Index>(), FRESH);

    // The gauge: the latest reading, what it is called, and the readings
    // of a day, a week and a month before.
    app.wait_for("id:fear-greed-value >> text:13").unwrap();
    assert!(reads(&app, "class", "Extreme Fear"));
    assert!(
        app.screen()
            .matches("label:Fear & Greed Index: 13 of 100, Extreme Fear")
            .unwrap()
    );
    assert!(reads(&app, "yesterday", "21") && reads(&app, "yesterday", "Extreme Fear"));
    assert!(reads(&app, "last-week", "27") && reads(&app, "last-week", "Fear"));
    assert!(reads(&app, "last-month", "50") && reads(&app, "last-month", "Neutral"));

    // The history: a year by default, the latest reading and how far the
    // index moved over it, over the five classes' bands, each named.
    app.wait_for("id:fear-greed-change >> text:-12").unwrap();
    assert!(reads(&app, "range", "1Y"));
    assert!(reads(&app, "reading", "Latest") && reads(&app, "reading", "13"));
    assert!(reads(&app, "reading", "Extreme Fear"));
    assert!(reads(&app, "change", "1Y"));
    for band in Band::ALL {
        let id = format!("band-{}", band.id());
        assert!(laid(&app, &id), "{id}");
        assert!(reads(&app, &id, band.label()), "{id}");
    }
    // The bands are stacked up the scale and sized by their share of it:
    // extreme fear (26 values) is over three times neutral (8).
    let (_, fear) = room(&app, "band-extreme-fear");
    let (_, neutral) = room(&app, "band-neutral");
    assert!(
        (fear / neutral - 25.5 / 8.0).abs() < 0.25,
        "{fear} {neutral}"
    );
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));
    assert!(!laid(&app, "notice"));

    // The strip: the reading's day, when the next is due, and the credit,
    // which opens the page the reply names.
    assert!(reads(&app, "dated", "Dec 20 2026 · Next Dec 21 00:05"));
    assert!(credited(&app));
    app.press("id:fear-greed-credit").unwrap();
    assert_eq!(app.screen().opened_urls(), [SOURCE_URL]);

    // One request, with no cut, carried it all.
    assert_eq!(asked(&network), ["/v1/fear-greed"]);
}

#[test]
fn a_range_is_cut_from_the_one_reply() {
    let (mut app, network, _answers) = start(nsh_testing::windowed_root::<Index>(), FRESH);
    app.wait_for("id:fear-greed-change >> text:-12").unwrap();

    // From the badge's menu, which marks the range plotted.
    app.press("id:fear-greed-range").unwrap();
    app.wait_for("id:fear-greed-range-menu").unwrap();
    assert_eq!(
        app.screen()
            .accessibility_state("id:fear-greed-range-1y")
            .unwrap()
            .checked,
        Some(nsh_core::Checked::True)
    );
    app.press("id:fear-greed-range-30d").unwrap();
    app.wait_for_gone("id:fear-greed-range-menu", WAIT).unwrap();
    app.wait_for("id:fear-greed-change >> text:-37").unwrap();
    assert!(reads(&app, "range", "30D") && reads(&app, "change", "30D"));

    // And from the settings panel: all of it.
    app.press("Widget settings").unwrap();
    app.wait_for("id:fear-greed-settings").unwrap();
    app.press("id:fear-greed-settings >> label:Range").unwrap();
    app.press("role:option[All]").unwrap();
    app.wait_for("id:fear-greed-change >> text:-46").unwrap();
    assert!(reads(&app, "range", "All"));
    app.press("label:Close Fear & Greed Index settings")
        .unwrap();
    app.wait_for_gone("id:fear-greed-settings", WAIT).unwrap();

    assert_eq!(asked(&network), ["/v1/fear-greed"]);
}

#[test]
fn every_layout_credits_alternative_me() {
    // Both, in a wide pane: the gauge beside the plot.
    let (mut app, _network, _answers) = start(nsh_testing::windowed_root::<Index>(), FRESH);
    app.wait_for("id:fear-greed-value >> text:13").unwrap();
    let (body, _) = room(&app, "body");
    assert!(body >= SIDE_FROM);
    let (gauge_width, gauge_height) = room(&app, "gauge-pane");
    let (chart_width, chart_height) = room(&app, "chart-pane");
    assert!(gauge_width > 0.0 && chart_width > 0.0);
    assert!((gauge_width + chart_width - body).abs() < 1.0);
    assert_eq!(gauge_height, chart_height);
    assert!(credited(&app));

    // In a narrow one: the gauge in a band over it.
    app.set_viewport(Size::new(px(420.0), px(700.0))).unwrap();
    app.wait_until("the layout", WAIT, |screen| {
        screen
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some("fear-greed-gauge-pane"))
            .is_some_and(|node| node.bounds.size.height.0 == 112.0)
    })
    .unwrap();
    let (body, _) = room(&app, "body");
    assert!(body < SIDE_FROM);
    assert_eq!(room(&app, "gauge-pane").0, body);
    assert_eq!(room(&app, "chart-pane").0, body);
    assert!(laid(&app, "value") && laid(&app, "yesterday") && laid(&app, "range"));
    assert!(credited(&app));

    // The gauge alone, picked in the settings: no plot, the credit stays.
    app.set_viewport(Size::new(px(1280.0), px(800.0))).unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:fear-greed-settings").unwrap();
    app.press("id:fear-greed-settings >> label:Show").unwrap();
    app.press("role:option[Gauge]").unwrap();
    app.wait_until("the layout", WAIT, |screen| {
        screen
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some("fear-greed-chart-pane"))
            .is_none_or(|node| node.bounds.size.width.0 == 0.0)
    })
    .unwrap();
    assert!(laid(&app, "gauge-pane") && !laid(&app, "chart-pane"));
    assert!(!laid(&app, "range") && !laid(&app, "band-neutral"));
    assert!(laid(&app, "value") && laid(&app, "last-month"));
    assert!(credited(&app));

    // The history alone: no gauge, the credit stays.
    app.press("id:fear-greed-settings >> label:Show").unwrap();
    app.press("role:option[Chart]").unwrap();
    app.wait_until("the layout", WAIT, |screen| {
        screen
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some("fear-greed-chart-pane"))
            .is_some_and(|node| node.bounds.size.width.0 > 0.0)
    })
    .unwrap();
    assert!(!laid(&app, "gauge-pane") && !laid(&app, "value"));
    assert!(laid(&app, "chart-pane") && laid(&app, "range") && laid(&app, "band-neutral"));
    assert_eq!(room(&app, "chart-pane").0, room(&app, "body").0);
    assert!(credited(&app));
}

#[test]
fn a_saved_layout_and_range_show_as_saved() {
    let (mut app, _network, _answers) = start(nsh_testing::windowed_root::<GaugeOnly>(), FRESH);
    app.wait_for("id:fear-greed-value >> text:13").unwrap();
    assert!(laid(&app, "gauge-pane") && !laid(&app, "chart-pane"));
    // The gauge has the body to itself: the dial over its rows.
    assert_eq!(room(&app, "gauge-pane"), room(&app, "body"));
    assert!(reads(&app, "last-week", "27"));
    assert!(credited(&app));

    let (mut app, _network, _answers) = start(nsh_testing::windowed_root::<ChartOnly>(), FRESH);
    app.wait_for("id:fear-greed-change >> text:-37").unwrap();
    assert!(reads(&app, "range", "90D"));
    assert!(!laid(&app, "gauge-pane") && laid(&app, "chart-pane"));
    assert!(reads(&app, "reading", "13"));
    assert!(credited(&app));
}

#[test]
fn a_stale_index_shows_with_a_hint_and_a_failed_one_says_so() {
    // Ferris's last good copy: all of it shows, under a hint.
    let (mut app, _network, _answers) = start(nsh_testing::windowed_root::<Index>(), STALE);
    app.wait_for("id:fear-greed-value >> text:13").unwrap();
    app.wait_for("id:fear-greed-notice >> text:/alternative\\.me is not answering/")
        .unwrap();
    assert!(laid(&app, "notice"));
    assert!(
        app.screen()
            .matches("role:status >> text:/alternative\\.me is not answering/")
            .unwrap()
    );
    assert!(!app.screen().matches("role:alert").unwrap());
    assert!(reads(&app, "class", "Extreme Fear"));
    assert!(credited(&app));

    // No reply at all: an error, and nothing made up.
    let (mut app, _network, _answers) = start(nsh_testing::windowed_root::<Index>(), DOWN);
    app.wait_for("id:fear-greed-notice >> text:/Could not load the index/")
        .unwrap();
    assert!(
        app.screen()
            .matches("role:alert >> text:/Could not load the index/")
            .unwrap()
    );
    assert!(reads(&app, "value", NONE));
    assert!(reads(&app, "class", "Unavailable"));
    assert!(reads(&app, "yesterday", NONE));
    assert!(app.shows(UNAVAILABLE));
    assert!(!laid(&app, "band-neutral"));
    assert!(credited(&app));
}

#[test]
fn widgets_share_one_request_asked_again_every_ten_minutes() {
    let (mut app, network, answers) = start_manual(nsh_testing::windowed_root::<Pair>(), FRESH);
    app.wait_until("the layout", WAIT, |screen| {
        screen.count("id:fear-greed-value >> text:13").unwrap() == 2
    })
    .unwrap();
    // Two widgets, one request.
    assert_eq!(asked(&network), ["/v1/fear-greed"]);
    assert_eq!(REFRESH, Duration::from_secs(600));

    // Not asked again before ten minutes are up.
    app.run_for(REFRESH - Duration::from_secs(30)).unwrap();
    assert_eq!(asked(&network).len(), 1);
    // Then once for both. A refresh that fails keeps the index shown,
    // under a hint.
    answers.store(DOWN, Ordering::SeqCst);
    app.run_for(Duration::from_secs(60)).unwrap();
    assert_eq!(asked(&network).len(), 2);
    app.wait_for("id:fear-greed-notice >> text:/Could not refresh the index/")
        .unwrap();
    assert!(!app.screen().matches("role:alert").unwrap());
    assert_eq!(
        app.screen()
            .count("id:fear-greed-value >> text:13")
            .unwrap(),
        2
    );
    assert_eq!(app.screen().count("label:Open alternative.me").unwrap(), 2);
}
