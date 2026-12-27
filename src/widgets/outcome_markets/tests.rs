use std::{collections::HashMap, sync::Arc};

use nsh_core::prelude::*;
use nsh_testing::{DragOptions, Headless, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Charted, HISTORY_GONE, LOADING, List, Part, Row, UNSERVED, chance},
    settings::{Column, Group, OutcomeMarketsSettings},
    view::{cell_of, said_of, summary},
};
use crate::{
    data::ferris::{
        MarketSelection,
        outcomes::{OutcomeHistory, Outcomes},
    },
    layout,
    link::LinkColor,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind, WidgetSettings,
        common::{
            choice::Choice as _,
            ferris_bench::{
                FERRIS, Routes, answer, asked, asked_times, reads, route_of, span, start,
                start_manual, workspace, workspace_of,
            },
            figures::{NONE, Sign},
            table::{Rows as _, TableSettings as _, Tone},
        },
    },
};

const HOUR: f64 = 3_600_000.0;

fn outcome(id: &str, name: &str, figures: [Value; 4]) -> Value {
    let [probability, change, volume, shares] = figures;
    json!({ "id": id, "name": name, "probability": probability, "mid": null,
            "change24h": change, "volume24h": volume, "shares": shares })
}

/// The Fed's decision and a level without a price as the contract has them, a
/// level of BTC, a range, and something else.
fn reply() -> Value {
    let level = |id: &str, kind: &str, asset: &str, level: f64, figures| {
        json!({ "id": format!("o{id}"), "group": "price", "type": kind,
                "title": format!("{asset} {kind} {level} by 1 Jan 2027 00:00 UTC"),
                "asset": asset, "perp": asset, "level": level, "low": null, "high": null, "impliedPrice": null,
                "expiresAt": 1_798_761_600_000_u64, "outcomes": [outcome(id, "Yes", figures)] })
    };
    json!({
        "source": "Hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz/",
        "fetchedAt": 1_798_344_970_000_u64, "stale": false,
        "markets": [
            level("538920", "touch", "HYPE", 80.0, [json!(null), json!(null), json!(0), json!(0)]),
            { "id": "q816", "group": "rates", "type": "decision",
              "title": "Federal Open Market Committee January 2027 rate decision",
              "asset": null, "level": null, "low": null, "high": null, "impliedPrice": null,
              "expiresAt": 1_801_076_400_000_u64,
              "outcomes": [
                  outcome("660620", "Decrease",
                          [json!(0.007), json!(null), json!(50), json!(null)]),
                  outcome("660630", "Increase",
                          [json!(0.891), json!(0.012), json!(1_889_861), json!(9575)]),
                  outcome("660610", "No change",
                          [json!(0.102), json!(-0.002), json!(89_888), json!(11_313)]),
              ] },
            level("7", "above", "BTC", 55_000.0,
                  [json!(0.25), json!(0.05), json!(3_000_000), json!(120)]),
            { "id": "o9", "group": "price", "type": "range", "title": "BTC on 1 January",
              "asset": "BTC", "perp": "BTC", "level": null, "low": 40_000, "high": 60_000,
              "impliedPrice": 49_100, "expiresAt": 1_798_761_600_000_u64,
              "outcomes": [outcome("9", "Yes",
                                   [json!(null), json!(0.01), json!(700), json!(5)])] },
            { "id": "o8", "group": "other", "type": "other", "title": "A rocket lands",
              "asset": null, "expiresAt": null,
              "outcomes": [outcome("8", "Yes", [json!(0.9996), json!(0), json!(null), json!(1)])] },
        ],
    })
}

fn listed(group: Group, asset: Option<&str>, typed: &str) -> List {
    let prices = HashMap::from([("BTC".to_owned(), 50_000.0)]);
    List::of(
        &Outcomes::read(&reply()).unwrap(),
        group,
        asset,
        typed,
        &prices,
    )
}

/// The names of `list`'s rows by `column`, an outcome's after a dot.
fn ordered(list: &List, column: Column, descending: bool) -> Vec<String> {
    list.order(column, descending)
        .into_iter()
        .map(|place| {
            let row = &list.rows()[place];
            match row.part {
                Part::Outcome(_) => format!(".{}", row.name()),
                _ => row.name(),
            }
        })
        .collect()
}

