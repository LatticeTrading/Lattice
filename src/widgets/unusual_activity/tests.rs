use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use nsh_core::prelude::*;
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubNetwork, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    notices::Teller,
    settings::{Column, LeastOi, Measured, NotifyFrom, UnusualSettings},
    view::{EMPTY, UNAVAILABLE, cell_of, learning, summary, usual_hint, what},
};
use crate::{
    data::ferris::unusual::{Measure, Unusual},
    layout,
    link::LinkColor,
    notify::Notifications,
    shell::clock::ClockPrefs,
    widgets::{
        Category, WidgetKind, WidgetSettings,
        common::{
            choice::Choice,
            ferris_bench::{
                FERRIS, Routes, answer, asked_times, start_manual, tabbed, workspace, workspace_of,
            },
            figures::NONE,
            table::TableSettings,
        },
    },
};

const ROUTE: &str = "/v1/recorder/unusual";
/// When the recorder's first round was.
const ROUND: u64 = 1_798_340_820_000;

/// `base`'s market on `exchange`, `times` its usual in `measure`.
fn row(exchange: &str, base: &str, measure: &str, times: f64) -> Value {
    json!({
        "exchange": exchange, "marketId": format!("{exchange}:{base}"),
        "symbol": format!("{base}/USDT"), "coin": base, "measure": measure, "value": 18.4,
        "usual": 0.1, "usualLarge": 2.1, "times": times, "since": 1_798_338_600_000_u64,
        "oiUsd": 6_400_000,
    })
}

/// The recorder's answer with `rows`, `round` minutes after the first.
fn round(round: u64, rows: &[Value]) -> Value {
    json!({
        "source": "ferris", "recordedAt": ROUND + round * 60_000, "stale": false,
        "historyDays": 9, "neededDays": 7, "learning": 212, "rows": rows,
    })
}

fn read(reply: &Value) -> Unusual {
    Unusual::read(reply).expect("a list")
}

#[test]
fn a_row_says_what_is_unusual_and_how_much() {
    let row_of = |measure: &str| {
        let list = read(&round(0, &[row("bybit", "WET", measure, 8.76)]));
        list.rows.into_iter().next().expect("the row")
    };
    let wet = row_of("openInterest1h");
    let reads = |column| cell_of(&wet, column, ClockPrefs::default()).0;
    let shown = Column::ALL.iter().map(|column| reads(*column));
    assert_eq!(
        shown.collect::<Vec<_>>(),
        [
            "Dec 27 02:30",
            "WET/USDT",
            "OI +18.4% in 1h",
            "±2.1%",
            "8.8×",
            "$6.400M"
        ]
    );
    assert_eq!(
        usual_hint(&wet),
        "An hour's move of its open interest is usually +0.10%, and 95 times of 100 within ±2.1% \
         of that. Now it is +18.4%."
    );
    assert_eq!(what(&row_of("price1h")), "Price +18.4% in 1h");
    assert_eq!(what(&row_of("funding")), "Funding +18.4% a year");
    assert_eq!(what(&row_of("volume24h")), "24h volume +18.4%");

    let mut bare = wet.clone();
    (bare.usual_large, bare.since_ms, bare.oi_usd) = (None, None, None);
    for column in [Column::Since, Column::Usual, Column::OpenInterest] {
        assert_eq!(cell_of(&bare, column, ClockPrefs::default()).0, NONE);
    }
}

