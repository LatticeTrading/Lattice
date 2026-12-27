use std::{
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    element::Root,
    platform::{Idiom, Os},
    prelude::*,
    time::unix_ms,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{
    DragOptions, Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT,
};
use serde_json::{Value, json};

use super::{
    session::{self, Besides, Figure, Row, Sign},
    settings::{Column, FundingRatesSettings, PairKey, Past, Period, Refused, Toggle},
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Capabilities, FerrisConfig, MarketSelection, Product, StatsFieldName, StatsSnapshot,
            funding_history::FundingSummary, market_totals::CoinTotals, stats_scopes,
            universe::FeedSnap,
        },
        net::{ApiError, QueryState},
    },
    layout,
    shell::clock::Clock,
    storage::{self, StoredWorkspace},
    ui,
    widgets::{WidgetKind, WidgetSettings, common::ferris_bench, picker::Picker},
};

/// A catalog's row for a market, and the id its statistics share.
fn catalog_row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
    let perp = kind == "perp";
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "type": kind,
        "active": true,
        "marketId": format!("{exchange}:{kind}:{base}{quote}"),
        "exchangeMarketId": format!("{base}{quote}"),
        "category": if exchange == "bybit" && perp { json!("linear") } else { Value::Null },
        "settle": if perp { json!(quote) } else { Value::Null },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// A perpetual as the market picker hands it over.
fn perp(exchange: &str, base: &str, quote: &str) -> MarketSelection {
    MarketSelection::from_catalog(&catalog_row(exchange, base, quote, "perp"), exchange)
        .expect("a catalog row with a symbol")
}

fn saved(markets: &[MarketSelection]) -> Value {
    json!({ "markets": markets })
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing, whatever the old app wrote out for them.
    let defaults = FundingRatesSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    let written = json!({
        "showExchange": true, "showFundingRate": true, "showHourlyRate": true,
        "showEightHourRate": false, "showDailyRate": false, "showAnnualizedRate": true,
        "showPaymentInterval": true, "showAge": true, "showPaid7d": true,
        "showPaid30d": false, "showPaid90d": false, "showPercentile90d": true,
        "columnOrder": [],
    });
    assert_eq!(FundingRatesSettings::from(written), defaults);
    assert_eq!(defaults.periods(), [Period::Hour, Period::Year]);

    // The switches, under the old names; one of the wrong type is its default.
    let settings = FundingRatesSettings::from(json!({
        "showEightHourRate": true, "showAge": false, "showExchange": "no",
    }));
    assert!(settings.shows(Toggle::EightHour) && !settings.shows(Toggle::Age));
    assert!(settings.shows(Toggle::Exchange));
    assert_eq!(
        serde_json::to_value(&settings).unwrap(),
        json!({ "showEightHourRate": true, "showAge": false })
    );
    assert_eq!(
        settings.periods(),
        [Period::Hour, Period::EightHours, Period::Year]
    );
    // No rate column shows while the rates are off.
    assert!(
        settings
            .with_toggle(Toggle::Rates, false)
            .periods()
            .is_empty()
    );

    // Markets: perpetuals with a catalog id, each once; the rest are
    // counted, and the count is not saved.
    let (btc, eth) = (perp("bybit", "BTC", "USDT"), perp("bybit", "ETH", "USDT"));
    let mut spot = btc.clone();
    spot.kind = crate::data::ferris::MarketType::Spot;
    let mut legacy = eth.clone();
    legacy.market_id = None;
    let settings = FundingRatesSettings::from(json!({
        "markets": [btc, spot, eth, legacy, btc, null, "BTC"],
    }));
    assert_eq!(settings.markets(), [btc.clone(), eth.clone()]);
    assert_eq!(settings.rejected(), 4);
    assert_eq!(
        serde_json::to_value(&settings).unwrap(),
        saved(&[btc.clone(), eth.clone()])
    );
    assert_eq!(
        FundingRatesSettings::from(json!({ "markets": "BTC" })).rejected(),
        1
    );

    // Changes: a market is added once, replaced in place and removed; what
    // cannot be done says why, and a change forgets what was left out.
    let sol = perp("bybit", "SOL", "USDT");
    assert_eq!(
        settings.clone().adding(btc.clone()),
        Err(Refused::Duplicate)
    );
    assert_eq!(
        settings.clone().adding(spot_of(&sol)),
        Err(Refused::Unavailable)
    );
    let added = settings.clone().adding(sol.clone()).unwrap();
    assert_eq!(added.markets(), [btc.clone(), eth.clone(), sol.clone()]);
    assert_eq!(added.rejected(), 0);
    let replaced = added
        .clone()
        .replacing(&PairKey::of(&btc), perp("hyperliquid", "BTC", "USDC"))
        .unwrap();
    assert_eq!(replaced.markets()[0].exchange, "hyperliquid");
    assert_eq!(
        added.clone().replacing(&PairKey::of(&btc), eth.clone()),
        Err(Refused::Duplicate)
    );
    assert_eq!(
        replaced.clone().replacing(&PairKey::of(&btc), sol.clone()),
        Err(Refused::Unavailable)
    );
    let removed = added.clone().without(&PairKey::of(&eth)).unwrap();
    assert_eq!(removed.markets(), [btc, sol]);
    assert_eq!(
        removed.without(&PairKey::of(&eth)),
        Err(Refused::Unavailable)
    );
}

