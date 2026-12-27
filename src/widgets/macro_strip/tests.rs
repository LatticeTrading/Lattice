use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use nsh_core::prelude::*;
use nsh_testing::{StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::UNSERVED,
    settings::{DEFAULTS, MOST, MacroStripSettings},
    view::cell_of,
};
use crate::{
    data::ferris::series::{LatestSeries, NOT_FOUND, read_latest},
    widgets::{
        Category, WidgetKind,
        common::{
            ferris_bench::{FERRIS, Routes, answer, asked, reads, start, workspace_of},
            figures::{NONE, Sign},
            latest::Since,
            request::Standing,
        },
    },
};

const DAY: u64 = 86_400_000;
/// 24 December 2026.
const NOW: u64 = 1_798_070_400_000;

/// A series at `now`, and what it was a month before.
fn series(id: &str, unit: &str, now: f64, then: f64, source: &str) -> Value {
    json!({
        "id": id, "name": format!("Full {id}"), "unit": unit, "time": NOW, "value": now,
        "text": null, "previous": null, "ago": { "30": [NOW - 30 * DAY, then] },
        "sourceName": source, "credit": format!("Data: {source}"),
        "fetchedAt": NOW, "stale": false, "error": null,
    })
}

fn known() -> Vec<Value> {
    let mut target = series("us.fed-target", "yield", 4.25, 4.5, "New York Fed");
    target["text"] = json!("4.00 to 4.25%");
    let mut dollar = series("us.dollar-broad", "index", 121.34, 122.8, "Federal Reserve");
    dollar["stale"] = json!(true);
    dollar["time"] = json!(NOW - 6 * DAY);
    vec![
        target,
        series("us.yield.10y", "yield", 5.04, 4.91, "US Treasury"),
        series("us.spread.2y-10y", "yield", -0.19, 0.05, "US Treasury"),
        series(
            "us.net-liquidity",
            "usd",
            5.88e12,
            5.6e12,
            "Federal Reserve",
        ),
        dollar,
        series("market.fear-greed", "index", 23.0, 48.0, "alternative.me"),
    ]
}

/// The reply for `ids`: those not [`known`] are not found.
fn reply(ids: &str) -> Value {
    let known = known();
    let series = ids.split(',').map(|id| {
        let found = known.iter().find(|series| series["id"] == id).cloned();
        found
            .unwrap_or_else(|| json!({ "id": id, "time": null, "value": null, "error": NOT_FOUND }))
    });
    json!({ "series": series.collect::<Vec<_>>() })
}

fn latest() -> Vec<LatestSeries> {
    let ids = DEFAULTS.map(|(id, _)| id).join(",");
    read_latest(&reply(&ids)).unwrap()
}

#[test]
fn cells_reorder_and_read_back_from_the_saved_settings() {
    let saved = |settings: &MacroStripSettings| serde_json::to_value(settings).unwrap();
    let read_back = |settings: &MacroStripSettings| MacroStripSettings::from(saved(settings));
    let defaults = MacroStripSettings::default();
    assert_eq!(defaults.cells(), DEFAULTS.map(|(id, _)| id));
    assert_eq!(saved(&defaults), json!({}));

    let moved = defaults.clone().moved("us.dollar-broad", false);
    let order = read_back(&moved).cells();
    assert_eq!(order[7..], ["us.dollar-broad", "us.net-liquidity"]);
    let first = moved.clone().moved("us.fed-target", true);
    assert_eq!(read_back(&first).cells()[..2], ["us.effr", "us.fed-target"]);
    // Back in the order of a new strip, nothing is saved.
    assert_eq!(saved(&moved.moved("us.dollar-broad", true)), json!({}));
    // An end is an end.
    assert_eq!(defaults.clone().moved("us.fed-target", false), defaults);
    assert_eq!(defaults.clone().moved("us.dollar-broad", true), defaults);

    let own = defaults
        .clone()
        .with("market.fear-greed")
        .without("us.effr");
    let cells = read_back(&own).cells();
    assert_eq!(cells.len(), 9);
    assert_eq!(cells.last().unwrap(), "market.fear-greed");
    assert!(!cells.contains(&"us.effr".to_owned()));
}

#[test]
fn settings_read_leniently() {
    let read = |value: Value| MacroStripSettings::from(value);
    let defaults = MacroStripSettings::default();
    for damaged in [
        json!({ "cells": [], "change": "30d" }),
        json!({ "cells": [1, " ", null], "change": 30 }),
        json!({ "cells": "us.effr" }),
        json!([]),
    ] {
        assert_eq!(read(damaged), defaults);
    }
    let one = read(json!({ "cells": ["us.effr", "us.effr", 3], "change": "7d" }));
    assert_eq!(
        (one.cells(), one.change()),
        (vec!["us.effr".to_owned()], Since::Week)
    );
    // The last cell stays, and no more fit than one request answers.
    assert_eq!(one.clone().without("us.effr"), one);
    let many: Vec<String> = (0..60).map(|at| format!("series.{at}")).collect();
    assert_eq!(read(json!({ "cells": many })).cells().len(), MOST);

    let kind = WidgetKind::from_id("macro-strip").expect("the widget is registered");
    assert_eq!(
        (kind.title(), kind.category()),
        ("Macro Strip", Category::Market)
    );
    assert_eq!(crate::widgets::WidgetSettings::new(kind).link(), None);
}

