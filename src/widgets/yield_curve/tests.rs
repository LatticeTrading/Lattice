use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use nsh_core::prelude::*;
use nsh_testing::{StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    curve::{Curves, MATURITIES, TWO_TO_TEN, ids},
    session::UNSERVED,
    settings::YieldCurveSettings,
    view::{cell_of, figure, read},
};
use crate::{
    data::ferris::series::{LatestSeries, MOST_LATEST, read_latest},
    widgets::{
        Category, WidgetKind,
        common::{
            choice::Choice,
            ferris_bench::{FERRIS, Routes, answer, asked, reads, start, workspace_of},
            figures::NONE,
            latest::Since,
            xy_plot::Layer,
        },
    },
};

const DAY: u64 = 86_400_000;
/// 24 December 2026.
const NOW: u64 = 1_798_070_400_000;

/// What a series was at, and `ago` days before its newest value.
fn series(id: &str, value: f64, before: f64) -> Value {
    json!({
        "id": id, "name": id, "unit": "yield", "time": NOW, "value": value, "text": null,
        "previous": null,
        "ago": { "7": [NOW - 7 * DAY, value], "30": [NOW - 30 * DAY, before],
                 "90": null, "365": [NOW - 365 * DAY, 4.0] },
        "source": "treasury", "sourceName": "US Treasury",
        "sourceUrl": "https://home.treasury.gov", "credit": "Data: US Treasury",
        "fetchedAt": NOW, "stale": false, "error": null,
    })
}

/// The reply for every id the widget asks for: the 4-month yield is missing,
/// the 6-week one was last published the day before, the 20-year one was not
/// a month ago.
fn reply() -> Value {
    let every = ids().into_iter().map(|id| {
        let place = MATURITIES
            .iter()
            .position(|maturity| id == format!("us.yield.{}", maturity.to_lowercase()));
        let mut row = match (id.as_str(), place) {
            ("us.yield.2y", _) => series(&id, 4.85, 4.72),
            ("us.yield.10y", _) => series(&id, 5.04, 4.91),
            (TWO_TO_TEN, _) => series(&id, 0.19, 0.19),
            ("us.spread.3m-10y", _) => series(&id, -0.12, 0.05),
            (_, Some(place)) => series(&id, 4.0 + place as f64 / 10.0, 4.0),
            (_, None) => series(&id, 2.5, 2.4),
        };
        match id.as_str() {
            "us.yield.4m" => {
                row = json!({ "id": id, "time": null, "value": null, "ago": {},
                              "error": "UPSTREAM_DATA_INVALID" });
            }
            "us.yield.6w" => row["time"] = json!(NOW - DAY),
            "us.yield.20y" => row["ago"]["30"] = Value::Null,
            _ => {}
        }
        row
    });
    json!({ "series": every.collect::<Vec<_>>() })
}

fn latest() -> Vec<LatestSeries> {
    read_latest(&reply()).unwrap()
}

#[test]
fn a_missing_maturity_is_a_gap_and_the_others_are_in_their_places() {
    assert!(ids().len() <= MOST_LATEST);
    let curves = Curves::of(&latest(), Since::Month, false);
    let known: Vec<(&str, f64)> = MATURITIES
        .into_iter()
        .zip(&curves.latest.yields)
        .filter_map(|(maturity, percent)| Some((maturity, (*percent)?)))
        .collect();
    // Neither the one that did not come nor the one of another day.
    assert_eq!(known.len(), MATURITIES.len() - 2);
    assert!(
        !known
            .iter()
            .any(|(maturity, _)| ["4M", "6W"].contains(maturity))
    );
    assert_eq!(known[0], ("1M", 4.0));
    assert!(known.contains(&("2Y", 4.85)) && known.contains(&("10Y", 5.04)));

    // On the plot each is at its maturity's number, the gap joined over.
    let figure = figure(&curves, true);
    let [Layer::Line(before), Layer::Line(now), Layer::Dots(dots)] = &figure.layers[..] else {
        panic!("two curves");
    };
    assert_eq!(now.points[4], (4.0, None));
    assert_eq!(now.points[7], (7.0, Some(4.85)));
    assert_eq!(dots.len(), known.len());
    assert!(dots.iter().any(|dot| (dot.x, dot.y) == (11.0, 5.04)));
    // The one compared with has gaps of its own.
    assert_eq!(before.points[11], (11.0, Some(4.91)));
    assert_eq!(before.points[12], (12.0, None));
}