fn spot_of(market: &MarketSelection) -> MarketSelection {
    MarketSelection {
        kind: crate::data::ferris::MarketType::Spot,
        ..market.clone()
    }
}

/// What a stubbed exchange supports: catalogs, and statistics of its
/// perpetuals' funding.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": { "funding": { "state": "supported" } } },
            "pollIntervalMs": 5000,
            "staleAfterMs": 60000,
        },
    })
}

/// A market's statistics: its funding as the API restates it, received at
/// `received`.
fn stub_stats(market: Value, funding: Value, received: f64) -> Value {
    let mut market = market;
    market["fields"] = json!({ "funding": {
        "state": "available",
        "value": funding,
        "receivedTimestamp": received,
    } });
    market
}

fn bybit_funding() -> Value {
    json!({
        "rate": "0.0001",
        "equivalents": {
            "oneHourPercent": "0.00125",
            "eightHourPercent": "0.01",
            "oneDayPercent": "0.03",
            "annualizedPercent": "10.95",
        },
        "paymentIntervalMs": 28_800_000,
    })
}

fn hyperliquid_funding() -> Value {
    json!({
        "rate": "-0.0000125",
        "equivalents": {
            "oneHourPercent": "-0.00125",
            "eightHourPercent": "-0.01",
            "oneDayPercent": "-0.03",
            "annualizedPercent": "-0.000001",
        },
        "paymentIntervalMs": 3_600_000,
    })
}

/// The stubbed statistics of `exchange`, received at `received`.
fn stub_snapshot(exchange: &str, received: f64) -> Value {
    let markets = match exchange {
        "bybit" => vec![
            stub_stats(
                catalog_row("bybit", "BTC", "USDT", "perp"),
                bybit_funding(),
                received,
            ),
            stub_stats(
                catalog_row("bybit", "ETH", "USDT", "perp"),
                bybit_funding(),
                received,
            ),
        ],
        "hyperliquid" => vec![stub_stats(
            catalog_row("hyperliquid", "ETH", "USDC", "perp"),
            hyperliquid_funding(),
            received,
        )],
        _ => Vec::new(),
    };
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

/// The feeds of the stubbed exchanges, each with its statistics received
/// at `received` and, for Bybit, `error` from its latest refresh.
fn snaps(received: f64, error: Option<ApiError>) -> Vec<FeedSnap> {
    let capabilities: Capabilities = serde_json::from_value(
        json!({ "exchanges": [stub_exchange("bybit"), stub_exchange("hyperliquid")] }),
    )
    .unwrap();
    stats_scopes(&capabilities, &[Product::Perp], &[StatsFieldName::Funding])
        .into_iter()
        .map(|scope| {
            let snapshot: StatsSnapshot =
                serde_json::from_value(stub_snapshot(&scope.exchange, received)).unwrap();
            let error = error.clone().filter(|_| scope.exchange == "bybit");
            FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), error)
        })
        .collect()
}

fn rows(markets: &[MarketSelection], snaps: &[FeedSnap], now: f64) -> Vec<Row> {
    session::rows_of(&session::ordered(markets), snaps, &Besides::default(), now)
}

