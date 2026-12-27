use std::{rc::Rc, sync::Arc};

use nsh_core::{prelude::*, time::unix_ms};
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    board::{Board, Column, Note, Past, Row, Why, board_of, titles, written},
    settings::HeatSettings,
};
use crate::{
    data::{
        ferris::{
            Capabilities, StatsSnapshot,
            funding_history::{Bucket, FundingGrid, FundingSummary},
            universe::{FeedSnap, Universe},
        },
        net::{ApiError, QueryState},
    },
    widgets::{
        WidgetKind,
        common::ferris_bench::{self, FERRIS, answer, asked, member, route_of},
        funding_arb::session::funding_scopes,
    },
};

/// The day after the last of the grids' thirty.
const NOW: f64 = 1_798_329_600_000.0;
const DAY: f64 = 86_400_000.0;

fn settings(saved: Value) -> HeatSettings {
    HeatSettings::from(saved)
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &HeatSettings| serde_json::to_value(settings).unwrap();
    let defaults = HeatSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    let written = json!({
        "view": "time", "exchange": "bybit", "span": "30d", "period": "now", "count": "40",
        "assets": [], "sort": "volume", "linkColor": "blue",
    });
    assert_eq!(settings(written), defaults);
    for damaged in [
        json!(null),
        json!({ "view": "sideways", "exchange": 7, "span": 30, "count": "41", "assets": "BTC" }),
    ] {
        assert_eq!(settings(damaged), defaults);
    }

    let other = json!({
        "view": "exchange", "exchange": "hyperliquid", "span": "7d", "period": "30d",
        "count": "80", "assets": ["BTC", "PEPE"], "sort": "rate", "linkColor": "",
    });
    assert_eq!(saved(&settings(other.clone())), other);
    // A coin is named by any of its names, once.
    let typed = defaults.with_assets_text(" btc, 1000PEPE;kPEPE  BTC,");
    assert_eq!(typed.assets_text(), "BTC, PEPE");
}

/// What `exchanges` serve: their perpetuals' funding, price and volume.
fn capabilities(exchanges: &[&str]) -> Value {
    let served = json!({ "state": "supported" });
    let exchange = |id: &&str| {
        json!({
            "exchange": id,
            "features": { "fetchMarkets": {
                "state": "supported", "supportedProducts": ["perp"], "marketScope": "catalog",
            } },
            "marketStats": {
                "state": "supported",
                "scope": { "exchange": id, "params": {} },
                "partitions": [{
                    "id": format!("{id}:perp"), "label": "Perpetuals", "product": "perp",
                    "statsParams": { "type": "perp" },
                }],
                "fields": { "perp": {
                    "funding": served, "markPrice": served, "volume24h": served,
                } },
                "pollIntervalMs": 60000,
                "staleAfterMs": 90000,
            },
        })
    };
    json!({ "exchanges": exchanges.iter().map(exchange).collect::<Vec<_>>() })
}

/// A perpetual and its statistics: what its exchange calls it, its base, its
/// price, its volume and its funding a year.
type Perp<'a> = (&'a str, &'a str, f64, Option<f64>, Option<&'a str>);

fn id_of(exchange: &str, native: &str) -> String {
    format!("[\"{exchange}\",\"perp\",\"{native}\"]")
}

fn statistics(exchange: &str, perps: &[Perp<'_>], received: f64) -> Value {
    let field = |value: Value| {
        let state = if value.is_null() {
            "unavailable"
        } else {
            "available"
        };
        json!({ "state": state, "value": value, "receivedTimestamp": received })
    };
    let market = |(native, base, price, volume, apr): &Perp<'_>| {
        let mut market = json!({
            "exchange": exchange, "symbol": format!("{base}/USDT"), "base": base, "quote": "USDT",
            "type": "perp", "active": true, "settle": "USDT",
            "marketId": id_of(exchange, native), "exchangeMarketId": native,
            "category": Value::Null, "info": { "exchangeSymbol": native },
            "fields": {
                "markPrice": field(json!({
                    "amount": price.to_string(), "baseAsset": base, "quoteAsset": "USDT",
                })),
                "volume24h": field(volume.map_or(Value::Null, |v| json!({ "quoteVolume": v }))),
                "funding": field(apr.map_or(Value::Null, |apr| json!({
                    "rate": "0.0001", "equivalents": { "annualizedPercent": apr },
                }))),
            },
        });
        // Only a builder that files its markets says what they are.
        if native.starts_with("filed:") {
            market["assetClass"] = json!("stock");
        }
        market
    };
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": perps.len(), "enumerationComplete": true },
        "markets": perps.iter().map(market).collect::<Vec<_>>(),
    })
}