#[test]
fn the_strips_count_what_shows_and_what_is_learned() {
    let rows = [
        row("bybit", "WET", "price1h", 4.0),
        row("bybit", "ID", "price1h", 3.0),
    ];
    let list = read(&round(0, &rows));
    let says = |shown| summary(&list, shown, ClockPrefs::default());
    assert_eq!(
        says(2),
        "2 unusual · 212 markets still learned · as of Dec 27 03:07"
    );
    assert!(says(1).starts_with("1 of 2 shown · "));
    assert_eq!(learning(&list), None);
    let mut young = round(0, &[]);
    young["historyDays"] = json!(3.6);
    assert_eq!(learning(&read(&young)).unwrap(), "Learning: 3 of 7 days");
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let defaults = UnusualSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.sort(), defaults.descending()),
        (Column::Times, true)
    );
    assert_eq!(
        (
            defaults.exchange(),
            defaults.least_oi(),
            defaults.notify_from()
        ),
        (None, LeastOi::M5, NotifyFrom::Off)
    );
    assert_eq!(defaults.measures(), Measured::ALL);

    let saved = json!({
        "exchange": "bybit", "leastOi": "off", "measures": ["openInterest", "funding"],
        "notifyFrom": "5", "sort": "since", "reversed": true, "linkColor": "",
        "columnOrder": ["market", "since", "what", "usual", "times", "openInterest"],
    });
    let settings = UnusualSettings::from(saved.clone());
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    assert_eq!(settings.link(), None);

    // The last measure stays, and all of them are the default again.
    let one = settings.toggled(Measured(Measure::Funding)).unwrap();
    assert_eq!(one.measures(), [Measured(Measure::OpenInterest)]);
    assert_eq!(one.toggled(Measured(Measure::OpenInterest)), None);
    let all = Measured::ALL[1..].iter();
    let all = all.fold(one, |settings, measure| settings.toggled(*measure).unwrap());
    assert!(
        serde_json::to_value(&all)
            .unwrap()
            .get("measures")
            .is_none()
    );

    let damaged = json!({
        "exchange": "nowhere", "leastOi": 5, "measures": ["mood"], "notifyFrom": "2",
        "sort": "luck", "columnOrder": "since", "linkColor": "teal",
    });
    assert_eq!(UnusualSettings::from(damaged), defaults);
    assert_eq!(UnusualSettings::from(json!(["bybit"])), defaults);
}