fn rate(row: &Row, period: Period) -> Option<(&str, Sign)> {
    row.rate(period).map(|rate| (rate.text.as_str(), rate.sign))
}

#[test]
fn rows_show_the_rates_while_funding_is_usable_and_the_age_whatever_its_state() {
    const AT: f64 = 1_700_000_000_000.0;
    let markets = [
        perp("hyperliquid", "ETH", "USDC"),
        perp("bybit", "ETH", "USDT"),
        perp("bybit", "BTC", "USDT"),
        perp("bybit", "SOL", "USDT"),
    ];
    // By exchange name, then pair.
    let fresh = rows(&markets, &snaps(AT, None), AT + 5_900.0);
    let order: Vec<(&str, &str)> = fresh
        .iter()
        .map(|row| (row.market.exchange.as_str(), row.market.symbol.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            ("bybit", "BTC/USDT"),
            ("bybit", "ETH/USDT"),
            ("bybit", "SOL/USDT"),
            ("hyperliquid", "ETH/USDC"),
        ]
    );

    // A positive rate, an interval in hours and an age in whole seconds.
    let btc = &fresh[0];
    assert_eq!(rate(btc, Period::Hour), Some(("0.00125%", Sign::Positive)));
    assert_eq!(
        rate(btc, Period::EightHours),
        Some(("0.01%", Sign::Positive))
    );
    assert_eq!(rate(btc, Period::Year), Some(("10.95%", Sign::Positive)));
    assert_eq!((btc.interval.as_str(), btc.age.as_str()), ("8h", "5s"));
    assert_eq!(btc.received, "2023-11-14T22:13:20.000Z");
    // A negative one, and one that rounds to zero and so has no sign.
    let eth = &fresh[3];
    assert_eq!(rate(eth, Period::Day), Some(("-0.03%", Sign::Negative)));
    assert_eq!(rate(eth, Period::Year), Some(("0%", Sign::Zero)));
    assert_eq!(eth.interval, "1h");
    // A market with no statistics shows nothing.
    let sol = &fresh[2];
    assert!(sol.rates.iter().all(Option::is_none));
    assert_eq!((sol.interval.as_str(), sol.age.as_str()), ("—", "—"));
    assert_eq!(sol.received, "—");

    // Past its exchange's freshness window the funding is stale and still
    // shows; so it is after a refresh failed.
    let old = rows(&markets, &snaps(AT, None), AT + 120_000.0);
    assert_eq!(
        rate(&old[0], Period::Hour),
        Some(("0.00125%", Sign::Positive))
    );
    assert_eq!(old[0].age, "120s");
    let error = ApiError::network("offline");
    let failed = rows(&markets, &snaps(AT, Some(error)), AT);
    assert_eq!(
        rate(&failed[0], Period::Hour),
        Some(("0.00125%", Sign::Positive))
    );

    // A field the API marks unavailable keeps its interval and age only.
    let mut unavailable = stub_snapshot("bybit", AT);
    unavailable["markets"][0]["fields"]["funding"]["state"] = json!("unavailable");
    let unavailable: Rc<StatsSnapshot> = Rc::new(serde_json::from_value(unavailable).unwrap());
    let feeds: Vec<FeedSnap> = snaps(AT, None)
        .into_iter()
        .map(|feed| match feed.scope.exchange.as_str() {
            "bybit" => FeedSnap::new(feed.scope, Some(unavailable.clone()), None),
            _ => feed,
        })
        .collect();
    let hidden = rows(&markets, &feeds, AT + 1_000.0);
    assert!(hidden[0].rates.iter().all(Option::is_none));
    assert_eq!(
        (hidden[0].interval.as_str(), hidden[0].age.as_str()),
        ("8h", "1s")
    );
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one Funding Rates widget watching Bybit's BTC/USDT and
/// Hyperliquid's ETH/USDC, with its data services as the shell provides
/// them.
#[component]
fn Harness() -> impl IntoElement {
    watching(&[
        perp("hyperliquid", "ETH", "USDC"),
        perp("bybit", "BTC", "USDT"),
    ])
}

/// One watching PEPE's perpetuals, which Bybit sells by the thousand and
/// Hyperliquid by the kilo.
#[component]
fn Pepes() -> impl IntoElement {
    watching(&[
        perp("bybit", "1000PEPE", "USDT"),
        perp("hyperliquid", "kPEPE", "USDC"),
    ])
}

/// One watching sixty of Bybit's perpetuals, once it is opened.
#[component]
fn Crowded() -> impl IntoElement {
    let opened = signal(false);
    view()
        .size_full()
        .flex_col()
        .child(
            ui::button("Open it", ui::Tone::Normal)
                .h(px(30.0))
                .flex_none()
                .on_press(move || opened.set(true)),
        )
        .child(dynamic(move || {
            let markets = (0..60).map(|n| perp("bybit", &format!("C{n:02}"), "USDT"));
            opened.get().then(|| watching(&markets.collect::<Vec<_>>()))
        }))
}

fn watching(markets: &[MarketSelection]) -> View {
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    layout::spawn(&mut workspace, WidgetKind::FundingRates);
    let widget = layout::widget_ids(&workspace)
        .into_iter()
        .next()
        .expect("the widget just added");
    let settings = WidgetSettings::read(WidgetKind::FundingRates, saved(markets));
    assert!(layout::set_tab_settings(&mut workspace, widget, &settings));
    opened(workspace)
}

/// The workspace the app's storage holds, as the shell opens it.
#[component]
fn Reopened() -> impl IntoElement {
    let mut workspace = storage::load();
    layout::normalize(&mut workspace);
    opened(workspace)
}

/// `workspace`, with its data services as the shell provides them.
fn opened(workspace: StoredWorkspace) -> View {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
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

/// The stubbed Ferris's funding summary of `exchange`: Bybit's BTC/USDT has
/// settled for 60 days, Hyperliquid's ETH/USDC for long, seen by Ferris.
fn stub_summary(exchange: &str) -> Value {
    let now = unix_ms();
    let day = 86_400_000.0;
    let rows = match exchange {
        "bybit" => json!([[
            "bybit:perp:BTCUSDT",
            now - 60.0 * day,
            now - 1_000.0,
            0.01,
            28_800_000,
            0.142,
            0.655,
            null,
            41.7
        ]]),
        _ => json!([[
            "hyperliquid:perp:ETHUSDC",
            now - 200.0 * day,
            now - 1_000.0,
            0.00125,
            3_600_000,
            -0.21,
            null,
            -1.93,
            88
        ]]),
    };
    json!({
        "source": exchange, "fetchedAt": now, "stale": false,
        "by": if exchange == "bybit" { "venue" } else { "recorder" }, "complete": true,
        "columns": ["marketId", "firstTime", "lastTime", "lastRatePercent", "intervalMs",
                    "paid7dPercent", "paid30dPercent", "paid90dPercent", "percentile90d"],
        "rows": rows,
    })
}

/// The stubbed Ferris's totals of the coins of a table with PEPE's two
/// perpetuals and one of a coin no exchange has open interest of.
fn stub_totals() -> Value {
    json!({
        "source": "ferris", "stale": false, "by": "coin",
        "rows": [
            { "key": "PEPE", "fundingApr": 6.12,
              "members": [["bybit", 58.9, 6.6], ["hyperliquid", 41.1, -2.1]],
              "marketIds": ["bybit:perp:1000PEPEUSDT", "hyperliquid:perp:kPEPEUSDC"] },
            { "key": "SOL", "fundingApr": null, "members": [],
              "marketIds": ["bybit:perp:SOLUSDT"] },
        ],
    })
}

/// Answers the stubbed Ferris's `POST`s: catalogs, and statistics received
/// five seconds ago.
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let body: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let exchange = body["exchange"].as_str().unwrap_or_default();
    let answer = if request.url.ends_with("/v1/fetchMarkets") {
        match exchange {
            "bybit" => json!([
                catalog_row("bybit", "BTC", "USDT", "perp"),
                catalog_row("bybit", "ETH", "USDT", "perp"),
                catalog_row("bybit", "BTC", "USDT", "spot"),
            ]),
            "hyperliquid" => json!([catalog_row("hyperliquid", "ETH", "USDC", "perp")]),
            _ => json!([]),
        }
    } else if request.url.ends_with("/v1/fetchMarketStats") {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        stub_snapshot(exchange, now - 5_000.0)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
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

/// `root` running in a wide window against the stubbed Ferris.
fn start(root: Root) -> (Headless, Arc<StubNetwork>) {
    let (app, network, _) = start_holding(root, Vec::new());
    (app, network)
}

/// [`start`] over a storage that holds `saved`, which it gives too.
fn start_holding(
    root: Root,
    saved: Vec<(String, String)>,
) -> (Headless, Arc<StubNetwork>, Arc<MemoryStorage>) {
    let capabilities =
        json!({ "exchanges": [stub_exchange("bybit"), stub_exchange("hyperliquid")] });
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("GET {FERRIS}/v1/funding-summary/*"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, reply: StubReply| {
                let exchange = request.url.rsplit('/').next().unwrap_or_default();
                ferris_bench::answer(reply, 200, &stub_summary(exchange));
            })),
        ),
        (
            format!("GET {FERRIS}/v1/market-totals?*"),
            StubRoute::Handler(Arc::new(|_: HttpRequest, reply: StubReply| {
                ferris_bench::answer(reply, 200, &stub_totals());
            })),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ]));
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(1600.0), px(800.0));
    let storage = MemoryStorage::new(saved);
    config.storage = Some(storage.clone());
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    (Headless::start(config).unwrap(), network, storage)
}

