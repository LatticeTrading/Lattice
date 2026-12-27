use std::sync::Arc;

use nsh_core::prelude::*;
use nsh_testing::{Headless, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{EMPTY, LOADING, UNSERVED, cell_of, said_of},
    settings::{Column, HyperliquidAppsSettings},
    view::{fetching, summary, totals, trouble},
};
use crate::{
    data::ferris::hyperliquid_apps::{App, Apps, Days},
    widgets::{
        WidgetKind,
        common::{
            choice::Choice as _,
            ferris_bench::{
                FERRIS, Routes, answer, asked, member, reads, route_of, span, start, workspace_of,
            },
            figures::NONE,
            request::Standing,
            table::{TableSettings as _, Tone},
        },
    },
};

const DAY_MS: u64 = 86_400_000;
/// The end of December 24, 2026.
const TO_MS: u64 = 1_798_156_800_000;

/// Three apps over `days`, not in the order of their volumes: the contract's
/// example, one Ferris knows little of, and one larger than both.
fn reply(days: u64) -> Value {
    let share = |percent: f64| {
        if days == 1 {
            json!(percent)
        } else {
            json!(null)
        }
    };
    json!({
        "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz",
        "fetchedAt": 1_798_344_000_000_u64, "stale": false,
        "days": days, "from": TO_MS - days * DAY_MS, "to": TO_MS, "daysStored": 12,
        "exchangeVolumeUsd": null,
        "apps": [
            { "id": "phantom", "name": "Phantom", "url": "https://phantom.com",
              "volumeUsd": 117_014_891.66, "previousVolumeUsd": 130_016_546.29,
              "sharePercent": share(2.25), "feesUsd": 56_682.43, "feeBps": 4.84,
              "walletsPerDay": 5337, "builderDexVolumeUsd": 15_788_281.6 },
            { "id": "kokoah", "name": "Kokoah", "url": null,
              "volumeUsd": 6_400_000.0, "previousVolumeUsd": null, "sharePercent": null,
              "feesUsd": null, "feeBps": null, "walletsPerDay": null,
              "builderDexVolumeUsd": null },
            { "id": "fomo", "name": "fomo", "url": "https://fomo.family",
              "volumeUsd": 223_000_000.0, "previousVolumeUsd": 111_500_000.0,
              "sharePercent": share(4.29), "feesUsd": 111_500.0, "feeBps": 5.0,
              "walletsPerDay": 9120, "builderDexVolumeUsd": 0.0 },
        ],
    })
}

fn apps(days: u64) -> Apps {
    Apps::read(&reply(days)).unwrap()
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let read = HyperliquidAppsSettings::from;
    let saved = |settings: &HyperliquidAppsSettings| serde_json::to_value(settings).unwrap();
    let defaults = HyperliquidAppsSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        (defaults.period(), defaults.sort(), defaults.descending()),
        (Days::Seven, Column::Volume, true)
    );
    let chosen = json!({ "period": "30d", "sort": "wallets", "reversed": true });
    assert_eq!(saved(&read(chosen.clone())), chosen);
    assert_eq!(read(json!({ "period": "7d", "sort": "volume" })), defaults);
    for odd in [
        json!({ "period": 7, "sort": "rank", "reversed": "yes" }),
        json!({ "period": "90d" }),
        json!(null),
    ] {
        assert_eq!(read(odd), defaults);
    }
}

#[test]
fn a_cell_reads_its_figure_and_says_why_there_is_none() {
    let apps = apps(1);
    let [fomo, phantom, kokoah] = &apps.apps[..] else {
        panic!("three apps, by volume");
    };
    let read = |app: &App| -> Vec<String> {
        Column::ALL
            .iter()
            .map(|column| cell_of(app, *column).0)
            .collect()
    };
    assert_eq!(
        read(phantom),
        [
            "Phantom", "$117.0M", "2.25%", "$56.68K", "4.84 bp", "5,337", "13.5%", "-10.00%"
        ]
    );
    assert_eq!(cell_of(phantom, Column::Change).1, Tone::Down);
    // Nothing on the exchanges others built is a figure.
    assert_eq!(cell_of(fomo, Column::Builder).0, "0.0%");
    assert_eq!(
        cell_of(fomo, Column::Change),
        ("+100.00%".to_owned(), Tone::Up)
    );
    assert_eq!(
        read(kokoah),
        ["Kokoah", "$6.400M", NONE, NONE, NONE, NONE, NONE, NONE]
    );

    assert_eq!(said_of(phantom, Column::Fees), "$56,682.43");
    assert_eq!(
        said_of(phantom, Column::FeeRate),
        "0.0484% of what is traded"
    );
    assert_eq!(
        said_of(phantom, Column::Change),
        "$130,016,546.29 in the days before"
    );
    assert!(said_of(kokoah, Column::Share).contains("has not recorded"));
    assert!(said_of(kokoah, Column::Change).contains("are not stored"));
    assert!(said_of(kokoah, Column::Builder).contains("does not have it"));
    let idle = App {
        volume: Some(0.0),
        previous_volume: Some(0.0),
        ..kokoah.clone()
    };
    assert_eq!(cell_of(&idle, Column::Change).0, NONE);
    assert!(said_of(&idle, Column::Change).contains("Nothing was traded"));
}