/// The universe of these exchanges' perpetuals as of [`NOW`], received ten
/// seconds before; an exchange without any has not answered.
fn universe(exchanges: &[(&str, Option<&[Perp<'_>]>)]) -> Universe {
    let names: Vec<&str> = exchanges.iter().map(|(id, _)| *id).collect();
    let capabilities: Capabilities = serde_json::from_value(capabilities(&names)).unwrap();
    let scopes = funding_scopes(&capabilities);
    assert_eq!(scopes.len(), exchanges.len());
    let feeds = scopes
        .into_iter()
        .zip(exchanges)
        .map(|(scope, (id, perps))| {
            let snapshot = perps.map(|perps| {
                let reply = statistics(id, perps, NOW - 10_000.0);
                Rc::new(serde_json::from_value::<StatsSnapshot>(reply).unwrap())
            });
            FeedSnap::new(Rc::new(scope), snapshot, None)
        });
    Universe::build(feeds.collect(), NOW)
}

fn got<T>(data: T) -> QueryState<T> {
    QueryState {
        data: Some(Rc::new(data)),
        ..QueryState::default()
    }
}

fn failed<T>(status: u16) -> QueryState<T> {
    QueryState {
        error: Some(ApiError::api(Some(status), "SOME_CODE", "the reason")),
        ..QueryState::default()
    }
}

/// The grid of thirty days to [`NOW`]: a market that always paid 10%, one
/// listed ten days ago that paid 50%, and one that paid nothing at all, in
/// figures.
fn grid(exchange: &str, last: f64) -> Value {
    let times: Vec<f64> = (0..30).map(|at| last - f64::from(29 - at) * DAY).collect();
    let rates = |rate: f64, from: usize| {
        (0..30)
            .map(|at| (at >= from).then_some(rate))
            .collect::<Vec<_>>()
    };
    json!({
        "source": exchange, "fetchedAt": last, "stale": false, "bucket": "1d", "times": times,
        "markets": [
            { "marketId": id_of(exchange, "BTC"), "annualizedPercent": rates(10.0, 0) },
            { "marketId": id_of(exchange, "NEW"), "annualizedPercent": rates(50.0, 20) },
            { "marketId": id_of(exchange, "ETH"), "annualizedPercent": rates(0.0, 0) },
        ],
    })
}

const LISTED: [Perp<'static>; 4] = [
    ("BTC", "BTC", 60_000.0, Some(5e9), Some("10.95")),
    ("ETH", "ETH", 3_000.0, Some(2e9), Some("-7.5")),
    ("NEW", "NEW", 1.0, Some(3e9), Some("120")),
    ("OLD", "OLD", 1.0, Some(1e6), None),
];

fn coins(board: &Board) -> Vec<&str> {
    board.rows.iter().map(|row| &*row.coin).collect()
}

fn row<'a>(board: &'a Board, coin: &str) -> &'a Row {
    let mut rows = board.rows.iter();
    rows.find(|row| &*row.coin == coin).expect("the coin shows")
}

/// The rates of `coin`'s cells.
fn rates(board: &Board, coin: &str) -> Vec<Result<f64, Why>> {
    row(board, coin)
        .cells
        .iter()
        .map(|cell| cell.rate)
        .collect()
}

#[test]
fn over_time_a_coin_listed_ten_days_ago_has_twenty_empty_cells() {
    for exchange in ["bybit", "hyperliquid"] {
        let past = Past {
            grid: Some(got(FundingGrid::read(&grid(exchange, NOW)).unwrap())),
            ..Past::default()
        };
        let universe = universe(&[(exchange, Some(&LISTED))]);
        let board = board_of(&universe, &past, &settings(json!({ "exchange": exchange })));
        assert_eq!((&board.loading, board.troubles.len()), (&None, 0));
        assert_eq!(board.columns.len(), 30);
        assert_eq!(coins(&board), ["BTC", "NEW", "ETH", "OLD"]);

        let new = rates(&board, "NEW");
        assert!(new[..20].iter().all(|rate| *rate == Err(Why::NoSettlement)));
        assert!(new[20..].iter().all(|rate| *rate == Ok(50.0)));
        // The empty ones are left out of its mean, not counted as zeros; a
        // rate of zero is one.
        assert_eq!(row(&board, "NEW").mean, Some(50.0));
        assert_eq!(rates(&board, "ETH"), [Ok(0.0); 30]);
        // The grid has nothing of this one.
        assert_eq!(rates(&board, "OLD"), [Err(Why::NoPast); 30]);
        assert_eq!(row(&board, "OLD").mean, None);

        let ordered = json!({ "exchange": exchange, "sort": "rate" });
        let board = board_of(&universe, &past, &settings(ordered));
        assert_eq!(coins(&board), ["NEW", "BTC", "ETH", "OLD"]);
    }
}

#[test]
fn the_coins_are_those_that_trade_most_or_those_named() {
    let names: Vec<String> = (0..50).map(|at| format!("C{at}")).collect();
    let perps: Vec<Perp<'_>> = names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            (
                name.as_str(),
                name.as_str(),
                1.0,
                Some(at as f64),
                Some("1"),
            )
        })
        .collect();
    let universe = universe(&[("bybit", Some(&perps))]);
    let shown = |saved: Value| {
        let board = board_of(&universe, &Past::default(), &settings(saved));
        let coins: Vec<String> = board.rows.iter().map(|row| row.coin.to_string()).collect();
        (coins, board.troubles)
    };
    let (coins, _) = shown(json!({ "view": "exchange" }));
    assert_eq!((coins.len(), coins[0].as_str()), (40, "C49"));
    assert_eq!(
        shown(json!({ "view": "exchange", "count": "10" })).0.len(),
        10
    );

    let (coins, troubles) = shown(json!({ "view": "exchange", "assets": ["C3", "NOPE", "C7"] }));
    assert_eq!(coins, ["C7", "C3"]);
    assert_eq!(troubles, ["There is no perpetual of NOPE on any exchange."]);
}