#[test]
fn a_long_table_shows_on_a_desktop_and_scrolls_to_its_end() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Crowded>());
    // As a desktop runs it: a scroll view makes what it holds as it comes
    // near.
    app.engine().control().set_content_culling(true);
    app.wait_for("Open it").unwrap();
    app.press("Open it").unwrap();
    app.wait_for("C00/USDT").unwrap();
    assert!(app.shows("Pair") && !app.shows("C59/USDT"));
    app.wheel("id:funding-rates", point(px(0.0), px(1.0e6)))
        .unwrap();
    app.wait_for("C59/USDT").unwrap();
    // The titles stay, and "Add pair" ends the rows.
    assert!(app.shows("Pair") && app.shows("Add pair") && !app.shows("C00/USDT"));
    app.press("label:Remove pair: Bybit C59/USDT").unwrap();
    app.wait_for_gone("C59/USDT", WAIT).unwrap();
    assert!(app.shows("C58/USDT"));

    // Another column makes the table again.
    app.press("Widget settings").unwrap();
    app.wait_for("id:funding-rates-settings").unwrap();
    app.press("label:Show 8H").unwrap();
    app.wait_for("8H").unwrap();
    // Where it was, at its end.
    assert!(app.shows("C58/USDT") && !app.shows("C00/USDT"));
}

