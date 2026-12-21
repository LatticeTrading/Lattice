use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::{Headless, WAIT};
use serde_json::json;

use super::{
    session::{self, EMPTY, LOADING},
    settings::{BitcoinMiningPoolsSettings, Column, DEFAULT_PERIOD},
    view,
};
use crate::{
    data::ferris::bitcoin::{Period, Pools},
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            bitcoin::testing::{self, Mood},
            choice::Choice as _,
            ferris_bench::{asked, asked_times, start, start_manual, tabbed, workspace_of},
            figures::NONE,
            table::{self, TableSettings as _, Tone},
        },
    },
};

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing: a week, most blocks first.
    let defaults = BitcoinMiningPoolsSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (defaults.period(), defaults.sort(), defaults.descending()),
        (Period::W1, Column::Blocks, true)
    );
    assert_eq!(DEFAULT_PERIOD, Period::W1);
    let written = json!({ "period": "1w", "sort": "blocks", "reversed": false });
    assert_eq!(BitcoinMiningPoolsSettings::from(written), defaults);

    // Each choice under its id; a name reads from A until reversed.
    let saved = json!({ "period": "1y", "sort": "name" });
    let settings = BitcoinMiningPoolsSettings::from(saved.clone());
    assert_eq!(
        (settings.period(), settings.sort(), settings.descending()),
        (Period::Y1, Column::Name, false)
    );
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    let saved = json!({ "sort": "feeDelta", "reversed": true });
    let settings = BitcoinMiningPoolsSettings::from(saved.clone());
    assert_eq!(
        (settings.sort(), settings.descending()),
        (Column::FeeDelta, false)
    );
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);

    // A press on a title orders by it, again the other way round, and on
    // another starts that one over.
    let pressed = defaults.clone().sorted_by(Column::Empty);
    assert_eq!(
        (pressed.sort(), pressed.descending()),
        (Column::Empty, true)
    );
    let again = pressed.sorted_by(Column::Empty);
    assert_eq!((again.sort(), again.descending()), (Column::Empty, false));
    let other = again.clone().sorted_by(Column::Blocks);
    assert_eq!(other, defaults);
    // The rank is no order of its own.
    assert_eq!(again.clone().sorted_by(Column::Rank), again);

    // What it does not know, of the wrong type, or a period the ranking
    // does not take (two hours) is the default.
    let damaged = BitcoinMiningPoolsSettings::from(json!({
        "period": "2h", "sort": "rank", "reversed": "yes",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(
        BitcoinMiningPoolsSettings::from(json!({ "period": 7, "sort": "hashrate" })),
        defaults
    );
    assert_eq!(BitcoinMiningPoolsSettings::from(json!(null)), defaults);
    assert_eq!(defaults.clone().with_period(Period::Y4), defaults);
    assert!(
        Column::ALL
            .iter()
            .all(|column| Column::from_id(column.id()) == Some(*column))
    );
}

/// A week's ranking as Ferris sends it, cut short: a pool with no fee
/// figure, as mempool.space has for one whose blocks it did not audit.
fn ranking() -> Pools {
    Pools::read(&json!({
        "source": "mempool.space", "sourceUrl": "https://mempool.space/graphs/mining/pools",
        "fetchedAt": 1_797_759_126_700_u64, "stale": false, "period": "1w",
        "blockCount": 951, "estimatedHashrate": 8.833_780_791_867_59e20,
        "pools": [
            { "slug": "foundryusa", "name": "Foundry USA", "link": "https://foundrydigital.com",
              "rank": 1, "blockCount": 236, "share": 0.248_159_831_756_046_27, "emptyBlocks": 0,
              "avgMatchRate": 99.98, "avgFeeDelta": -0.018_919_38 },
            { "slug": "antpool", "name": "AntPool", "link": "https://www.antpool.com",
              "rank": 2, "blockCount": 201, "share": 0.211_356_466_876_971_6, "emptyBlocks": 1,
              "avgMatchRate": 99.39, "avgFeeDelta": -0.041_965_66 },
            { "slug": "f2pool", "name": "F2Pool", "link": "https://www.f2pool.com",
              "rank": 3, "blockCount": 130, "share": 0.136_698_212_407_991_6, "emptyBlocks": 2,
              "avgMatchRate": 99.2, "avgFeeDelta": 0.006_632_26 },
            { "slug": "braiinssolo", "name": "Braiins Solo", "link": "https://solo.braiins.com",
              "rank": 17, "blockCount": 1, "share": 0.001_051_524_710_830_704_6,
              "emptyBlocks": 0, "avgMatchRate": 100, "avgFeeDelta": null },
        ],
    }))
    .unwrap()
}

/// The names of `ranking`'s pools in the order `column` gives them.
fn ordered(ranking: &Pools, column: Column, descending: bool) -> Vec<&str> {
    table::order_of(ranking, column, descending, |_| true)
        .into_iter()
        .map(|place| ranking.pools[place].name.as_str())
        .collect()
}

#[test]
fn pools_are_ordered_by_a_column_with_what_it_lacks_last() {
    let ranking = ranking();
    const RANKED: [&str; 4] = ["Foundry USA", "AntPool", "F2Pool", "Braiins Solo"];
    assert_eq!(ordered(&ranking, Column::Blocks, true), RANKED);
    assert_eq!(ordered(&ranking, Column::Rank, false), RANKED);
    assert_eq!(
        ordered(&ranking, Column::Blocks, false),
        ["Braiins Solo", "F2Pool", "AntPool", "Foundry USA"]
    );
    assert_eq!(
        ordered(&ranking, Column::Name, false),
        ["AntPool", "Braiins Solo", "F2Pool", "Foundry USA"]
    );
    // Ties keep their order by blocks.
    assert_eq!(
        ordered(&ranking, Column::Empty, true),
        ["F2Pool", "AntPool", "Foundry USA", "Braiins Solo"]
    );
    assert_eq!(
        ordered(&ranking, Column::Health, true),
        ["Braiins Solo", "Foundry USA", "AntPool", "F2Pool"]
    );
    // A pool with no figure comes last either way.
    assert_eq!(
        ordered(&ranking, Column::FeeDelta, true),
        ["F2Pool", "Foundry USA", "AntPool", "Braiins Solo"]
    );
    assert_eq!(
        ordered(&ranking, Column::FeeDelta, false),
        ["AntPool", "Foundry USA", "F2Pool", "Braiins Solo"]
    );

    // The shares' bars are drawn against the largest share.
    let largest = session::largest(&ranking);
    assert_eq!(session::bar(&ranking.pools[0], largest), 1.0);
    assert!((session::bar(&ranking.pools[2], largest) - 130.0 / 236.0).abs() < 1e-4);
    // A pool with no share has no bar, as none has in a ranking of none.
    let bare = Pools::read(&json!({ "pools": [{ "name": "Unknown" }] })).unwrap();
    assert_eq!(session::bar(&bare.pools[0], largest), 0.0);
    assert_eq!(session::bar(&bare.pools[0], session::largest(&bare)), 0.0);
}

#[test]
fn cells_read_short_figures_and_tone_what_moved() {
    let ranking = ranking();
    let read = |pool: usize, column: Column| {
        let (text, tone) = session::cell_of(&ranking.pools[pool], column);
        (text, tone)
    };
    let cell = |text: &str, tone: Tone| (text.to_owned(), tone);
    assert_eq!(read(0, Column::Rank), cell("1", Tone::Faint));
    assert_eq!(read(3, Column::Rank), cell("17", Tone::Faint));
    assert_eq!(read(0, Column::Name), cell("Foundry USA", Tone::Plain));
    assert_eq!(read(0, Column::Blocks), cell("236", Tone::Plain));
    assert_eq!(read(0, Column::Share), cell("24.82%", Tone::Plain));
    assert_eq!(read(3, Column::Share), cell("0.11%", Tone::Plain));
    assert_eq!(read(0, Column::Empty), cell("0", Tone::Faint));
    assert_eq!(read(2, Column::Empty), cell("2", Tone::Plain));
    assert_eq!(read(2, Column::Health), cell("99.20%", Tone::Muted));
    // A fee delta is a fraction, written in percent and toned by its sign.
    assert_eq!(read(0, Column::FeeDelta), cell("-1.89%", Tone::Down));
    assert_eq!(read(2, Column::FeeDelta), cell("+0.66%", Tone::Up));
    assert_eq!(read(3, Column::FeeDelta), cell(NONE, Tone::Faint));

    // A pool with nothing but its name.
    let bare = Pools::read(&json!({ "pools": [{ "name": "Unknown", "share": "most" }] })).unwrap();
    for &column in Column::ALL {
        let (text, _) = session::cell_of(&bare.pools[0], column);
        let expected = if column == Column::Name {
            "Unknown"
        } else {
            NONE
        };
        assert_eq!(text, expected, "{column:?}");
    }

    // What the bar and the strip say of a ranking.
    let utc = ClockPrefs::default();
    assert_eq!(view::totals(&ranking), "951 blocks · est. 883.4 EH/s");
    assert_eq!(view::summary(&ranking, utc), "4 pools · as of Dec 20 09:32");
    assert_eq!(view::totals(&bare), "");
    assert_eq!(view::summary(&bare, utc), "1 pool");
}

/// One ranking a week's pools.
#[component]
fn Listing() -> impl IntoElement {
    workspace_of(WidgetKind::BitcoinMiningPools, None)
}

/// One saved ranking a year's pools, their names from A.
#[component]
fn Named() -> impl IntoElement {
    workspace_of(
        WidgetKind::BitcoinMiningPools,
        Some(json!({ "period": "1y", "sort": "name" })),
    )
}

/// Two ranking the same period, in one pane.
#[component]
fn Twice() -> impl IntoElement {
    tabbed(
        WidgetKind::BitcoinMiningPools,
        WidgetKind::BitcoinMiningPools,
    )
}

/// Whether the part `id` of the widget reads `read`.
fn reads(app: &Headless, id: &str, read: &str) -> bool {
    app.screen()
        .matches(&format!("id:bitcoin-mining-pools-{id} >> text:{read}"))
        .unwrap()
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
    const NAMES: [&str; 4] = ["Foundry USA", "AntPool", "F2Pool", "Braiins Solo"];
    let mut shown: Vec<(f32, String)> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter_map(|node| {
            let text = node.text.as_ref()?.text.text.as_str();
            let name = NAMES.iter().find(|name| text == **name)?;
            Some((node.bounds.origin.y.0, (*name).to_owned()))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.dedup_by(|a, b| a.1 == b.1);
    shown.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn the_table_ranks_the_pools_of_a_period_and_orders_them_by_a_column() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Listing>(),
        testing::routes(Mood::Well),
    );

    // A week's pools, most blocks first, with what the bar and the strip
    // say of them.
    app.wait_for("Foundry USA").unwrap();
    for shown in ["236", "24.82%", "99.98%", "-1.89%", "+0.66%", "0.11%", "17"] {
        assert!(app.shows(shown), "{shown}");
    }
    assert_eq!(
        names(&app),
        ["Foundry USA", "AntPool", "F2Pool", "Braiins Solo"]
    );
    assert!(app.shows("Blocks ▾"));
    assert!(reads(&app, "totals", "951 blocks · est. 883.4 EH/s"));
    assert!(reads(&app, "summary", "4 pools · as of Dec 20 09:32"));
    assert!(reads(&app, "credit", "mempool.space"));
    assert!(!app.shows(LOADING) && !app.shows(EMPTY));
    assert!(!app.shows("mempool.space is not answering"));
    assert_eq!(asked(&network), ["/v1/bitcoin/mining/pools?period=1w"]);

    // The titles sit side by side across the table, which fills its pane.
    let (table_left, table_width) = span(&app, "bitcoin-mining-pools-table");
    let (_, pane_width) = span(&app, "bitcoin-mining-pools");
    assert!(
        (table_width - pane_width).abs() < 0.5,
        "{table_width} in {pane_width}"
    );
    let mut edge = table_left;
    for column in Column::ALL {
        let (left, width) = span(&app, &format!("bitcoin-mining-pools-title-{}", column.id()));
        assert!(
            (left - edge).abs() < 0.5,
            "{column:?} at {left}, after {edge}"
        );
        edge = left + width;
    }
    assert!((edge - (table_left + table_width)).abs() < 0.5);

    // A title orders the rows by its column, and again the other way round.
    app.press("label:Sort by Pool").unwrap();
    app.wait_for("Pool ▴").unwrap();
    assert_eq!(
        names(&app),
        ["AntPool", "Braiins Solo", "F2Pool", "Foundry USA"]
    );
    app.press("label:Sort by Pool").unwrap();
    app.wait_for("Pool ▾").unwrap();
    assert_eq!(names(&app)[0], "Foundry USA");
    app.press("label:Sort by Fee Delta").unwrap();
    app.wait_for("Fee Delta ▾").unwrap();
    assert_eq!(
        names(&app),
        ["F2Pool", "Foundry USA", "AntPool", "Braiins Solo"]
    );
    // An order asks nothing.
    assert_eq!(asked(&network), ["/v1/bitcoin/mining/pools?period=1w"]);

    // Another period is another request.
    app.press("label:Period").unwrap();
    app.press("role:option[1M]").unwrap();
    app.wait_for("id:bitcoin-mining-pools-totals >> text:3,804 blocks · est. 883.4 EH/s")
        .unwrap();
    assert!(app.shows("944"));
    assert_eq!(
        asked(&network),
        [
            "/v1/bitcoin/mining/pools?period=1w",
            "/v1/bitcoin/mining/pools?period=1m"
        ]
    );

    // The credit opens mempool.space's own ranking.
    app.press("label:Open mempool.space").unwrap();
    app.wait_until("the credit's page to open", WAIT, |screen| {
        !screen.opened_urls().is_empty()
    })
    .unwrap();
    assert_eq!(
        app.screen().opened_urls(),
        ["https://mempool.space/graphs/mining/pools"]
    );
}

#[test]
fn a_saved_period_and_order_are_listed_as_saved() {
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Named>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("Pool ▴").unwrap();
    app.wait_for("Foundry USA").unwrap();
    assert_eq!(
        names(&app),
        ["AntPool", "Braiins Solo", "F2Pool", "Foundry USA"]
    );
    assert_eq!(asked(&network), ["/v1/bitcoin/mining/pools?period=1y"]);
}

#[test]
fn a_stale_copy_is_shown_with_a_hint_and_no_copy_says_why() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Listing>(),
        testing::routes(Mood::Stale),
    );
    app.wait_for("Foundry USA").unwrap();
    app.wait_for("id:bitcoin-mining-pools-warning >> text:mempool.space is not answering: showing the last mining pools Lattice's backend has.")
        .unwrap();

    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Listing>(),
        testing::routes(Mood::Limited),
    );
    app.wait_for("id:bitcoin-mining-pools-warning").unwrap();
    app.wait_until("the warning", WAIT, |screen| {
        screen.texts().iter().any(|text| {
            text.contains("Could not load the mining pools")
                && text.contains("mempool.space's request budget is spent")
        })
    })
    .unwrap();
    assert!(!app.shows("Foundry USA") && !app.shows(LOADING) && !app.shows(EMPTY));
}

#[test]
fn the_ranking_is_asked_again_every_ten_minutes_and_shared() {
    let (mut app, network) = start_manual(
        nsh_testing::windowed_root::<Twice>(),
        testing::routes(Mood::Well),
    );
    app.wait_for("Foundry USA").unwrap();
    const WEEK: &str = "/v1/bitcoin/mining/pools?period=1w";
    // Two widgets, one request.
    assert_eq!(asked(&network), [WEEK]);
    app.run_for(Duration::from_secs(9 * 60)).unwrap();
    assert_eq!(asked_times(&network, WEEK), 1);
    app.run_for(Duration::from_secs(70)).unwrap();
    assert_eq!(asked_times(&network, WEEK), 2);
    // The one behind shows the same once revealed.
    app.press("id:pane-tab-1-1").unwrap();
    app.wait(Duration::from_millis(200)).unwrap();
    app.wait_for("Foundry USA").unwrap();
    assert_eq!(asked_times(&network, WEEK), 2);
}