#[test]
fn coins_nobody_says_the_volume_of_are_said_to_be_the_first_by_name() {
    let silent: [Perp<'_>; 2] = [
        ("ETH", "ETH", 3_000.0, None, Some("1")),
        ("BTC", "BTC", 60_000.0, None, Some("2")),
    ];
    let universe = universe(&[("bybit", Some(&silent))]);
    let by_exchange = settings(json!({ "view": "exchange" }));
    let board = board_of(&universe, &Past::default(), &by_exchange);
    assert_eq!(coins(&board), ["BTC", "ETH"]);
    assert_eq!(row(&board, "BTC").volume, None);
    assert!(board.troubles[0].starts_with("No 24h volume is published here"));
}

#[test]
fn a_coin_is_one_row_whatever_its_exchanges_call_it_and_a_shared_ticker_two() {
    let bybit: [Perp<'_>; 3] = [
        ("1000PEPEUSDT", "1000PEPE", 0.0038, Some(3e7), Some("-20")),
        // The same coin again, which trades less there.
        ("1000PEPEPERP", "1000PEPE", 0.0038, Some(2e5), Some("-31")),
        ("CVXUSDT", "CVX", 2.5, Some(1e6), Some("11")),
    ];
    let hyperliquid: [Perp<'_>; 2] = [
        ("kPEPE", "KPEPE", 0.0038, Some(6e6), Some("-66")),
        // Chevron, not the coin.
        ("xyz:CVX", "XYZ-CVX", 150.0, Some(5e6), Some("4")),
    ];
    let nado: [Perp<'_>; 2] = [
        ("38", "KPEPE", 0.00381, Some(1e3), Some("-5")),
        ("40", "KAITO", 1.2, Some(1e3), Some("6")),
    ];
    let universe = universe(&[
        ("bybit", Some(&bybit)),
        ("hyperliquid", Some(&hyperliquid)),
        ("nado", Some(&nado)),
    ]);
    let by_exchange = settings(json!({ "view": "exchange" }));
    let board = board_of(&universe, &Past::default(), &by_exchange);
    assert_eq!(coins(&board), ["PEPE", "CVX", "CVX", "KAITO"]);
    assert_eq!(rates(&board, "PEPE"), [Ok(-20.0), Ok(-66.0), Ok(-5.0)]);
    assert_eq!(row(&board, "PEPE").volume, Some(3e7 + 2e5 + 6e6 + 1e3));
    let shared: Vec<_> = board.rows[1..3]
        .iter()
        .map(|row| row.cells.iter().map(|cell| cell.rate).collect::<Vec<_>>())
        .collect();
    let none = Err(Why::NotListed);
    assert_eq!(shared, [[none, Ok(4.0), none], [Ok(11.0), none, none]]);
}