#[test]
fn the_table_shows_the_watched_markets_and_edits_them() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Harness>());

    // Both markets' rates arrive: the default columns, Bybit before
    // Hyperliquid.
    app.wait_for("0.00125%").unwrap();
    app.wait_for("-0.00125%").unwrap();
    for shown in [
        "Bybit",
        "Hyperliquid",
        "BTC/USDT",
        "ETH/USDC",
        "10.95%",
        "8h",
        "1h",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    for title in SHOWN {
        assert!(app.shows(title), "{title}");
    }
    assert!(!app.shows("8H") && !app.shows("0.01%"));
    let aged = |screen: &nsh_testing::Screen| {
        let texts = screen.texts();
        texts
            .iter()
            .filter(|text| {
                text.strip_suffix('s')
                    .is_some_and(|seconds| seconds.parse::<u32>().is_ok())
            })
            .count()
    };
    assert_eq!(aged(app.screen()), 2);
    // Only the exchanges watched are polled, for funding alone.
    let polled: Vec<Value> = network
        .requests()
        .into_iter()
        .filter(|request| request.url.ends_with("/v1/fetchMarketStats"))
        .filter_map(|request| match &request.body {
            HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).ok(),
            _ => None,
        })
        .collect();
    assert!(!polled.is_empty());
    assert!(
        polled
            .iter()
            .all(|body| body["fields"] == json!(["funding"]))
    );

    // The titles fill the pane side by side, × last and 42 points wide, and
    // the room left over goes to the columns in proportion to their content.
    let (table_left, table_width) = span(&app, "funding-rates-table");
    let titles = SHOWN.map(|title| span(&app, &format!("funding-rates-title-{title}")));
    let mut edge = table_left;
    for (left, width) in titles {
        assert!((left - edge).abs() < 0.5, "{titles:?}");
        edge = left + width;
    }
    assert!(
        (edge - (table_left + table_width)).abs() < 0.5,
        "{titles:?}"
    );
    assert!((titles[8].1 - 42.0).abs() < 0.5, "{titles:?}");
    let (_, pane_width) = span(&app, "funding-rates");
    assert!((table_width - pane_width).abs() < 0.5);
    assert!(
        titles[1].1 > titles[0].1 && titles[0].1 > titles[7].1,
        "{titles:?}"
    );

    // The switches: 8H shows its column, the exchange's goes.
    app.press("Widget settings").unwrap();
    app.wait_for("id:funding-rates-settings").unwrap();
    app.press("label:Show 8H").unwrap();
    app.wait_for("8H").unwrap();
    assert!(app.shows("-0.01%"));
    app.press("label:Show Exchange").unwrap();
    app.wait_for_gone("Exchange", WAIT).unwrap();
    app.press("label:Close Funding Rates settings").unwrap();
    app.wait_for_gone("id:funding-rates-settings", WAIT)
        .unwrap();

    // "Add pair" offers the perpetuals of the exchanges that report
    // funding; one already watched is refused, and the widget says so.
    app.press("id:funding-rates-add-pair").unwrap();
    app.wait_for("id:market-picker").unwrap();
    app.wait_for("Bybit ETH/USDT PERP USDT-M").unwrap();
    assert_eq!(app.screen().count("role:option").unwrap(), 3);
    app.press("Bybit BTC/USDT PERP USDT-M").unwrap();
    app.wait_for_gone("id:market-picker", WAIT).unwrap();
    assert!(app.shows("Pair already added."));
    app.press("id:funding-rates-add-pair").unwrap();
    app.wait_for("Bybit ETH/USDT PERP USDT-M").unwrap();
    assert!(!app.shows("Pair already added."));
    app.press("Bybit ETH/USDT PERP USDT-M").unwrap();
    app.wait_for("label:Change pair: Bybit ETH/USDT").unwrap();
    app.wait_until("the new row's rates", WAIT, |screen| aged(screen) == 3)
        .unwrap();

    // A pair's cell changes it (its Clear removes it), and × removes one.
    app.press("label:Change pair: Hyperliquid ETH/USDC")
        .unwrap();
    app.wait_for("label:Remove pair").unwrap();
    app.press("label:Remove pair").unwrap();
    app.wait_for_gone("label:Change pair: Hyperliquid ETH/USDC", WAIT)
        .unwrap();
    app.press("label:Remove pair: Bybit ETH/USDT").unwrap();
    app.wait_for_gone("label:Change pair: Bybit ETH/USDT", WAIT)
        .unwrap();
    assert!(app.shows("BTC/USDT"));

    // A pane narrower than the columns keeps them whole and scrolls.
    app.set_viewport(Size::new(px(240.0), px(500.0))).unwrap();
    app.wait(std::time::Duration::from_millis(200)).unwrap();
    let (_, pane_width) = span(&app, "funding-rates");
    let (_, table_width) = span(&app, "funding-rates-table");
    assert!(
        table_width > pane_width + 50.0,
        "{table_width} in {pane_width}"
    );
    let titles = [
        "Pair", "1H", "8H", "1Y", "Paid 7D", "90D Pctl", "Interval", "Age", "X",
    ]
    .map(|title| span(&app, &format!("funding-rates-title-{title}")).1);
    assert!((titles.iter().sum::<f32>() - table_width).abs() < 0.5);

    // With no market left the titles go, and "Add pair" stays.
    app.press("label:Remove pair: Bybit BTC/USDT").unwrap();
    app.wait_for_gone("Pair", WAIT).unwrap();
    assert!(app.shows("Add pair"));
}