#[test]
fn a_cell_reads_its_value_its_change_and_its_own_day() {
    let latest = latest();
    let cell = |id: &str, since| cell_of(&latest, id, since, &Standing::Ready);
    let said = |id: &str| {
        let cell = cell(id, Since::Month);
        (cell.name, cell.value, cell.change, cell.sign)
    };
    let is = |name: &str, value: &str, change: &str, sign| {
        (name.to_owned(), value.to_owned(), change.to_owned(), sign)
    };
    assert_eq!(
        said("us.fed-target"),
        is("Fed target", "4.00 to 4.25%", "-25.0 bp", Sign::Down)
    );
    assert_eq!(
        said("us.yield.10y"),
        is("10Y", "5.04%", "+13.0 bp", Sign::Up)
    );
    assert_eq!(
        said("us.spread.2y-10y"),
        is("2Y to 10Y", "-19 bp", "-24.0 bp", Sign::Down)
    );
    assert_eq!(
        said("us.net-liquidity"),
        is("Net liquidity", "$5.880T", "+5.00%", Sign::Up)
    );
    // A stale one keeps its day, and says so.
    let dollar = cell("us.dollar-broad", Since::Month);
    assert!(dollar.stale && dollar.day == "Dec 18 2026");
    assert!(dollar.hint.contains("not answering"));
    // One that did not come is a dash with its reason, never a zero.
    let missing = cell("us.effr", Since::Month);
    assert_eq!((missing.value.as_str(), missing.day.as_str()), (NONE, ""));
    assert!(missing.hint.contains("does not have this series"));
    // Nothing published a week before: no change, and why.
    let week = cell("us.yield.10y", Since::Week);
    assert_eq!(week.change, "");
    assert!(week.hint.contains("nothing published 1 week ago"));
}

#[test]
fn only_the_new_york_fed_s_data_carries_its_notice() {
    let latest = latest();
    let hint = |id: &str| cell_of(&latest, id, Since::Month, &Standing::Ready).hint;
    let target = hint("us.fed-target");
    assert!(target.contains("Data: New York Fed"));
    assert!(target.contains("subject to the Terms of Use posted at newyorkfed.org"));
    assert!(target.contains("has no liability for your use."));
    assert!(!hint("us.yield.10y").contains("Terms of Use"));

    // A notice the server sends with the credit is not said twice.
    let mut row = series("us.effr", "yield", 4.1, 4.3, "New York Fed");
    row["credit"] = json!("EFFR is subject to the Terms of Use posted at newyorkfed.org.");
    let sent = read_latest(&json!({ "series": [row] })).unwrap();
    let said = cell_of(&sent, "us.effr", Since::Month, &Standing::Ready).hint;
    assert_eq!(said.matches("Terms of Use").count(), 1);
}

#[component]
fn Harness() -> impl IntoElement {
    workspace_of(WidgetKind::MacroStrip, None)
}

/// Answers every request, or as a server without the routes while `old`.
fn routes(old: &Arc<AtomicBool>) -> Routes {
    let route = |answers: fn(&str) -> Value| {
        let old = old.clone();
        StubRoute::Handler(Arc::new(move |request, sent| {
            if old.load(Ordering::Relaxed) {
                let error = json!({ "code": "HTTP_ERROR", "message": "not found" });
                answer(sent, 404, &error);
            } else {
                answer(sent, 200, &answers(&request.url));
            }
        }))
    };
    vec![
        (
            format!("GET {FERRIS}/v1/series/latest*"),
            route(|url| {
                let url = url::Url::parse(url).unwrap();
                let mut pairs = url.query_pairs();
                let ids = pairs.find(|(name, _)| name == "ids").unwrap().1;
                reply(&ids)
            }),
        ),
        (
            format!("GET {FERRIS}/v1/series?*"),
            route(|_| {
                json!({ "total": 2, "series": [
                    { "id": "market.fear-greed", "name": "Fear & Greed", "unit": "index",
                      "source": { "name": "alternative.me" } },
                    { "id": "us.yield.10y", "name": "US 10-year yield", "unit": "yield" },
                ] })
            }),
        ),
    ]
}

#[test]
fn the_panel_adds_moves_and_removes_cells() {
    let served = Arc::new(AtomicBool::new(false));
    let root = nsh_testing::windowed_root::<Harness>();
    let (mut app, network) = start(root, routes(&served));
    app.wait_for("4.00 to 4.25%").unwrap();
    assert!(reads(&app, "macro-strip-us.effr-value", NONE));

    app.press("Widget settings").unwrap();
    app.wait_for("id:macro-strip-settings").unwrap();
    app.press("id:macro-strip-later-us.fed-target").unwrap();
    app.press("id:macro-strip-remove-us.effr").unwrap();
    app.wait_until("the cell gone", WAIT, |screen| {
        screen.id("macro-strip-us.effr").is_err()
    })
    .unwrap();

    app.press("id:macro-strip-add").unwrap();
    app.wait_for("id:macro-strip-pick-market.fear-greed")
        .unwrap();
    // One with a cell is not offered again.
    assert!(!app.shows("id:macro-strip-pick-us.yield.10y"));
    app.press("id:macro-strip-pick-market.fear-greed").unwrap();
    app.wait_until("its value", WAIT, |screen| {
        screen.id("macro-strip-market.fear-greed-value").is_ok() && screen.texts().contains(&"23")
    })
    .unwrap();
    // The cells that stayed did not lose theirs, and an order asks nothing.
    assert!(app.shows("4.00 to 4.25%"));
    let requests = asked(&network);
    let values = requests.iter().filter(|url| url.contains("/latest"));
    assert_eq!(values.count(), 3);
}

#[test]
fn an_older_server_is_said_plainly() {
    let old = Arc::new(AtomicBool::new(true));
    let root = nsh_testing::windowed_root::<Harness>();
    let (mut app, _) = start(root, routes(&old));
    app.wait_for(UNSERVED).unwrap();
    assert!(reads(&app, "macro-strip-us.yield.10y-value", NONE));
}