const FED: &str = "Federal Open Market Committee January 2027 rate decision";

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let read = OutcomeMarketsSettings::from;
    let saved = |settings: &OutcomeMarketsSettings| serde_json::to_value(settings).unwrap();
    let defaults = OutcomeMarketsSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(
        (defaults.group(), defaults.sort(), defaults.descending()),
        (Group::All, Column::Volume, true)
    );
    assert_eq!((defaults.asset(), defaults.link()), (None, None));
    assert!(defaults.history());
    let chosen = json!({ "group": "rates", "asset": "BTC", "sort": "expiry", "reversed": true,
                         "history": false, "linkColor": "red" });
    assert_eq!(saved(&read(chosen.clone())), chosen);
    let odd = json!({ "group": "sports", "asset": 7, "sort": "odds", "history": "no",
                      "linkColor": "teal" });
    assert_eq!(read(odd), defaults);
    assert_eq!(read(json!(null)), defaults);
}

#[test]
fn a_market_sent_to_its_color_leaves_the_rows_of_its_coin() {
    let kind = WidgetKind::OutcomeMarkets;
    let linked = WidgetSettings::new(kind)
        .with_link(Some(LinkColor::Red))
        .unwrap();
    let pepe = MarketSelection {
        base: "1000PEPE".to_owned(),
        ..MarketSelection::bybit_btc_usdt()
    };
    assert_eq!(
        linked.with_market(&pepe).unwrap().to_value(),
        json!({ "asset": "PEPE", "linkColor": "red" })
    );
}

#[test]
fn markets_are_ranked_with_their_outcomes_under_them() {
    let list = listed(Group::All, None, "");
    // A question by what all its outcomes traded; one without a figure last,
    // after one that traded nothing.
    assert_eq!(
        ordered(&list, Column::Volume, true),
        [
            "BTC above 55,000",
            FED,
            ".Increase",
            ".No change",
            ".Decrease",
            "BTC on 1 January",
            "HYPE touches 80",
            "A rocket lands",
        ]
    );
    assert_eq!(
        ordered(&list, Column::Volume, false)[..3],
        ["HYPE touches 80", "BTC on 1 January", FED]
    );
    // By a figure it has none of, a question goes by its first outcome.
    assert_eq!(
        ordered(&list, Column::Probability, true)[..3],
        ["A rocket lands", FED, ".Increase"]
    );
    assert_eq!(
        ordered(&list, Column::Probability, false)[..2],
        [FED, ".Decrease"]
    );
    // By what they share, the outcomes stay as they came.
    let expiry = ordered(&list, Column::Expiry, false);
    assert_eq!(
        expiry[3..],
        [
            FED,
            ".Decrease",
            ".Increase",
            ".No change",
            "A rocket lands"
        ]
    );
}

#[test]
fn the_group_the_coin_and_the_search_pick_from_the_list() {
    let names = |group, asset, typed| ordered(&listed(group, asset, typed), Column::Market, false);
    assert_eq!(names(Group::Rates, None, "").len(), 4);
    assert_eq!(names(Group::Other, None, ""), ["A rocket lands"]);
    assert_eq!(
        names(Group::Prices, Some("BTC"), ""),
        ["BTC above 55,000", "BTC on 1 January"]
    );
    // As it is shown, by its title, and by an outcome, which brings the
    // whole question.
    assert_eq!(names(Group::All, None, "hype touches"), ["HYPE touches 80"]);
    assert_eq!(names(Group::All, None, "2027 above"), ["BTC above 55,000"]);
    assert_eq!(names(Group::All, None, "no change").len(), 4);
    assert!(names(Group::Rates, Some("BTC"), "").is_empty());

    let utc = ClockPrefs::default();
    assert_eq!(
        summary(&listed(Group::Rates, None, ""), utc),
        "1 of 5 markets · Thinly traded · as of Dec 27 04:16"
    );
    assert_eq!(
        summary(&listed(Group::All, None, ""), utc),
        "5 markets · Thinly traded · as of Dec 27 04:16"
    );
}

/// The row of `list` called `name`.
fn row<'a>(list: &'a List, name: &str) -> &'a Row {
    list.rows().iter().find(|row| row.name() == name).unwrap()
}