#[test]
fn the_strips_say_which_days_and_how_many_there_are() {
    assert_eq!(totals(&apps(1)), "3 apps · $346.4M traded");
    // `to` is the end of the last day.
    assert_eq!(summary(&apps(1)), "Dec 24 2026 · Known apps only");
    assert_eq!(
        summary(&apps(7)),
        "Dec 18 2026 – Dec 24 2026 · Known apps only"
    );
    assert_eq!(fetching(&apps(7)), None);
    assert_eq!(
        fetching(&apps(30)).unwrap(),
        "12 of 30 days: the ones before are still being fetched."
    );
    let bare = Apps::read(&json!({ "apps": [{ "name": "Phantom" }] })).unwrap();
    assert_eq!((totals(&bare).as_str(), fetching(&bare)), ("1 app", None));
    assert_eq!(summary(&bare), "Known apps only");

    assert_eq!(
        trouble(&Standing::Stale, Some("Dec 20 2026".to_owned())).unwrap(),
        "The newest day Lattice's server has is Dec 20 2026."
    );
    assert_eq!(trouble(&Standing::Ready, None), None);
}

#[component]
fn Listing() -> impl IntoElement {
    workspace_of(WidgetKind::HyperliquidApps, None)
}

#[component]
fn ByWallets() -> impl IntoElement {
    workspace_of(
        WidgetKind::HyperliquidApps,
        Some(json!({ "period": "1d", "sort": "wallets", "reversed": true })),
    )
}

/// A Ferris that has the apps.
fn served() -> Routes {
    let route = StubRoute::Handler(Arc::new(|request, sent| {
        let (_, query) = route_of(&request);
        let days = member(&query, "days").and_then(|days| days.parse().ok());
        answer(sent, 200, &reply(days.unwrap_or(7)));
    }));
    vec![(format!("GET {FERRIS}/v1/hyperliquid/apps*"), route)]
}

/// The names of the rows shown, top to bottom.
fn names(app: &Headless) -> Vec<String> {
    let mut shown: Vec<(f32, String)> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter_map(|node| {
            let text = node.text.as_ref()?.text.text.to_string();
            ["Phantom", "Kokoah", "fomo"]
                .contains(&text.as_str())
                .then_some((node.bounds.origin.y.0, text))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn the_apps_are_ordered_by_volume_and_a_missing_share_is_a_dash() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Listing>(), served());
    app.wait_for("Phantom").unwrap();
    assert_eq!(names(&app), ["fomo", "Phantom", "Kokoah"]);
    assert!(app.shows("Volume ▾") && !app.shows(LOADING) && !app.shows(EMPTY));
    // Over seven days no share is known: a dash, not 0.00%.
    assert!(app.shows(NONE) && !app.shows("0.00%") && !app.shows("2.25%"));
    assert!(reads(
        &app,
        "hyperliquid-apps-summary",
        "Dec 18 2026 – Dec 24 2026 · Known apps only"
    ));
    assert_eq!(asked(&network), ["/v1/hyperliquid/apps?days=7"]);
    // The columns fit the pane.
    let (_, table) = span(&app, "hyperliquid-apps-table");
    let (_, pane) = span(&app, "hyperliquid-apps");
    assert!((table - pane).abs() < 0.5, "{table} in {pane}");

    // Another order asks nothing; what lacks a figure comes last both ways.
    app.press("label:Sort by Fees").unwrap();
    app.wait_for("Fees ▾").unwrap();
    app.press("label:Sort by Fees").unwrap();
    app.wait_for("Fees ▴").unwrap();
    assert_eq!(names(&app), ["Phantom", "fomo", "Kokoah"]);
    assert_eq!(asked(&network).len(), 1);

    // Another period is another request, and says what of it is there yet.
    app.press("label:Period").unwrap();
    app.press("role:option[30D]").unwrap();
    app.wait_for(
        "id:hyperliquid-apps-fetching >> text:12 of 30 days: the ones before are still being \
         fetched.",
    )
    .unwrap();
    assert_eq!(asked(&network)[1..], ["/v1/hyperliquid/apps?days=30"]);
}

#[test]
fn a_saved_period_and_order_are_listed_as_saved() {
    let (mut app, network) = start(nsh_testing::windowed_root::<ByWallets>(), served());
    app.wait_for("Phantom").unwrap();
    assert_eq!(names(&app), ["Phantom", "fomo", "Kokoah"]);
    assert!(app.shows("2.25%"));
    assert_eq!(asked(&network), ["/v1/hyperliquid/apps?days=1"]);
}

#[test]
fn a_server_without_the_apps_is_said_so() {
    let routes: Routes = vec![(
        format!("{FERRIS}/*"),
        StubRoute::Handler(Arc::new(|_, sent| {
            answer(sent, 404, &json!({ "detail": "Not Found" }));
        })),
    )];
    let (mut app, _) = start(nsh_testing::windowed_root::<Listing>(), routes);
    app.wait_until("the server to be said to lack them", WAIT, |screen| {
        screen.shows(UNSERVED)
    })
    .unwrap();
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));
}