#[test]
fn a_stock_that_shares_a_coins_ticker_is_a_row_of_its_own_found_by_the_ticker() {
    let bybit: [Perp<'_>; 1] = [("CVXUSDT", "CVX", 2.5, Some(1e6), Some("11"))];
    // Priced alike, they are still two: their class says so.
    let hyperliquid: [Perp<'_>; 1] = [("filed:CVX", "FILED-CVX", 2.5, Some(5e6), Some("4"))];
    let universe = universe(&[("bybit", Some(&bybit)), ("hyperliquid", Some(&hyperliquid))]);
    let named = settings(json!({ "view": "exchange", "assets": ["CVX"] }));
    let board = board_of(&universe, &Past::default(), &named);
    assert_eq!(coins(&board), ["CVX.stock", "CVX"]);
    assert!(board.troubles.is_empty());
}

#[test]
fn by_exchange_a_cell_without_a_rate_says_why() {
    let bybit: [Perp<'_>; 2] = [
        ("BTC", "BTC", 60_000.0, Some(5e9), Some("10.95")),
        ("ETH", "ETH", 3_000.0, Some(2e9), None),
    ];
    let hyperliquid: [Perp<'_>; 1] = [("BTC", "BTC", 60_010.0, Some(1e9), Some("7"))];
    let universe = universe(&[
        ("bybit", Some(&bybit)),
        ("hyperliquid", Some(&hyperliquid)),
        ("kucoin", None),
    ]);
    let now = board_of(
        &universe,
        &Past::default(),
        &settings(json!({ "view": "exchange" })),
    );
    let names: Vec<String> = now.columns.iter().map(Column::name).collect();
    assert_eq!(names, ["Bybit", "Hyperliquid", "KuCoin"]);
    assert_eq!(rates(&now, "BTC"), [Ok(10.95), Ok(7.0), Err(Why::Loading)]);
    assert_eq!(
        rates(&now, "ETH"),
        [Err(Why::NoRate), Err(Why::NotListed), Err(Why::Loading)]
    );
    assert!(now.loading.is_some());

    // What was paid over a window, spread over a year.
    let summary = FundingSummary::read(&json!({
        "by": "recorder", "complete": false,
        "columns": ["marketId", "firstTime", "paid7dPercent", "paid30dPercent"],
        "rows": [
            [id_of("bybit", "BTC"), 1, 0.21, 1.5],
            [id_of("bybit", "ETH"), 1, 0.14, null],
        ],
    }))
    .unwrap();
    let past = Past {
        summaries: vec![
            ("bybit".to_owned(), got(summary)),
            ("hyperliquid".to_owned(), failed(501)),
        ],
        ..Past::default()
    };
    let mean = |period: &str| {
        let settings = settings(json!({ "view": "exchange", "period": period }));
        board_of(&universe, &past, &settings)
    };
    let week = mean("7d");
    let close = |rate: Result<f64, Why>, to: f64| (rate.unwrap() - to).abs() < 1e-9;
    assert!(close(rates(&week, "BTC")[0], 10.95) && close(rates(&week, "ETH")[0], 7.3));
    assert_eq!(rates(&week, "BTC")[1], Err(Why::Unread));
    assert_eq!(week.troubles, ["Hyperliquid: No funding history."]);
    // Bybit's here are the rates seen, and the past is not all there yet.
    assert_eq!(row(&week, "BTC").cells[0].note, Some(Note::Sampled));
    assert_eq!(
        week.loading.as_deref(),
        Some("The past of Bybit is still being fetched.")
    );
    let month = mean("30d");
    assert!(close(rates(&month, "BTC")[0], 18.25));
    assert_eq!(rates(&month, "ETH")[0], Err(Why::TooLittle(30)));
}

#[test]
fn a_history_that_is_not_there_is_said_and_shows_no_map() {
    let universe = universe(&[("bybit", Some(&LISTED))]);
    let said = |grid: QueryState<FundingGrid>| {
        let past = Past {
            grid: Some(grid),
            ..Past::default()
        };
        let board = board_of(&universe, &past, &HeatSettings::default());
        (board.rows.len(), board.loading, board.troubles.join(" "))
    };
    // An older server, an exchange that never will, and one not yet read.
    for (state, says) in [
        (
            failed(404),
            "This server does not serve funding history yet.",
        ),
        (failed(501), "Bybit has no funding history."),
        (
            failed(503),
            "The funding history could not be read: the reason",
        ),
        (
            got(FundingGrid::default()),
            "There is no funding history of Bybit yet.",
        ),
    ] {
        let (rows, loading, trouble) = said(state);
        assert_eq!((rows, loading), (0, None));
        assert!(trouble.starts_with(says), "{trouble}");
    }
    let (rows, loading, trouble) = said(QueryState::default());
    assert_eq!((rows, trouble.as_str()), (0, ""));
    assert_eq!(loading.unwrap(), "Loading the funding history of Bybit…");

    // One that is old still shows, and is said to be.
    let mut old = FundingGrid::read(&grid("bybit", NOW)).unwrap();
    old.stale = true;
    let (rows, _, trouble) = said(got(old));
    assert_eq!(rows, 4);
    assert_eq!(trouble, "The funding history of Bybit is not up to date.");
}

#[test]
fn a_cell_writes_its_rate_whole_or_not_at_all() {
    for (rate, width, reads) in [
        (10.95, 60.0, "10.9"),
        (-66.27, 35.0, "-66.3"),
        (-66.27, 34.0, "-66"),
        (-99.96, 60.0, "-100"),
        (-0.04, 60.0, "0.0"),
        (0.0, 20.0, "0"),
        (-1095.0, 35.0, "-1095"),
        (-1095.0, 34.0, "-1095"),
        (-1095.0, 28.0, ""),
        (-66.27, 19.5, "-66"),
        (24_300.0, 34.0, "24k"),
        (-66.27, 18.0, "-66"),
        // As wide as this fits, but not below zero.
        (10.95, 17.0, ""),
    ] {
        assert_eq!(written(rate, width), reads, "{rate} in {width}");
    }
}

#[test]
fn a_column_is_named_by_its_time_in_utc() {
    let column = |start: f64, bucket: Bucket, open: bool| Column::Time {
        start,
        bucket,
        open,
    };
    // December 27, 2026.
    let day = column(NOW, Bucket::Day, true);
    assert_eq!(day.name(), "Dec 27 UTC, so far");
    assert_eq!(
        [day.title(50.0), day.title(18.0), day.title(10.0)],
        ["Dec 27", "27", ""]
    );
    let hours = column(
        NOW + 2.0 * Bucket::EightHours.ms(),
        Bucket::EightHours,
        false,
    );
    assert_eq!(hours.name(), "Dec 27 16:00–24:00 UTC");
    assert_eq!(hours.title(50.0), "16h");
}

#[test]
fn times_too_narrow_for_a_title_each_keep_some_days() {
    let days: Vec<Column> = (0..10)
        .map(|at| Column::Time {
            start: NOW - f64::from(9 - at) * DAY,
            bucket: Bucket::Day,
            open: false,
        })
        .collect();
    assert_eq!(titles(&days, 18.0)[7..], ["25", "26", "27"]);
    assert_eq!(
        titles(&days, 7.0),
        ["18", "", "", "21", "", "", "24", "", "", "27"]
    );
}

#[test]
fn exchanges_are_named_where_every_one_of_them_fits() {
    let columns = ["bybit", "hyperliquid"].map(|id| Column::Exchange(id.to_owned()));
    assert_eq!(titles(&columns, 90.0), ["Bybit", "Hyperliquid"]);
    assert_eq!(titles(&columns, 60.0), ["", ""]);
}

/// Whether the stubbed Ferris serves the settled rates (a server from before
/// them answers 404 and nothing else).
fn routes(served: bool) -> ferris_bench::Routes {
    let get = move |request: HttpRequest, reply: StubReply| {
        let (path, query) = route_of(&request);
        if path == "/v1/capabilities" {
            answer(reply, 200, &capabilities(&["bybit", "hyperliquid"]));
        } else if let Some(exchange) = path.strip_prefix("/v1/funding-grid/").filter(|_| served) {
            assert_eq!(member(&query, "count"), Some("30"));
            let today = (unix_ms() / DAY).floor() * DAY;
            answer(reply, 200, &grid(exchange, today));
        } else {
            answer(reply, 404, &Value::Null);
        }
    };
    let post = |request: HttpRequest, reply: StubReply| {
        let asked: Value = match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            _ => Value::Null,
        };
        let exchange = asked["exchange"].as_str().unwrap_or_default();
        let body = if request.url.ends_with("/v1/fetchMarketStats") {
            statistics(exchange, &LISTED, unix_ms() - 1_000.0)
        } else {
            json!([])
        };
        answer(reply, 200, &body);
    };
    vec![
        (
            format!("GET {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(get)),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(post)),
        ),
    ]
}

#[component]
fn Harness() -> impl IntoElement {
    ferris_bench::workspace_of(WidgetKind::FundingHeatmap, None)
}

fn shows(app: &mut Headless, what: &str) {
    app.wait_for(&format!("id:funding-heatmap >> text:{what}"))
        .unwrap();
}

#[test]
fn the_map_fills_and_reads_out_the_cell_pointed_at() {
    let (mut app, network) =
        ferris_bench::start(nsh_testing::windowed_root::<Harness>(), routes(true));
    shows(
        &mut app,
        "Bybit · Funding a year, % · 30 days, UTC · 4 coins by 24h volume",
    );
    // One request of thirty days, and no summary, which this view needs none
    // of.
    let history = |app: &str| {
        let asked = asked(&network).into_iter();
        asked.filter(|route| route.contains(app)).count()
    };
    assert_eq!(history("/v1/funding-grid/bybit?bucket=1d&count=30"), 1);
    assert_eq!(history("/v1/funding-summary"), 0);

    // Its newest cell, then its oldest, from before it was listed.
    let rest = "id:funding-heatmap-summary";
    let title =
        |app: &Headless, at: usize| ferris_bench::span(app, &format!("funding-heatmap-title-{at}"));
    let (left, width) = title(&app, 0);
    let (last, last_width) = title(&app, 29);
    // The thirty share the pane: the last ends where the map does.
    let (map, room) = ferris_bench::span(&app, "funding-heatmap-map");
    assert!((last + last_width - map - room).abs() < 1.5);
    assert!(left > map && width >= 18.0, "{left} {width}");
    let today = (unix_ms() / DAY).floor() * DAY;
    let cell = |back: f64, says: &str| {
        let column = Column::Time {
            start: today - back * DAY,
            bucket: Bucket::Day,
            open: back == 0.0,
        };
        format!("label:NEW · {} · {says}", column.name())
    };
    let (newest, oldest) = (
        cell(0.0, "Bybit NEW/USDT: 50.00% a year"),
        cell(29.0, "No funding settled · Bybit NEW/USDT: no rate"),
    );
    app.hover(&newest).unwrap();
    app.wait_for("id:funding-heatmap-rate >> text:50.00% a year")
        .unwrap();
    app.wait_for_gone(rest, WAIT).unwrap();
    app.hover(&oldest).unwrap();
    app.wait_for("id:funding-heatmap-rate >> text:—").unwrap();
    // A coin's name reads the mean of its row out.
    app.hover("id:funding-heatmap-map >> text:NEW").unwrap();
    shows(&mut app, "Mean of its row · 24h volume $3.000B");

    // The bar's select turns the columns into the exchanges.
    app.press("id:funding-heatmap >> label:View").unwrap();
    app.press("role:option[By exchange]").unwrap();
    app.wait_for("label:BTC · Hyperliquid BTC/USDT: 10.95% a year")
        .unwrap();
    app.wait_for("label:OLD · No rate right now · Bybit OLD/USDT: no rate")
        .unwrap();
}

#[test]
fn an_older_server_is_said_to_have_no_history_and_its_rates_of_now_show() {
    let (mut app, network) =
        ferris_bench::start(nsh_testing::windowed_root::<Harness>(), routes(false));
    shows(
        &mut app,
        "This server does not serve funding history yet. What every exchange pays now is under \
         By exchange.",
    );
    app.press("id:funding-heatmap >> label:View").unwrap();
    app.press("role:option[By exchange]").unwrap();
    app.wait_for("label:ETH · Bybit ETH/USDT: -7.50% a year")
        .unwrap();
    app.wait_for_gone("id:funding-heatmap-warning", WAIT)
        .unwrap();
    assert!(
        !asked(&network)
            .iter()
            .any(|route| route.contains("funding-summary"))
    );

    // Its means are not there either, and the panel offers them.
    app.press("Widget settings").unwrap();
    app.press("id:funding-heatmap-settings >> label:Rate")
        .unwrap();
    app.press("role:option[Mean of 7 days]").unwrap();
    shows(&mut app, "This server does not serve funding history yet.");
}