#[test]
fn the_filter_leaves_out_what_does_not_say_how_much_is_open() {
    let mut silent = row("bybit", "NEW", "funding", 9.0);
    silent["oiUsd"] = Value::Null;
    let mut small = row("bybit", "ID", "price1h", 4.0);
    small["oiUsd"] = json!(4_999_999);
    let list = read(&round(
        0,
        &[silent, small, row("binance", "WET", "openInterest1h", 8.0)],
    ));
    let shown = |settings: Value| {
        let filter = UnusualSettings::from(settings).filter();
        let rows = list.rows.iter().filter(|row| filter.takes(row));
        rows.map(|row| row.symbol.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(shown(json!({})), "WET/USDT");
    assert_eq!(
        shown(json!({ "leastOi": "off" })),
        "NEW/USDT WET/USDT ID/USDT"
    );
    assert_eq!(
        shown(json!({ "leastOi": "1000000", "exchange": "bybit" })),
        "ID/USDT"
    );
    assert_eq!(
        shown(json!({ "leastOi": "off", "measures": ["funding"] })),
        "NEW/USDT"
    );
}

#[test]
fn a_new_row_is_told_of_once_and_three_a_minute_at_most() {
    let filter = UnusualSettings::default().filter();
    let mut teller = Teller::default();
    let mut told = |minute, rows: &[Value]| {
        let notices = teller.read(&read(&round(minute, rows)), &filter, 5.0);
        let titles = notices.iter().map(|notice| notice.title.clone());
        (titles.collect::<Vec<_>>(), notices)
    };
    let price = |base: &str, times| row("bybit", base, "price1h", times);
    // What there was at first is not new.
    assert!(
        told(0, &[price("OLD", 9.0), price("LOW", 4.0)])
            .0
            .is_empty()
    );
    // Reaching the number is; a round asked for twice is one.
    let rows = [price("OLD", 9.0), price("LOW", 5.0), price("WET", 6.0)];
    let (titles, notices) = told(1, &rows);
    assert_eq!(titles, ["WET/USDT", "LOW/USDT"]);
    assert_eq!(
        notices[0].body.as_deref(),
        Some("Price +18.4% in 1h on Bybit, 6.0× its usual large move of ±2.1%.")
    );
    assert!(told(1, &rows).0.is_empty() && told(2, &rows).0.is_empty());
    // Under the number and over it again is the same one, until it is gone.
    assert!(told(3, &[price("WET", 4.9)]).0.is_empty());
    assert!(told(4, &[price("WET", 5.1)]).0.is_empty());
    assert!(told(5, &[]).0.is_empty());
    assert_eq!(told(6, &[price("WET", 5.1)]).0.len(), 1);
    // Another measure of it is another row. Of many, the furthest three.
    let many = |at: u32| price(&format!("C{at}"), 10.0 + f64::from(at));
    let mut rows: Vec<Value> = (0..7).map(many).collect();
    rows.push(row("bybit", "WET", "funding", 30.0));
    rows.push(price("WET", 5.1));
    let (titles, notices) = told(7, &rows);
    let first = notices[0].body.as_deref().unwrap();
    assert!(
        first.starts_with("Funding +18.4% a year on Bybit"),
        "{first}"
    );
    assert_eq!(titles.len(), 3);
    assert!(notices[1].body.as_deref().unwrap().ends_with("±2.1%."));
    assert!(
        notices[2]
            .body
            .as_deref()
            .unwrap()
            .ends_with(" And 5 more.")
    );
    assert!(told(8, &rows).0.is_empty());

    // Another filter or number has rows of its own, none of them new.
    let list = read(&round(9, &[price("AVA", 4.0), price("INJ", 9.0)]));
    assert!(teller.read(&list, &filter, 3.0).is_empty());
    let list = read(&round(10, &[price("AVA", 4.0), price("INJ", 9.0)]));
    assert!(teller.read(&list, &filter, 3.0).is_empty());
}

#[test]
fn the_registry_lists_it_as_a_widget_that_sends() {
    let kind = WidgetKind::from_id("unusual-activity").expect("it is registered");
    assert_eq!(
        (kind.title(), kind.category()),
        ("Unusual Activity", Category::Market)
    );
    let settings = WidgetSettings::new(kind);
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
}

/// What the recorder answers next.
type Answer = Arc<Mutex<(u16, Value)>>;

fn answers(status: u16, body: Value) -> Answer {
    Arc::new(Mutex::new((status, body)))
}

fn routes(next: &Answer) -> Routes {
    let next = next.clone();
    let every = json!({ "state": "supported", "supportedProducts": ["perp"] });
    let capabilities = json!({ "exchanges": [
        { "exchange": "bybit", "features": { "fetchMarkets": every } },
    ] });
    vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, reply: StubReply| {
                answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, reply: StubReply| {
                let body: Value = match &request.body {
                    HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
                    _ => Value::Null,
                };
                assert_eq!(body["exchange"], json!("bybit"));
                let listed = json!([{
                    "exchange": "bybit", "symbol": "WET/USDT", "base": "WET", "quote": "USDT",
                    "type": "perp", "active": true, "category": "linear", "settle": "USDT",
                    "marketId": "bybit:WET", "info": { "exchangeSymbol": "WETUSDT" },
                }]);
                answer(reply, 200, &listed);
            })),
        ),
        (
            format!("GET {FERRIS}{ROUTE}*"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, reply: StubReply| {
                let (status, body) = next.lock().unwrap().clone();
                answer(reply, status, &body);
            })),
        ),
    ]
}

/// How often the recorder was asked.
fn asked(network: &StubNetwork) -> usize {
    asked_times(network, &format!("{ROUTE}?minTimes=2&limit=500"))
}

fn minutes(app: &mut Headless, minutes: u64) {
    app.run_for(Duration::from_secs(minutes * 60)).unwrap();
}

#[component]
fn Plain() -> impl IntoElement {
    workspace_of(WidgetKind::UnusualActivity, None)
}

/// The widget telling from five times on, and how many notifications there
/// were.
#[component]
fn Telling() -> impl IntoElement {
    let center = Notifications::provide();
    let told = move || format!("{} told", center.history().len());
    let saved = json!({ "notifyFrom": "5" });
    view()
        .size_full()
        .flex_col()
        .child(text(told))
        .child(workspace_of(WidgetKind::UnusualActivity, Some(saved)))
}

/// The widget behind another tab, telling nothing.
#[component]
fn Hidden() -> impl IntoElement {
    tabbed(WidgetKind::UnusualActivity, WidgetKind::PriceAlerts)
}