#[test]
fn a_cell_reads_its_figure_and_says_why_there_is_none() {
    let list = listed(Group::All, None, "");
    let utc = ClockPrefs::default();
    let read = |name: &str| -> Vec<String> {
        Column::ALL
            .iter()
            .map(|column| cell_of(row(&list, name), *column, utc).0)
            .collect()
    };
    assert_eq!(
        read("BTC above 55,000"),
        [
            "BTC above 55,000",
            "25.0%",
            "+5.00 pts",
            "+10.00%",
            "Jan 1 2027",
            "$3.000M",
            "120"
        ]
    );
    // No price is no chance of nothing; no trade is a figure.
    assert_eq!(
        read("HYPE touches 80"),
        ["HYPE touches 80", NONE, NONE, NONE, "Jan 1 2027", "$0", "0"]
    );
    // What a question has none of it leaves to its outcomes, and they what
    // they share to it.
    assert_eq!(read(FED), [FED, "", "", NONE, "Jan 27 2027", "$1.980M", ""]);
    assert_eq!(
        read("Increase"),
        ["Increase", "89.1%", "+1.20 pts", "", "", "$1.890M", "9,575"]
    );
    assert_eq!(read("BTC on 1 January")[1], "at 49,100");
    assert_eq!(read("A rocket lands")[1], ">99.9%");
    assert_eq!(
        cell_of(row(&list, "No change"), Column::Change, utc),
        ("-0.20 pts".to_owned(), Tone::Down)
    );
    assert_eq!(
        (chance(0.0), chance(1.0), chance(0.0002)),
        ("0.0%".into(), "100.0%".into(), "<0.1%".into())
    );

    let now = 1_798_344_970_000.0;
    let says = |name: &str, column| said_of(row(&list, name), column, utc, now);
    assert!(says("HYPE touches 80", Column::Probability).contains("not quoted on both sides"));
    assert!(says("HYPE touches 80", Column::Distance).contains("no price of HYPE came"));
    assert!(says("HYPE touches 80", Column::Market).contains("at any time before"));
    assert_eq!(
        says("BTC above 55,000", Column::Distance),
        "55,000 against BTC's mark price of 50000.0."
    );
    assert!(says("BTC on 1 January", Column::Probability).contains("puts BTC at 49,100"));
    assert_eq!(
        says("BTC above 55,000", Column::Expiry),
        "Jan 1 2027 00:00, in 4d 19h"
    );
}

#[test]
fn a_distance_is_from_the_perpetual_that_settles_it() {
    // Gold is XAU, and Hyperliquid's perpetual of it xyz:GOLD.
    let distance = |perp: Value| {
        let gold = json!({ "id": "o1", "group": "price", "type": "touch", "title": "Gold",
                           "asset": "XAU", "perp": perp, "level": 3_600,
                           "outcomes": [outcome("1", "Yes", [json!(null), json!(null), json!(null), json!(null)])] });
        let reply = Outcomes::read(&json!({ "markets": [gold] })).unwrap();
        let prices = HashMap::from([("xyz:GOLD".to_owned(), 3_000.0)]);
        List::of(&reply, Group::All, None, "", &prices).rows()[0].distance
    };
    assert_eq!(distance(json!("xyz:GOLD")), Some(3_600.0 / 3_000.0 - 1.0));
    // Without its name there is nothing to ask the price of.
    assert_eq!(distance(json!(null)), None);
}

#[test]
fn a_price_is_charted_in_percent_and_a_range_as_the_price_it_implies() {
    let outcomes = Outcomes::read(&reply()).unwrap();
    let history = OutcomeHistory::read(&json!({
        "history": [[0.0, 0.5], [HOUR, 0.6], [3.0 * HOUR, 0.455]],
    }))
    .unwrap();
    let charted = |id: &str| {
        let (market, outcome) = outcomes.outcome(id).unwrap();
        let charted = Charted::of(market, outcome);
        let bars = charted.bars(&history);
        assert_eq!(bars.len(), 3);
        let readout = charted.readout(&bars);
        (charted.name, readout.value, readout.change, readout.sign)
    };
    assert_eq!(
        charted("660630"),
        (
            format!("{FED}: Increase"),
            "45.5%".into(),
            "-4.50 pts".into(),
            Sign::Down
        )
    );
    assert_eq!(
        charted("9"),
        (
            "BTC on 1 January".into(),
            "49,100".into(),
            "-1.80%".into(),
            Sign::Down
        )
    );
}