/// The titles a new table shows, in order.
const SHOWN: [&str; 9] = [
    "Exchange", "Pair", "1H", "1Y", "Paid 7D", "90D Pctl", "Interval", "Age", "X",
];

/// `row`'s figure of `past`.
fn of_past(row: &Row, past: Past) -> &Figure {
    row.figure(Column::Past(past)).unwrap()
}

/// `summary` as asked for, or the error it failed with.
fn asked(summary: Result<Value, ApiError>) -> QueryState<FundingSummary> {
    let mut state = QueryState::default();
    match summary {
        Ok(reply) => state.data = Some(Rc::new(FundingSummary::read(&reply).unwrap())),
        Err(error) => state.error = Some(error),
    }
    state
}

#[test]
fn what_a_market_has_paid_is_shown_or_said_why_not() {
    let markets = [
        perp("bybit", "BTC", "USDT"),
        perp("bybit", "SOL", "USDT"),
        perp("hyperliquid", "ETH", "USDC"),
    ];
    let now = unix_ms();
    let read = |past: Vec<(&str, QueryState<FundingSummary>)>| {
        let past: Vec<_> = past
            .into_iter()
            .map(|(id, state)| (id.to_owned(), state))
            .collect();
        let besides = Besides {
            past,
            ..Besides::default()
        };
        session::rows_of(&session::ordered(&markets), &[], &besides, now)
    };
    let of = |row: &Row| Past::ALL.map(|past| of_past(row, past).text().to_owned());
    let shown = read(vec![
        ("bybit", asked(Ok(stub_summary("bybit")))),
        ("hyperliquid", asked(Ok(stub_summary("hyperliquid")))),
    ]);
    let (btc, sol, eth) = (&shown[0], &shown[1], &shown[2]);
    assert_eq!(of(btc), ["0.142%", "0.655%", "—", "41.7"]);
    assert_eq!(of(eth), ["-0.21%", "—", "-1.93%", "88.0"]);
    assert_eq!(of_past(btc, Past::Week).sign(), Some(Sign::Positive));
    assert_eq!(of_past(eth, Past::Week).sign(), Some(Sign::Negative));
    assert_eq!(of_past(btc, Past::Percentile).sign(), Some(Sign::Zero));
    // Too short a past, a gap in it, and no row at all each say so.
    let says = |row: &Row, past| of_past(row, past).says.clone();
    assert!(says(btc, Past::Quarter).contains("only: this needs 90 days"));
    assert!(says(eth, Past::Month).contains("of the last 30 days is missing"));
    assert_eq!(of(sol), ["—"; 4]);
    assert!(says(sol, Past::Week).contains("no settled rates of this market"));
    // One whose exchange publishes none says where its figures are from.
    assert!(says(eth, Past::Week).contains("Hyperliquid publishes no past rates"));
    assert!(!says(btc, Past::Week).contains("publishes"));

    // Still fetching, still loading, not served yet, and failed.
    let mut half = stub_summary("bybit");
    half["complete"] = json!(false);
    let missing = ApiError::api(Some(404), "HTTP_ERROR", "HTTP 404");
    let off = ApiError::api(Some(503), "RECORDER_OFF", "The recorder is off");
    for (state, said) in [
        (asked(Ok(half)), "The past is still being fetched."),
        (QueryState::default(), "loading"),
        (asked(Err(missing)), "does not serve funding history yet"),
        (asked(Err(off)), "The recorder is off"),
    ] {
        let rows = read(vec![("bybit", state)]);
        let quarter = of_past(&rows[0], Past::Quarter);
        assert!(quarter.says.contains(said), "{}", quarter.says);
        assert_eq!(quarter.text(), "—");
    }
}