/// The same, telling from five times on.
#[component]
fn HiddenTelling() -> impl IntoElement {
    workspace(|workspace| {
        let kind = WidgetKind::UnusualActivity;
        layout::spawn(workspace, kind);
        let widget = layout::widget_ids(workspace).into_iter().next();
        let settings = WidgetSettings::read(kind, json!({ "notifyFrom": "5" }));
        let widget = widget.expect("the widget just added");
        assert!(layout::set_tab_settings(workspace, widget, &settings));
        layout::add_tab(workspace, 1, WidgetKind::PriceAlerts);
    })
}

#[test]
fn a_new_row_makes_one_notification_and_none_at_the_next_answer() {
    let old = row("bybit", "OLD", "price1h", 9.0);
    let next = answers(200, round(0, std::slice::from_ref(&old)));
    let (mut app, network) = start_manual(nsh_testing::windowed_root::<Telling>(), routes(&next));
    app.wait_for("OLD/USDT").unwrap();
    assert!(app.shows("0 told"));

    let rows = [row("bybit", "WET", "openInterest1h", 8.76), old];
    next.lock().unwrap().1 = round(1, &rows);
    minutes(&mut app, 1);
    app.wait_for("OI +18.4% in 1h").unwrap();
    assert!(app.shows("8.8×") && app.shows("1 told"));

    next.lock().unwrap().1 = round(2, &rows);
    let before = asked(&network);
    minutes(&mut app, 1);
    assert_eq!(asked(&network), before + 1);
    assert!(app.shows("1 told"));
}

#[test]
fn a_hidden_one_asks_only_while_it_notifies() {
    let next = answers(200, round(0, &[row("bybit", "WET", "price1h", 4.0)]));
    let (mut app, network) = start_manual(nsh_testing::windowed_root::<Hidden>(), routes(&next));
    minutes(&mut app, 3);
    assert_eq!(asked(&network), 0);
    app.press("id:pane-tab-1-1").unwrap();
    app.wait_for("WET/USDT").unwrap();
    let shown = asked(&network);
    minutes(&mut app, 2);
    assert_eq!(asked(&network), shown + 2);

    let (mut app, network) =
        start_manual(nsh_testing::windowed_root::<HiddenTelling>(), routes(&next));
    minutes(&mut app, 3);
    assert!(asked(&network) >= 3 && !app.shows("WET/USDT"));
}

#[test]
fn nothing_unusual_and_a_first_week_are_said_apart() {
    let next = answers(200, round(0, &[]));
    let (mut app, _network) = start_manual(nsh_testing::windowed_root::<Plain>(), routes(&next));
    app.wait_for(EMPTY).unwrap();
    assert!(!app.shows("Learning: 3 of 7 days"));

    let mut young = round(1, &[]);
    young["historyDays"] = json!(3);
    next.lock().unwrap().1 = young;
    minutes(&mut app, 1);
    app.wait_for("Learning: 3 of 7 days").unwrap();
    assert!(!app.shows(EMPTY));
}

#[test]
fn a_server_without_it_or_that_stopped_shows_no_rows_for_now() {
    for (status, body) in [
        (404, Value::Null),
        (503, json!({ "code": "RECORDER_OFF", "message": "off" })),
    ] {
        let next = answers(status, body);
        let (mut app, _network) =
            start_manual(nsh_testing::windowed_root::<Plain>(), routes(&next));
        app.wait_for(UNAVAILABLE).unwrap();
        assert!(!app.shows(EMPTY));
    }
    let next = answers(200, round(0, &[row("bybit", "WET", "price1h", 4.0)]));
    let (mut app, _network) = start_manual(nsh_testing::windowed_root::<Plain>(), routes(&next));
    app.wait_for("WET/USDT").unwrap();
    next.lock().unwrap().1["stale"] = json!(true);
    minutes(&mut app, 1);
    app.wait_until("why nothing shows", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.starts_with("Nothing has been recorded since"))
    })
    .unwrap();
    assert!(!app.shows("WET/USDT"));
}