#[component]
fn Listing() -> impl IntoElement {
    workspace_of(WidgetKind::OutcomeMarkets, None)
}

#[component]
fn OfBitcoin() -> impl IntoElement {
    workspace_of(
        WidgetKind::OutcomeMarkets,
        Some(json!({ "asset": "BTC", "history": false })),
    )
}

/// One beside a widget of its color.
#[component]
fn Linked() -> impl IntoElement {
    workspace(|workspace| {
        layout::spawn(workspace, WidgetKind::OutcomeMarkets);
        let widget = layout::widget_ids(workspace).into_iter().next().unwrap();
        layout::spawn(workspace, WidgetKind::CorrelationFinder);
        let blue = WidgetSettings::read(
            WidgetKind::OutcomeMarkets,
            json!({ "linkColor": "blue", "history": false }),
        );
        assert!(layout::set_tab_settings(workspace, widget, &blue));
    })
}

/// Ferris with the markets, the history of each but one that settled, and
/// Hyperliquid's catalog of one market.
fn served() -> Routes {
    let route = StubRoute::Handler(Arc::new(|request, sent| {
        let (path, _) = route_of(&request);
        let history =
            |points: Value| json!({ "stale": false, "interval": "1h", "history": points });
        let every = json!({ "state": "supported", "supportedProducts": ["perp"],
                            "marketScope": "marketSpecific" });
        let (status, body) = match path.as_str() {
            "/v1/outcomes" => (200, reply()),
            "/v1/outcomes/7/history" => (200, history(json!([[0, 0.2], [3_600_000, 0.245]]))),
            "/v1/outcomes/660630/history" => {
                (200, history(json!([[0, 0.66001], [3_600_000, 0.8897]])))
            }
            "/v1/capabilities" => (
                200,
                json!({ "exchanges": [{ "exchange": "hyperliquid",
                                        "features": { "fetchMarkets": every } }] }),
            ),
            "/v1/fetchMarkets" => (
                200,
                json!([{ "symbol": "HYPE/USDC", "base": "HYPE", "quote": "USDC", "type": "perp",
                         "active": true, "marketId": "perp:HYPE", "exchangeMarketId": "HYPE",
                         "settle": "USDC", "info": { "exchangeSymbol": "HYPE" } }]),
            ),
            _ => (
                404,
                json!({ "code": "NOT_FOUND", "message": "no such outcome" }),
            ),
        };
        answer(sent, status, &body);
    }));
    vec![
        (format!("GET {FERRIS}/*"), route.clone()),
        (format!("POST {FERRIS}/*"), route),
    ]
}

/// The list and the histories asked for, in order.
fn outcomes_asked(network: &nsh_testing::StubNetwork) -> Vec<String> {
    let mut asked = asked(network);
    asked.retain(|route| route.starts_with("/v1/outcomes"));
    asked
}

fn top(app: &Headless, says: &str) -> f32 {
    let nodes = app.screen().layout_nodes();
    let mut tops = nodes.iter().filter_map(|node| {
        let text = node.text.as_ref()?;
        (text.text.text.as_str() == says).then_some(node.bounds.origin.y.0)
    });
    tops.next().unwrap_or_else(|| panic!("no `{says}`"))
}