/// The titles shown, from left to right.
fn titles(app: &Headless) -> Vec<String> {
    let mut titles: Vec<(f32, String)> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| node.bounds.size.height.0 > 0.0)
        .filter_map(|node| {
            let name = node
                .test_id?
                .strip_prefix("funding-rates-title-")?
                .to_owned();
            Some((node.bounds.origin.x.0, name))
        })
        .collect();
    titles.sort_by(|a, b| a.0.total_cmp(&b.0));
    titles.dedup_by(|a, b| a.1 == b.1);
    titles.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn a_moved_column_stays_moved_after_a_restart() {
    let (mut app, network, storage) =
        start_holding(nsh_testing::windowed_root::<Harness>(), Vec::new());
    app.wait_for("0.142%").unwrap();
    app.wait_for("88.0").unwrap();
    assert_eq!(titles(&app), SHOWN);
    // One request per exchange watched, however many columns show it.
    let requests = network.requests().into_iter();
    let asked = requests.filter(|request| request.url.contains("/v1/funding-summary/"));
    assert_eq!(asked.count(), 2);

    // Onto the first title, and past the ×, which stays the last.
    let options = DragOptions::default();
    app.drag(
        "id:funding-rates-title-Paid 7D",
        point(px(-3000.0), px(0.0)),
        options,
    )
    .unwrap();
    app.wait(WAIT / 50).unwrap();
    app.drag(
        "id:funding-rates-title-1H",
        point(px(3000.0), px(0.0)),
        options,
    )
    .unwrap();
    app.wait(WAIT / 50).unwrap();
    let moved = [
        "Paid 7D", "Exchange", "Pair", "1Y", "90D Pctl", "Interval", "Age", "1H", "X",
    ];
    assert_eq!(titles(&app), moved);

    drop(app);
    let saved = storage.entries().into_iter().collect();
    let (mut app, _, _) = start_holding(nsh_testing::windowed_root::<Reopened>(), saved);
    app.wait_for("0.142%").unwrap();
    assert_eq!(titles(&app), moved);
}