#[test]
fn the_pointer_reads_both_curves_at_a_maturity() {
    let rows = |curves: &Curves, place| {
        let rows = read(curves, place).rows.into_iter();
        rows.map(|(name, value, _)| (name, value))
            .collect::<Vec<_>>()
    };
    let row = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    let curves = Curves::of(&latest(), Since::Month, true);
    assert_eq!(read(&curves, 7).title, "2Y");
    // A maturity with no real yield has no row of one.
    assert_eq!(
        rows(&curves, 7),
        [
            row("Dec 24 2026", "4.85%"),
            row("Nov 24 2026", "4.72%"),
            row("Change", "+13.0 bp"),
        ]
    );
    // One missing then reads a dash, and no change.
    assert_eq!(
        rows(&curves, 12),
        [
            row("Dec 24 2026", "5.20%"),
            row("Nov 24 2026", NONE),
            row("Real Dec 24 2026", "2.50%"),
            row("Real Nov 24 2026", "2.40%"),
            row("Real Change", "+10.0 bp"),
        ]
    );
    // Nothing was published three months before.
    let quarter = Curves::of(&latest(), Since::Quarter, false);
    assert_eq!(quarter.before.day, None);
    assert!(!quarter.is_empty());
}

#[test]
fn a_difference_and_a_change_are_in_basis_points() {
    let cell = |id: &str, since| cell_of(&latest(), id, since);
    let [value, moved, then] = cell("us.yield.10y", Since::Month);
    assert_eq!((value.as_str(), moved.as_str()), ("5.04%", "+13.0 bp"));
    assert_eq!(then, "Nov 24 2026: 4.91%");
    let [value, moved, _] = cell(TWO_TO_TEN, Since::Month);
    assert_eq!((value.as_str(), moved.as_str()), ("19 bp", "0.0 bp"));
    let [value, moved, then] = cell("us.spread.3m-10y", Since::Month);
    assert_eq!((value.as_str(), moved.as_str()), ("-12 bp", "-17.0 bp"));
    assert_eq!(then, "Nov 24 2026: 5 bp");
    // Not published then: no change, and why.
    let [_, moved, then] = cell(TWO_TO_TEN, Since::Quarter);
    assert_eq!(moved, "");
    assert_eq!(then, "Nothing was published 3 months ago.");
    assert_eq!(cell("us.yield.4m", Since::Month)[0], NONE);
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &YieldCurveSettings| serde_json::to_value(settings).unwrap();
    let defaults = YieldCurveSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        (defaults.compare(), defaults.real(), defaults.grid()),
        (Since::Month, false, true)
    );
    let written = json!({ "compare": "30d", "real": false, "showGrid": true });
    assert_eq!(YieldCurveSettings::from(written), defaults);
    let value = json!({ "compare": "365d", "real": true, "showGrid": false });
    assert_eq!(saved(&YieldCurveSettings::from(value.clone())), value);
    for damaged in [
        json!({ "compare": 30, "real": "yes", "showGrid": 0 }),
        json!("curve"),
    ] {
        assert_eq!(YieldCurveSettings::from(damaged), defaults);
    }
    assert!(
        Since::ALL
            .iter()
            .all(|since| since.id() == format!("{}d", since.days()))
    );

    let kind = WidgetKind::from_id("yield-curve").expect("the widget is registered");
    assert_eq!(
        (kind.title(), kind.category()),
        ("Yield Curve", Category::Market)
    );
    let settings = crate::widgets::WidgetSettings::new(kind);
    assert_eq!(settings.link(), None);
}

#[component]
fn Harness() -> impl IntoElement {
    workspace_of(WidgetKind::YieldCurve, None)
}

/// Answers with [`reply`], or as a server without the route while `old`.
fn routes(old: &Arc<AtomicBool>) -> Routes {
    let old = old.clone();
    let handler = StubRoute::Handler(Arc::new(move |_, sent| {
        if old.load(Ordering::Relaxed) {
            let error = json!({ "code": "HTTP_ERROR", "message": "not found" });
            answer(sent, 404, &error);
        } else {
            answer(sent, 200, &reply());
        }
    }));
    vec![(format!("GET {FERRIS}/v1/series/latest*"), handler)]
}

#[test]
fn the_widget_shows_the_curve_and_compares_it_without_asking_again() {
    let served = Arc::new(AtomicBool::new(false));
    let root = nsh_testing::windowed_root::<Harness>();
    let (mut app, network) = start(root, routes(&served));
    app.wait_for("5.04%").unwrap();
    assert!(app.shows("+13.0 bp") && app.shows("Dec 24 2026") && app.shows("Nov 24 2026"));
    assert!(app.shows("US Treasury") && !app.shows(UNSERVED));

    app.press("id:yield-curve-compare").unwrap();
    app.wait_for("id:yield-curve-compare-menu").unwrap();
    app.press("id:yield-curve-compare-365d").unwrap();
    app.wait_until("a year's change", WAIT, |screen| {
        screen.texts().contains(&"+104.0 bp")
    })
    .unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:yield-curve-settings").unwrap();
    app.press("label:Real yields").unwrap();
    app.wait_for("Real").unwrap();
    assert_eq!(asked(&network).len(), 1);
}

#[test]
fn an_older_server_is_said_plainly() {
    let old = Arc::new(AtomicBool::new(true));
    let root = nsh_testing::windowed_root::<Harness>();
    let (mut app, _) = start(root, routes(&old));
    app.wait_for(UNSERVED).unwrap();
    assert!(reads(&app, "yield-curve-10y-value", NONE));
}