#[test]
fn the_markets_are_ranked_and_the_pressed_one_is_charted() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Listing>(), served());
    app.wait_for("BTC above 55,000").unwrap();
    assert!(!app.shows(LOADING) && !app.shows(UNSERVED));
    let order = [
        "BTC above 55,000",
        FED,
        "Increase",
        "Decrease",
        "HYPE touches 80",
    ];
    let tops: Vec<f32> = order.iter().map(|name| top(&app, name)).collect();
    assert!(tops.is_sorted(), "{tops:?}");
    // The level nobody quotes has no probability, rather than none.
    assert!(app.shows(NONE) && !app.shows("0.0%"));
    // The columns fit the pane.
    let (_, table) = span(&app, "outcome-markets-table");
    let (_, pane) = span(&app, "outcome-markets");
    assert!((table - pane).abs() < 0.5, "{table} in {pane}");

    // Until a row is pressed, the first one is charted.
    app.wait_for("id:outcome-markets-price >> text:24.5%")
        .unwrap();
    assert!(reads(&app, "outcome-markets-charted", "BTC above 55,000"));
    app.press("text:Increase").unwrap();
    app.wait_for("id:outcome-markets-price >> text:89.0%")
        .unwrap();
    assert!(reads(
        &app,
        "outcome-markets-charted",
        &format!("{FED}: Increase")
    ));
    assert!(reads(&app, "outcome-markets-moved", "+22.97 pts"));
    assert_eq!(
        outcomes_asked(&network),
        [
            "/v1/outcomes",
            "/v1/outcomes/7/history?interval=1h",
            "/v1/outcomes/660630/history?interval=1h",
        ]
    );

    // One whose history went says so.
    app.press("text:HYPE touches 80").unwrap();
    app.wait_for(HISTORY_GONE).unwrap();

    // Another group charts one of its own, and asks for no other list.
    app.press("label:Group").unwrap();
    app.press("role:option[Rates]").unwrap();
    app.wait_until("the first of the group to be charted", WAIT, |screen| {
        !screen.shows("HYPE touches 80")
    })
    .unwrap();
    app.wait_for("id:outcome-markets-price >> text:89.0%")
        .unwrap();
    assert_eq!(asked_times(&network, "/v1/outcomes"), 1);

    // The settings hide the chart.
    app.press("Widget settings").unwrap();
    app.press("id:outcome-markets-settings >> label:Price History")
        .unwrap();
    app.wait_for_gone("id:outcome-markets-chart", WAIT).unwrap();
}

#[test]
fn a_pane_too_short_for_both_has_no_chart_and_asks_for_none() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Listing>(), served());
    app.wait_for("id:outcome-markets-chart").unwrap();
    app.drag(
        "id:pane-resize-1",
        point(px(0.0), px(-260.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_for_gone("id:outcome-markets-chart", WAIT).unwrap();
    let before = outcomes_asked(&network).len();
    app.press("text:BTC above 55,000").unwrap();
    app.wait(std::time::Duration::from_millis(200)).unwrap();
    assert_eq!(outcomes_asked(&network).len(), before);
    assert!(app.shows("BTC above 55,000"));
}

#[test]
fn the_bar_shows_the_coin_and_a_press_lets_it_go() {
    let (mut app, network) = start(nsh_testing::windowed_root::<OfBitcoin>(), served());
    app.wait_for("BTC on 1 January").unwrap();
    assert!(reads(&app, "outcome-markets-coin", "BTC"));
    assert!(!app.shows("HYPE touches 80") && !app.shows(FED));
    app.press("id:outcome-markets-coin").unwrap();
    app.wait_for("HYPE touches 80").unwrap();
    assert!(!app.screen().matches("id:outcome-markets-coin").unwrap());
    // The chart is off: no history was asked for.
    assert_eq!(outcomes_asked(&network), ["/v1/outcomes"]);
}

#[test]
fn a_press_sends_the_rows_coin_to_the_link_color() {
    let (mut app, network) = start_manual(nsh_testing::windowed_root::<Linked>(), served());
    app.wait_for("id:outcome-markets >> text:HYPE touches 80")
        .unwrap();
    // The row is a button once its coin's market is known: the catalogs are
    // asked for once the app has started.
    app.run_for(std::time::Duration::from_secs(6)).unwrap();
    assert!(asked_times(&network, "/v1/fetchMarkets") > 0);
    app.press("id:outcome-markets >> text:HYPE touches 80")
        .unwrap();
    app.wait_for("id:correlation-finder >> text:HYPE/USDC")
        .unwrap();
}

#[test]
fn a_server_without_the_markets_is_said_so() {
    let routes: Routes = vec![(
        format!("{FERRIS}/*"),
        StubRoute::Handler(Arc::new(|_, sent| {
            answer(sent, 404, &json!({ "detail": "Not Found" }));
        })),
    )];
    let (mut app, _) = start(nsh_testing::windowed_root::<Listing>(), routes);
    app.wait_for(&format!("text:{UNSERVED}")).unwrap();
    assert!(!app.shows(LOADING));
    assert!(!app.screen().matches("id:outcome-markets-chart").unwrap());
}