#[test]
fn a_coins_funding_is_that_of_every_market_of_it() {
    let markets = [
        perp("bybit", "1000PEPE", "USDT"),
        perp("bybit", "SOL", "USDT"),
        perp("bybit", "XRP", "USDT"),
        perp("hyperliquid", "kPEPE", "USDC"),
    ];
    let ids: Vec<String> = markets
        .iter()
        .filter_map(|market| market.market_id.clone())
        .collect();
    let read = |state: QueryState<CoinTotals>| {
        let besides = Besides {
            coins: vec![(ids.clone(), state)],
            ..Besides::default()
        };
        let rows = session::rows_of(&session::ordered(&markets), &[], &besides, unix_ms());
        let coin = |row: &Row| row.figure(Column::Coin).unwrap().clone();
        rows.iter().map(coin).collect::<Vec<_>>()
    };
    let mut state = QueryState::default();
    assert!(read(state.clone())[0].says.contains("loading"));
    state.data = Some(Rc::new(CoinTotals::read(&stub_totals()).unwrap()));
    let [bybit, sol, xrp, hyperliquid] = &read(state)[..] else {
        panic!("a row per market");
    };
    assert_eq!(
        (bybit.text(), bybit.sign()),
        ("6.12%", Some(Sign::Positive))
    );
    assert_eq!(bybit, hyperliquid);
    for part in [
        "PEPE's",
        "Bybit  58.9% of it at 6.6%",
        "Hyperliquid  41.1% of it at -2.1%",
    ] {
        assert!(bybit.says.contains(part), "{}", bybit.says);
    }
    assert_eq!((sol.text(), xrp.text()), ("—", "—"));
    assert!(sol.says.contains("open interest of SOL"));
    assert!(xrp.says.contains("not recorded"));
}

#[test]
fn the_coins_average_is_asked_once_and_only_while_it_shows() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Pepes>());
    app.wait_for("1000PEPE/USDT").unwrap();
    app.wait_for("Paid 7D").unwrap();
    let asked = |network: &StubNetwork| {
        let requests = network.requests().into_iter();
        requests
            .map(|request| request.url)
            .filter(|url| url.contains("/v1/market-totals"))
            .collect::<Vec<_>>()
    };
    assert!(!app.shows("Coin 1Y") && asked(&network).is_empty());

    app.press("Widget settings").unwrap();
    app.press("label:Show Coin Average").unwrap();
    app.wait_until("both show PEPE's", WAIT, |screen| {
        screen.count("6.12%") == Ok(2)
    })
    .unwrap();
    // Right of the market's own yearly rate, for every market at once.
    let shown = titles(&app);
    let at = shown.iter().position(|title| title == "Coin 1Y").unwrap();
    assert_eq!(shown[at - 1], "1Y");
    let urls = asked(&network);
    assert_eq!(urls.len(), 1, "{urls:?}");
    let ids = "%5B%22bybit%3Aperp%3A1000PEPEUSDT%22%2C%22hyperliquid%3Aperp%3AkPEPEUSDC%22%5D";
    assert!(
        urls[0].ends_with(&format!("?by=coin&marketIds={ids}")),
        "{urls:?}"
    );
}
