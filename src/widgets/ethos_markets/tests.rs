use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{self, Table, Tone},
    settings::{Column, EthosMarketsSettings},
    view,
};
use crate::{
    data::ferris::ethos::Markets,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            ethos::Unit,
            ethos_bench::{asked, start, start_losing, workspace_of},
            figures::NONE,
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: the most traded over the day first, in WHUF.
    let defaults = EthosMarketsSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.sort(), defaults.descending(), defaults.unit()),
        (Column::Volume24h, true, Unit::Whuf)
    );
    let written = json!({ "sort": "volume24h", "reversed": false, "unit": "whuf" });
    assert_eq!(EthosMarketsSettings::from(written), defaults);

    // Each choice under its id.
    let saved = json!({ "sort": "score", "reversed": true, "unit": "usd" });
    let settings = EthosMarketsSettings::from(saved.clone());
    assert_eq!(
        (settings.sort(), settings.descending(), settings.unit()),
        (Column::Score, false, Unit::Usd)
    );
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);

    // A press on a title orders by it, its usual way first, then the
    // other; a name reads from A.
    let by_name = defaults.clone().sorted_by(Column::Name);
    assert_eq!(
        (by_name.sort(), by_name.descending()),
        (Column::Name, false)
    );
    assert_eq!(
        serde_json::to_value(&by_name).unwrap(),
        json!({ "sort": "name" })
    );
    let reversed = by_name.sorted_by(Column::Name);
    assert!(reversed.descending());
    let back = reversed.sorted_by(Column::Volume24h);
    assert_eq!(back, defaults);
    assert!(!back.sorted_by(Column::Volume24h).descending());
    // The rank and the level order nothing.
    assert_eq!(defaults.clone().sorted_by(Column::Rank), defaults);
    assert_eq!(defaults.clone().sorted_by(Column::Level), defaults);

    // What it does not know, or of the wrong type, is the default.
    let damaged = EthosMarketsSettings::from(json!({
        "sort": "level", "reversed": "yes", "unit": 7,
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(EthosMarketsSettings::from(json!("score")), defaults);
    assert!(
        Column::ALL
            .iter()
            .all(|column| Column::from_id(column.id()) == Some(*column))
    );
}

fn list() -> Markets {
    let person = |name: &str, handle: &str, score: f64, level: &str| {
        json!({ "userkey": format!("x:{handle}"), "displayName": name, "username": handle,
            "score": score, "level": level })
    };
    Markets::read(&json!({
        "fetchedAt": 1_795_268_687_000_u64,
        "whufUsd": 0.5,
        "summary": { "backing": 4512.34, "volume24h": 66.34 },
        "markets": [
            { "id": 20, "subject": person("Brandon S", "TrenchmadeB", 1406.0, "known"),
              "trustPrice": 0.41449915801499737, "distrustPrice": 0.5855008419850026,
              "backing": 48.56468005517073, "volume24h": 28.990352557441973,
              "volumeTotal": 7081.040208629957, "priceChange24h": -14.836170159889262 },
            { "id": 14, "subject": person("ethos", "ethos_network", 2386.0, "distinguished"),
              "trustPrice": 0.912, "distrustPrice": 0.088, "backing": 1200.0,
              "volume24h": 12.5, "volumeTotal": 3100.0, "priceChange24h": 1.25 },
            { "id": 5, "subject": person("Serpin Taxt", "serpinxbt", 2000.0, "exemplary"),
              "trustPrice": 0.792, "distrustPrice": 0.208, "backing": 4_000_000.0,
              "volume24h": 0.0, "volumeTotal": 950.5, "priceChange24h": 0.001 },
            { "id": 31, "trustPrice": 0.5, "distrustPrice": 0.5 },
        ],
    }))
    .unwrap()
}

#[test]
fn rows_are_ordered_and_narrowed_with_what_a_column_lacks_last() {
    let list = list();
    let ids = |search: &str, column: Column, descending: bool| -> Vec<u64> {
        session::order_of(&list, search, column, descending)
            .into_iter()
            .map(|place| list.markets[place].id)
            .collect()
    };
    // The list's own order is the most traded over the day first.
    assert_eq!(ids("", Column::Volume24h, true), [20, 14, 5, 31]);
    // The other way round, a row with no figure is still last.
    assert_eq!(ids("", Column::Volume24h, false), [5, 14, 20, 31]);
    assert_eq!(ids("", Column::Trust, true), [14, 5, 31, 20]);
    assert_eq!(ids("", Column::Change, true), [14, 5, 20, 31]);
    assert_eq!(ids("", Column::Score, false), [20, 5, 14, 31]);
    assert_eq!(ids("", Column::Backing, true), [5, 14, 20, 31]);
    // Names read regardless of case; a market with no person goes by its
    // number.
    assert_eq!(ids("", Column::Name, false), [20, 14, 31, 5]);
    // A search names a person or their handle, whatever its case.
    assert_eq!(ids(" SERPIN ", Column::Volume24h, true), [5]);
    assert_eq!(ids("trenchmade", Column::Volume24h, true), [20]);
    assert_eq!(ids("e", Column::Score, true), [14, 5, 20]);
    assert!(ids("zzz", Column::Volume24h, true).is_empty());

    // A table's row keeps its rank by the day's volume whatever the order.
    let table = Table::of(
        Some(std::rc::Rc::new(list.clone())),
        "",
        Column::Score,
        true,
    );
    assert_eq!(table.len(), 4);
    let (rank, row) = table.row(0).unwrap();
    assert_eq!((rank, row.id), (2, 14));
    assert!(table.row(4).is_none());
    assert_eq!(Table::default().len(), 0);
}

#[test]
fn cells_read_prices_amounts_and_scores_and_tone_what_moved() {
    let list = list();
    let read = |at: usize, column: Column, unit: Unit| {
        session::cell_of(at + 1, &list.markets[at], column, unit, list.whuf_usd)
    };
    let cell = |text: &str, tone: Tone| (text.to_owned(), tone);
    let whuf = Unit::Whuf;
    assert_eq!(read(0, Column::Rank, whuf), cell("1", Tone::Faint));
    assert_eq!(read(0, Column::Name, whuf), cell("Brandon S", Tone::Plain));
    assert_eq!(read(0, Column::Trust, whuf), cell("0.4145", Tone::Plain));
    assert_eq!(read(0, Column::Distrust, whuf), cell("0.5855", Tone::Muted));
    assert_eq!(read(0, Column::Change, whuf), cell("-14.84%", Tone::Down));
    assert_eq!(read(1, Column::Change, whuf), cell("+1.25%", Tone::Up));
    // What rounds to nothing has no color.
    assert_eq!(read(2, Column::Change, whuf), cell("0.00%", Tone::Muted));
    assert_eq!(read(0, Column::Volume24h, whuf), cell("28.99", Tone::Plain));
    assert_eq!(read(0, Column::Volume, whuf), cell("7,081", Tone::Plain));
    assert_eq!(read(0, Column::Backing, whuf), cell("48.56", Tone::Plain));
    assert_eq!(read(2, Column::Backing, whuf), cell("4.00M", Tone::Plain));
    assert_eq!(read(0, Column::Score, whuf), cell("1,406", Tone::Plain));
    assert_eq!(read(0, Column::Level, whuf), cell("Known", Tone::Muted));
    // Amounts in dollars at Ethos's rate; a price stays in WHUF.
    assert_eq!(
        read(0, Column::Volume24h, Unit::Usd),
        cell("$14.50", Tone::Plain)
    );
    assert_eq!(
        read(0, Column::Volume, Unit::Usd),
        cell("$3.541K", Tone::Plain)
    );
    assert_eq!(
        read(0, Column::Trust, Unit::Usd),
        cell("0.4145", Tone::Plain)
    );
    // What a row lacks is a dash.
    assert_eq!(read(3, Column::Name, whuf), cell("Market 31", Tone::Plain));
    for column in [
        Column::Change,
        Column::Volume24h,
        Column::Volume,
        Column::Backing,
        Column::Score,
        Column::Level,
    ] {
        assert_eq!(read(3, column, whuf), cell(NONE, Tone::Faint), "{column:?}");
    }

    // The strip: what shows, what every market holds and traded, and when
    // it is from.
    let utc = ClockPrefs::default();
    assert_eq!(
        view::summary(&list, 4, whuf, utc),
        "4 markets · 4,512 WHUF backing · 66.34 WHUF 24h volume · as of Nov 21 13:44"
    );
    assert_eq!(
        view::summary(&list, 1, Unit::Usd, utc),
        "1 of 4 markets · $2.256K backing · $33.17 24h volume · as of Nov 21 13:44"
    );
    let one = Markets::read(&json!({ "markets": [{ "id": 1 }] })).unwrap();
    assert_eq!(view::summary(&one, 1, whuf, utc), "1 market");
    // Dollars with no rate are left out.
    assert_eq!(view::summary(&one, 1, Unit::Usd, utc), "1 market");
    assert_eq!(
        view::summary(&Markets::default(), 0, whuf, utc),
        "0 markets"
    );
}

/// One listing the markets as they come.
#[component]
fn Listing() -> impl IntoElement {
    workspace_of(WidgetKind::EthosMarkets, None)
}

/// One saved ordered by score, in dollars.
#[component]
fn Scored() -> impl IntoElement {
    workspace_of(
        WidgetKind::EthosMarkets,
        Some(json!({ "sort": "score", "unit": "usd" })),
    )
}

/// Where a view with a test id is laid out: its left edge and its width.
fn span(app: &Headless, test_id: &str) -> (f32, f32) {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    (node.bounds.origin.x.0, node.bounds.size.width.0)
}

/// The names of the rows shown, top to bottom.
fn names(app: &Headless) -> Vec<String> {
    const NAMES: [&str; 4] = ["Brandon S", "Ethos", "Serpin Taxt", "Market 31"];
    let mut shown: Vec<(f32, String)> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter_map(|node| {
            let text = node.text.as_ref()?.text.text.as_str();
            // A person's name is followed by their handle; the credit and the
            // widget's title are not rows.
            let name = NAMES.iter().find(|name| {
                text == **name && name.starts_with("Market")
                    || text.starts_with(&format!("{name}\u{2002}"))
            })?;
            Some((node.bounds.origin.y.0, (*name).to_owned()))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.dedup_by(|a, b| a.1 == b.1);
    shown.into_iter().map(|(_, name)| name).collect()
}

/// The table's width with the person's column at its narrowest.
const NARROWEST: f32 = 872.0;

#[test]
fn the_table_lists_markets_by_volume_and_orders_searches_and_converts_them() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Listing>());

    // Every market, the most traded first, with what the strip says.
    app.wait_for("0.4145").unwrap();
    for shown in [
        "Brandon S\u{2002}@TrenchmadeB",
        "Ethos\u{2002}@ethos_network",
        "0.5855",
        "-14.84%",
        "+1.25%",
        "28.99",
        "7,081",
        "48.56",
        "1,406",
        "Known",
        "Distinguished",
        "Market 31",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    const SUMMARY: &str = "id:ethos-markets-summary >> text:";
    app.wait_for(&format!(
        "{SUMMARY}4 markets · 4,512 WHUF backing · 66.34 WHUF 24h volume · as of Nov 21 13:44"
    ))
    .unwrap();
    assert!(
        app.screen()
            .matches("id:ethos-markets-credit >> text:Ethos")
            .unwrap()
    );
    assert!(app.screen().matches("label:Open Ethos").unwrap());
    assert!(!app.shows("Loading markets…") && !app.shows("Ethos is not answering"));
    assert_eq!(
        names(&app),
        ["Brandon S", "Ethos", "Serpin Taxt", "Market 31"]
    );

    // The titles sit side by side across the table, which is as wide as
    // its columns at their narrowest in a pane with no more room.
    assert!((view::fixed_width() + 190.0 - NARROWEST).abs() < 0.5);
    let (table_left, table_width) = span(&app, "ethos-markets-table");
    let (_, pane_width) = span(&app, "ethos-markets");
    assert!(pane_width < NARROWEST, "the pane is {pane_width} wide");
    assert!((table_width - NARROWEST).abs() < 0.5, "{table_width}");
    let mut edge = table_left;
    for column in Column::ALL {
        let (left, width) = span(&app, &format!("ethos-markets-title-{}", column.id()));
        assert!(
            (left - edge).abs() < 0.5,
            "{column:?} at {left}, after {edge}"
        );
        edge = left + width;
    }
    assert!((edge - (table_left + table_width)).abs() < 0.5);

    // A title orders the rows by its column, and again the other way round.
    app.press("label:Sort by Person").unwrap();
    app.wait_for("Person ▴").unwrap();
    assert_eq!(
        names(&app),
        ["Brandon S", "Ethos", "Market 31", "Serpin Taxt"]
    );
    app.press("label:Sort by Score").unwrap();
    app.wait_for("Score ▾").unwrap();
    assert_eq!(
        names(&app),
        ["Ethos", "Serpin Taxt", "Brandon S", "Market 31"]
    );
    app.press("label:Sort by Score").unwrap();
    app.wait_for("Score ▴").unwrap();
    // The market with no score is still last.
    assert_eq!(
        names(&app),
        ["Brandon S", "Serpin Taxt", "Ethos", "Market 31"]
    );

    // The select counts amounts in dollars, at the reply's rate.
    app.press("label:Unit").unwrap();
    app.press("role:option[USD]").unwrap();
    app.wait_for("$14.50").unwrap();
    assert!(app.shows("$3.541K") && app.shows("0.4145"));
    app.wait_for(&format!(
        "{SUMMARY}4 markets · $2.256K backing · $33.17 24h volume · as of Nov 21 13:44"
    ))
    .unwrap();

    // A search narrows the rows to the people it names.
    app.type_text("id:ethos-markets-search", "serpin").unwrap();
    app.wait_for_gone("Brandon S", WAIT).unwrap();
    assert_eq!(names(&app), ["Serpin Taxt"]);
    app.wait_for(&format!(
        "{SUMMARY}1 of 4 markets · $2.256K backing · $33.17 24h volume · as of Nov 21 13:44"
    ))
    .unwrap();
    app.clear("id:ethos-markets-search").unwrap();
    app.type_text("id:ethos-markets-search", "zzz").unwrap();
    app.wait_for("No markets match.").unwrap();
    app.clear("id:ethos-markets-search").unwrap();
    app.wait_for("Market 31").unwrap();

    // One request carried every order, unit and search.
    assert_eq!(asked(&network), ["/v1/ethos/markets?limit=1000"]);

    // In a pane wider than the columns the table fills it, the person's
    // column taking the room the others leave.
    assert!((span(&app, "ethos-markets-title-name").1 - 190.0).abs() < 0.5);
    app.set_viewport(Size::new(px(2600.0), px(800.0))).unwrap();
    app.wait(std::time::Duration::from_millis(200)).unwrap();
    let (_, pane_width) = span(&app, "ethos-markets");
    let (_, table_width) = span(&app, "ethos-markets-table");
    assert!(pane_width > NARROWEST, "the pane is {pane_width} wide");
    assert!(
        (table_width - pane_width).abs() < 0.5,
        "{table_width} in {pane_width}"
    );
    let name_width = span(&app, "ethos-markets-title-name").1;
    assert!((name_width - (190.0 + pane_width - NARROWEST)).abs() < 0.5);
}

#[test]
fn a_saved_order_and_unit_are_listed_as_saved() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Scored>());
    app.wait_for("$14.50").unwrap();
    app.wait_for("Score ▾").unwrap();
    assert_eq!(
        names(&app),
        ["Ethos", "Serpin Taxt", "Brandon S", "Market 31"]
    );
    assert_eq!(asked(&network), ["/v1/ethos/markets?limit=1000"]);
}

#[test]
fn a_list_ethos_lost_is_a_failure_that_says_so() {
    // Ferris passes Ethos's `404` on as `NOT_FOUND`: the markets exist, so
    // it is a failure, not a list of nothing.
    let (mut app, _network) = start_losing(
        nsh_testing::windowed_root::<Listing>(),
        "markets?*",
        std::time::Duration::ZERO,
    );
    app.wait_for("id:ethos-markets-warning >> text:Could not load the markets: not found on Ethos")
        .unwrap();
    assert!(!app.shows("Loading markets…"));
}
