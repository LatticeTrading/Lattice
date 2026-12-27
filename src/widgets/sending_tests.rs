//! A market pressed in any list goes to the list's link color: each widget
//! that sends one, beside a blue chart, over a stubbed Ferris that lists,
//! prices and trades a few markets (and, for the widgets that show an
//! account, the stubbed exchanges it is on). One press moves the chart, the
//! presses a widget had before still do what they did, and with no color
//! nothing is sent and nothing pressed looks as if it were.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    storage::Storage,
    time::unix_ms,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{DragOptions, Headless, MemoryStorage, StubNetwork, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    WidgetKind, WidgetSettings,
    common::{
        accounts::{
            AddressGroups,
            testing::{self, USER, account},
        },
        ferris_bench::{FERRIS, answer},
        trade_bench::{self, Exchange, RENDEZVOUS},
    },
    picker::Picker,
};
use crate::{
    data::{
        DataServices,
        ferris::{MarketSelection, StatsFieldName},
        hyperliquid::HyperliquidConfig,
        wallet::{Reach, testing::StandIn},
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::{self, StoredWorkspace},
};

/// What the test's storage says of whether the app has a wallet and an
/// exchange that trades.
const TRADES: &str = "lattice.test.trades";

/// A market's row, in a catalog and in its statistics. Hyperliquid's
/// perpetuals are known there by their coin, and its spot pairs by number.
fn row(exchange: &str, base: &str, kind: &str) -> Value {
    let perp = kind == "perp";
    let quote = if exchange == "hyperliquid" {
        "USDC"
    } else {
        "USDT"
    };
    let native = match (exchange, perp) {
        ("hyperliquid", true) => base.to_owned(),
        ("hyperliquid", false) => format!("@{base}"),
        _ => format!("{base}{quote}"),
    };
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "type": kind,
        "active": true,
        "marketId": format!("{exchange}:{kind}:{native}"),
        "exchangeMarketId": native,
        "category": if exchange == "bybit" && perp { json!("linear") } else { Value::Null },
        "settle": if perp { json!(quote) } else { Value::Null },
        "info": { "exchangeSymbol": native },
    })
}

/// A market as the market picker hands it over.
fn market(exchange: &str, base: &str, kind: &str) -> MarketSelection {
    MarketSelection::from_catalog(&row(exchange, base, kind), exchange)
        .expect("a catalog row with a symbol")
}

fn ether() -> MarketSelection {
    market("bybit", "ETH", "perp")
}

/// What Bybit and Hyperliquid support, all that a widget here asks for, and
/// Binance's one stream of every market's liquidations.
fn capabilities() -> Value {
    let every = json!({
        "state": "supported", "supportedProducts": ["perp", "spot", "future"],
        "marketScope": "marketSpecific", "mode": "websocket",
    });
    let fields: serde_json::Map<String, Value> = StatsFieldName::ALL
        .into_iter()
        .map(|field| (field.as_str().to_owned(), json!({ "state": "supported" })))
        .collect();
    let exchange = |id: &str| {
        json!({
            "exchange": id,
            "features": {
                "fetchMarkets": every, "fetchOhlcv": every,
                "realtime": { "trades": every, "orderbook": every, "liquidations": every },
            },
            "marketStats": {
                "state": "supported",
                "scope": { "exchange": id, "params": {} },
                "fields": { "perp": fields },
                "pollIntervalMs": 5000,
                "staleAfterMs": 60000,
            },
        })
    };
    let whole = json!({
        "state": "supported", "supportedProducts": ["perp"],
        "marketScope": "allMarkets", "mode": "websocket",
    });
    json!({ "exchanges": [
        exchange("bybit"),
        exchange("hyperliquid"),
        { "exchange": "binance", "features": { "realtime": { "liquidations": whole } } },
    ] })
}

/// The statistics of `exchange`'s two perpetuals: ether is marked at 3,000,
/// and its funding is the higher on Bybit.
fn statistics(exchange: &str) -> Value {
    let now = unix_ms() - 1_000.0;
    let of = |base: &str, mark: &str, volume: f64| {
        let mut market = row(exchange, base, "perp");
        let price = |amount: &str| json!({ "amount": amount, "baseAsset": base, "quoteAsset": market["quote"] });
        let apr = if exchange == "bybit" { "20" } else { "5" };
        let funding = json!({
            "rate": "0.0001",
            "equivalents": { "annualizedPercent": apr, "hourlyPercent": "0.00125" },
            "paymentIntervalMs": 3_600_000.0,
        });
        let mut fields = serde_json::Map::new();
        for (name, value) in [
            ("markPrice", price(mark)),
            ("indexPrice", price("2990")),
            ("lastPrice", price(mark)),
            ("funding", funding.clone()),
            ("lastSettledFunding", funding),
            ("volume24h", json!({ "quoteVolume": volume })),
            (
                "openInterest",
                json!({ "openInterestAmount": 50_000.0, "openInterestValue": volume }),
            ),
        ] {
            fields.insert(
                name.to_owned(),
                json!({ "state": "available", "value": value, "receivedTimestamp": now }),
            );
        }
        market["fields"] = Value::Object(fields);
        market
    };
    json!({
        "timestamp": now,
        "coverage": { "returnedMarkets": 2, "enumerationComplete": true },
        "markets": [of("BTC", "60000", 5e9), of("ETH", "3000", 2e9)],
    })
}

/// Answers the stubbed Ferris's `POST`s.
fn ferris(request: HttpRequest, reply: StubReply) {
    let asked: Value = match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let exchange = asked["exchange"].as_str().unwrap_or_default();
    let now = unix_ms();
    let body = match request.url.rsplit('/').next().unwrap_or_default() {
        "fetchMarkets" => json!([
            row(exchange, "BTC", "perp"),
            row(exchange, "ETH", "perp"),
            row(exchange, "ETH", "spot"),
        ]),
        "fetchMarketStats"
            if asked["params"]["category"] != "inverse" && asked["params"]["type"] != "future" =>
        {
            statistics(exchange)
        }
        "fetchMarketStats" => json!({
            "timestamp": now,
            "coverage": { "returnedMarkets": 0, "enumerationComplete": true },
            "markets": [],
        }),
        "fetchTrades" => json!([
            { "id": "1", "timestamp": now - 2_000.0, "price": 3_000.0, "amount": 200.0, "side": "buy" },
        ]),
        "fetchOrderBook" => json!({
            "bids": [[2_999.0, 2.0]], "asks": [[3_001.0, 1.0]], "timestamp": now,
        }),
        _ => json!([]),
    };
    answer(reply, 200, &body);
}

/// The workspace the test saved, opened as the shell opens it, over the
/// stubbed services; and what its chart charts.
#[component]
fn Restored() -> impl IntoElement {
    let config = if Storage::get_item(TRADES).is_some() {
        trade_bench::config(&StandIn::new(Reach::Page, &["Rabby Wallet"]))
    } else {
        testing::config(HyperliquidConfig::production().weight_per_minute)
    };
    let services = DataServices::provide_with(config);
    provide_context(Clock::restore());
    AddressGroups::provide();
    let mut saved = storage::load();
    layout::normalize(&mut saved);
    let workspace = signal(saved);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let charted = move || {
        let saved = workspace.with(|state| serde_json::to_value(state).expect("it is saved"));
        let market = settings_of(&saved, "chart")
            .and_then(|settings| MarketSelection::from_value(&settings["market"]))
            .map_or_else(
                || "its default".to_owned(),
                |market| {
                    let kind = market.kind.as_str();
                    format!("{} {} {kind}", market.exchange, market.symbol)
                },
            );
        format!("charting {market}")
    };
    view()
        .size_full()
        .flex_col()
        .child(text(charted))
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// The settings saved in the first tab of the widget `kind`.
fn settings_of(value: &Value, kind: &str) -> Option<Value> {
    match value {
        Value::Object(members) if members.get("kind") == Some(&json!(kind)) => {
            Some(members.get("settings").cloned().unwrap_or_default())
        }
        Value::Object(members) => members.values().find_map(|value| settings_of(value, kind)),
        Value::Array(list) => list.iter().find_map(|value| settings_of(value, kind)),
        _ => None,
    }
}

/// An app with a `kind` widget over a blue chart.
struct Beside {
    app: Headless,
}

impl Beside {
    /// The widget with `settings`, linked to `color`.
    fn linked(kind: WidgetKind, settings: Value, color: Option<LinkColor>) -> Self {
        let mut workspace = StoredWorkspace::default();
        layout::normalize(&mut workspace);
        layout::spawn(&mut workspace, kind);
        let widget = layout::widget_ids(&workspace)
            .into_iter()
            .next()
            .expect("the widget just added");
        let settings = WidgetSettings::read(kind, settings)
            .with_link(color)
            .expect("it has a link color");
        layout::set_tab_settings(&mut workspace, widget, &settings);
        layout::spawn(&mut workspace, WidgetKind::Chart);

        let mut saved = BTreeMap::from([(
            "lattice.workspace.v1".to_owned(),
            serde_json::to_string(&workspace).expect("a workspace is saved"),
        )]);
        let mut routes = vec![
            (
                format!("GET {FERRIS}/v1/capabilities"),
                StubRoute::Handler(Arc::new(|_: HttpRequest, reply: StubReply| {
                    answer(reply, 200, &capabilities());
                })),
            ),
            (
                format!("GET {FERRIS}/v1/correlations*"),
                StubRoute::Handler(Arc::new(|_: HttpRequest, reply: StubReply| {
                    let id = &row("bybit", "ETH", "perp")["marketId"];
                    let ether = json!({
                        "marketId": id, "symbol": "ETH/USDT", "correlation": 0.87, "beta": 1.31,
                        "samples": 90,
                    });
                    answer(
                        reply,
                        200,
                        &json!({ "loaded": 1, "of": 1, "rows": [ether] }),
                    );
                })),
            ),
            (
                format!("GET {FERRIS}/v1/census*"),
                StubRoute::Handler(Arc::new(|request: HttpRequest, reply: StubReply| {
                    let market = json!({ "market": "ETH", "base": "ETH", "markPrice": 3_000.0 });
                    let body = if request.url.contains("/positions") {
                        json!({ "columns": ["market", "address", "size"],
                                "positions": [["ETH", USER, 100.0]] })
                    } else {
                        json!({ "venues": [
                            { "exchange": "hyperliquid", "markets": [market] },
                        ] })
                    };
                    answer(reply, 200, &body);
                })),
            ),
            (
                format!("GET {FERRIS}/v1/market-totals?*"),
                StubRoute::Handler(Arc::new(|_: HttpRequest, reply: StubReply| {
                    let largest = ether().market_id;
                    let row = json!({ "key": "ETH", "oiUsd": 5e9,
                        "largest": { "exchange": "bybit", "marketId": largest } });
                    answer(reply, 200, &json!({ "by": "coin", "rows": [row] }));
                })),
            ),
            (
                format!("GET {FERRIS}/v1/recorder/markets*"),
                StubRoute::Handler(Arc::new(|_: HttpRequest, reply: StubReply| {
                    // One that did not move is where the quadrant's axes
                    // cross.
                    let row = json!(["bybit", ether().market_id, "ETH/USDT", 5e9, 0.0, 0.0]);
                    let columns =
                        json!(["exchange", "marketId", "symbol", "oiUsd", "oi1h", "price1h"]);
                    answer(reply, 200, &json!({ "columns": columns, "rows": [row] }));
                })),
            ),
            (
                format!("POST {FERRIS}/v1/*"),
                StubRoute::Handler(Arc::new(ferris)),
            ),
        ];
        if kind == WidgetKind::OpenOrders {
            let exchange = Exchange::new();
            exchange.rest(7001, "ETH", "A", "2000.0", "0.5");
            exchange.rest(7002, "DOGE", "B", "0.1", "100");
            routes.extend(trade_bench::routes(&exchange));
            saved.insert(RENDEZVOUS.to_owned(), exchange.id.clone());
            saved.insert(TRADES.to_owned(), String::new());
        } else {
            routes.extend(testing::routes());
        }
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Restored>());
        config.viewport = Size::new(px(1600.0), px(1400.0));
        config.storage = Some(MemoryStorage::new(saved));
        config.network = Some(Arc::new(StubNetwork::new(routes)));
        config.environment.os = Os::Windows;
        config.environment.idiom = Idiom::Desktop;
        let app = Headless::start(config).expect("the app starts");
        let mut beside = Self { app };
        beside.charts("its default");
        beside
    }

    fn blue(kind: WidgetKind, settings: Value) -> Self {
        Self::linked(kind, settings, Some(LinkColor::Blue))
    }

    /// Waits until the chart charts `market`.
    fn charts(&mut self, market: &str) {
        self.app.wait_for(&format!("charting {market}")).unwrap();
    }

    /// Whether the chart still charts `market`, a moment later.
    fn still_charts(&mut self, market: &str) -> bool {
        self.app.settle();
        self.app.shows(&format!("charting {market}"))
    }

    /// Presses what `selector` names once it is there.
    fn press(&mut self, selector: &str) {
        self.app.wait_for(selector).unwrap();
        self.app.press(selector).unwrap();
    }

    /// Presses what `selector` names once it is a button.
    fn press_button(&mut self, selector: &str) {
        self.app.wait_for(selector).unwrap();
        self.app
            .wait_until("it is a button", WAIT, |screen| pressable(screen, selector))
            .unwrap();
        self.app.press(selector).unwrap();
    }

    /// Opens the market picker with `selector`, and closes it.
    fn opens_the_picker(&mut self, selector: &str) {
        self.press(selector);
        self.app.wait_for("id:market-picker").unwrap();
        self.app.press_key("Escape").unwrap();
        self.app.wait_for_gone("id:market-picker", WAIT).unwrap();
    }
}

/// Whether a button holds what `selector` names, or is it.
fn pressable(screen: &nsh_testing::Screen, selector: &str) -> bool {
    let inside = match selector.rsplit_once(" >> ") {
        Some((view, held)) => format!("{view} >> role:button >> {held}"),
        None => format!("role:button >> {selector}"),
    };
    let itself = selector
        .strip_prefix("label:")
        .map(|label| format!("role:button[{label}]"));
    screen.count(&inside).is_ok_and(|count| count > 0)
        || itself.is_some_and(|itself| screen.count(&itself).is_ok_and(|count| count > 0))
}

/// What each widget whose rows or cells do nothing else shows of ether, a
/// press on which sends it: its settings, what is pressed, and the market
/// that goes to the chart.
fn plain() -> Vec<(WidgetKind, Value, &'static str, &'static str)> {
    let one = json!({ "markets": [ether()] });
    let bybit = "bybit ETH/USDT perp";
    let hyperliquid = "hyperliquid ETH/USDC perp";
    vec![
        (WidgetKind::MarketScreener, json!({}), "ETH/USDT", bybit),
        (
            WidgetKind::Watchlist,
            json!({ "lists": [{ "name": "Majors", "markets": [ether()] }] }),
            "ETH/USDT",
            bybit,
        ),
        (WidgetKind::WhaleTape, one.clone(), "600.0K", bybit),
        (WidgetKind::TradeStream, one.clone(), "3000.00", bybit),
        (
            WidgetKind::LiquidationFeed,
            json!({ "markets": [ether()], "exchanges": ["binance"] }),
            TOTAL,
            bybit,
        ),
        (WidgetKind::FundingRates, one.clone(), "1h", bybit),
        (WidgetKind::BasisMonitor, one.clone(), "2,990.00", bybit),
        (WidgetKind::OpenInterest, one.clone(), "50.00K ETH", bybit),
        (WidgetKind::BookImbalance, one.clone(), "6.67", bybit),
        (
            WidgetKind::PriceDeltaMonitor,
            json!({ "comparisonMarkets": [ether()] }),
            "+0.000%",
            bybit,
        ),
        (WidgetKind::Positions, account(USER), "ETH", hyperliquid),
        (WidgetKind::TradeHistory, account(USER), "ETH", hyperliquid),
        (
            WidgetKind::RiskMonitor,
            account(USER),
            "id:risk-monitor-table >> text:ETH",
            hyperliquid,
        ),
        (WidgetKind::CorrelationMatrix, json!({}), "ETH", bybit),
        (WidgetKind::CorrelationFinder, json!({}), "0.87", bybit),
        (
            WidgetKind::LargePositions,
            json!({}),
            "$300.0K",
            hyperliquid,
        ),
        (
            WidgetKind::MarketTotals,
            json!({ "by": "coin" }),
            "ETH",
            bybit,
        ),
    ]
}

/// Ether's line of the liquidations' totals.
const TOTAL: &str =
    "label:Bybit ETH/USDT PERP USDT-M: longs 0 in 0 liquidations, shorts 0 in 0 liquidations";

#[test]
fn a_press_sends_the_market_to_a_chart_of_the_widgets_color() {
    // Each in an app of its own, at once.
    std::thread::scope(|scope| {
        for (kind, settings, pressed, sent) in plain() {
            scope.spawn(move || {
                let mut beside = Beside::blue(kind, settings);
                beside.press_button(pressed);
                beside.charts(sent);
            });
        }
    });
}

#[test]
fn a_widget_with_no_color_has_no_button_and_sends_nothing() {
    std::thread::scope(|scope| {
        for (kind, settings, pressed, _) in plain() {
            scope.spawn(move || {
                let mut beside = Beside::linked(kind, settings, None);
                beside.press(pressed);
                assert!(beside.still_charts("its default"), "{kind:?}");
                assert!(!pressable(beside.app.screen(), pressed), "{kind:?}");
            });
        }
    });
}

#[test]
fn the_presses_a_row_had_before_still_do_what_they_did() {
    let one = json!({ "markets": [ether()] });
    // × takes a market off a watchlist, and sends nothing.
    let mut watchlist = Beside::blue(
        WidgetKind::Watchlist,
        json!({ "lists": [{ "name": "Majors", "markets": [ether()] }] }),
    );
    watchlist.press("label:Remove bybit ETH/USDT from the watchlist");
    watchlist
        .app
        .wait_for("No pairs in this list yet.")
        .unwrap();
    assert!(watchlist.still_charts("its default"));

    // A market's own cell opens the picker, and × removes it.
    for (kind, settings, change, remove) in [
        (
            WidgetKind::FundingRates,
            one.clone(),
            "label:Change pair: Bybit ETH/USDT",
            "label:Remove pair: Bybit ETH/USDT",
        ),
        (
            WidgetKind::BasisMonitor,
            one.clone(),
            "label:Change market: Bybit ETH/USDT PERP USDT-M",
            "label:Remove market: Bybit ETH/USDT PERP USDT-M",
        ),
        (
            WidgetKind::OpenInterest,
            one.clone(),
            "label:Change market: Bybit ETH/USDT",
            "label:Remove market: Bybit ETH/USDT",
        ),
        (
            WidgetKind::BookImbalance,
            one,
            "label:Change market: Bybit ETH/USDT PERP USDT-M",
            "label:Remove Bybit ETH/USDT PERP USDT-M",
        ),
        (
            WidgetKind::PriceDeltaMonitor,
            json!({ "comparisonMarkets": [ether()] }),
            "label:Change comparison market: Bybit ETH/USDT PERP USDT-M",
            "label:Remove Bybit ETH/USDT",
        ),
    ] {
        let mut beside = Beside::blue(kind, settings);
        beside.opens_the_picker(change);
        beside.press(remove);
        beside.app.wait_for_gone(remove, WAIT).unwrap();
        assert!(beside.still_charts("its default"), "{kind:?}");
    }

    // A matrix's row label opens the picker, and a cell is pinned.
    let mut matrix = Beside::blue(WidgetKind::CorrelationMatrix, json!({}));
    matrix.opens_the_picker("id:correlation-matrix-market-1");
    let cell = "id:correlation-matrix-cell-0-1";
    matrix.press(cell);
    let state = matrix.app.screen().accessibility_state(cell).unwrap();
    assert!(state.selected, "the cell is pinned");
    assert!(matrix.still_charts("its default"));
}

#[test]
fn an_exchange_watched_whole_is_no_market_to_send() {
    let settings = json!({ "markets": [ether()], "exchanges": ["binance"] });
    let mut feed = Beside::blue(WidgetKind::LiquidationFeed, settings);
    let whole =
        "label:Binance (all markets): longs 0 in 0 liquidations, shorts 0 in 0 liquidations";
    feed.press(whole);
    assert!(feed.still_charts("its default"));
    assert!(!pressable(feed.app.screen(), whole) && pressable(feed.app.screen(), TOTAL));
}

#[test]
fn a_tile_is_read_out_and_sent() {
    let mut map = Beside::blue(WidgetKind::MarketHeatmap, json!({}));
    let tile = "id:market-heatmap-tile-1";
    map.press(tile);
    map.charts("bybit ETH/USDT perp");
    let state = map.app.screen().accessibility_state(tile).unwrap();
    assert!(state.selected, "the tile is read out");
}

#[test]
fn a_funding_rate_is_read_out_and_sends_its_own_market() {
    let settings = json!({ "view": "exchange" });
    let mut heat = Beside::blue(WidgetKind::FundingHeatmap, settings.clone());
    // A coin's name sends its market that trades most.
    heat.press_button("id:funding-heatmap-map >> text:BTC");
    heat.charts("bybit BTC/USDT perp");
    // A cell sends its own exchange's.
    heat.press("label:ETH · Bybit ETH/USDT: 20.00% a year");
    heat.charts("bybit ETH/USDT perp");
    assert!(heat.app.shows("20.00% a year"));
    heat.press("label:ETH · Hyperliquid ETH/USDC: 5.00% a year");
    heat.charts("hyperliquid ETH/USDC perp");

    // With no color a cell is read out all the same.
    let mut heat = Beside::linked(WidgetKind::FundingHeatmap, settings, None);
    heat.press("label:ETH · Hyperliquid ETH/USDC: 5.00% a year");
    assert!(heat.still_charts("its default"));
    assert!(heat.app.shows("5.00% a year"));
}

#[test]
fn a_dot_of_the_quadrant_is_sent() {
    let quadrant = json!({ "view": "quadrant" });
    let plot = "id:open-interest-quadrant-xy";
    let drawn = "label:Positioning over 1h: 0 Shorts opening, 0 Longs opening, 0 Shorts covering, \
                 0 Longs closing";
    let mut linked = Beside::blue(WidgetKind::OpenInterest, quadrant);
    linked.app.wait_for(drawn).unwrap();
    // Its market is found once its exchange's catalog is there, which is
    // asked for some seconds after the app started.
    let still = Point::new(px(0.0), px(0.0));
    for _ in 0..60 {
        linked
            .app
            .drag(plot, still, DragOptions::default())
            .unwrap();
        linked.app.wait(Duration::from_millis(250)).unwrap();
        if linked.app.shows("charting bybit ETH/USDT perp") {
            return;
        }
    }
    panic!("no press sent the dot's market");
}

#[test]
fn a_funding_pair_is_picked_and_sends_the_leg_pressed() {
    const PICKED: &str = "id:funding-arb-picked";
    let mut arb = Beside::blue(WidgetKind::FundingArb, json!({ "assets": ["ETH"] }));
    let row = "id:funding-arb-row-ETH";
    // The pair's own cells send the long market as they pick the row.
    arb.press("label:Pick ETH: long on Hyperliquid, short on Bybit");
    arb.app.wait_for(PICKED).unwrap();
    arb.charts("hyperliquid ETH/USDC perp");
    // A leg's cell of the row picked sends its own and keeps it picked.
    arb.press(&format!("{row} >> text:Bybit"));
    arb.charts("bybit ETH/USDT perp");
    arb.press(&format!("{row} >> text:Hyperliquid"));
    arb.charts("hyperliquid ETH/USDC perp");
    assert!(arb.app.screen().matches(PICKED).unwrap());
    // So does a leg's line of the strip.
    arb.press("label:Short Bybit ETH/USDT");
    arb.charts("bybit ETH/USDT perp");
    // A second press on another cell lets the row go, and sends nothing.
    arb.press("label:Pick ETH: long on Hyperliquid, short on Bybit");
    arb.app.wait_for_gone(PICKED, WAIT).unwrap();
    assert!(arb.still_charts("bybit ETH/USDT perp"));
    // A leg's cell of a row not picked picks it, and sends its own.
    arb.press(&format!("{row} >> text:Hyperliquid"));
    arb.app.wait_for(PICKED).unwrap();
    arb.charts("hyperliquid ETH/USDC perp");

    // With no color a second press lets go wherever it is.
    let mut arb = Beside::linked(WidgetKind::FundingArb, json!({ "assets": ["ETH"] }), None);
    for picked in [true, false] {
        arb.press(&format!("{row} >> text:Bybit"));
        arb.app
            .wait_until("the row's pick", WAIT, |screen| {
                screen.matches(PICKED) == Ok(picked)
            })
            .unwrap();
    }
    assert!(arb.still_charts("its default"));
}

#[test]
fn an_order_sends_its_market_and_is_still_cancelled() {
    let mut orders = Beside::blue(WidgetKind::OpenOrders, json!({}));
    orders.press("Connect wallet");
    orders.press("label:Enable trading on Hyperliquid");
    let row = "id:open-orders-order-hyperliquid-7001";
    // Ether's perpetual, which Hyperliquid calls so, and not its spot pair.
    orders.press_button(&format!("{row} >> text:ETH"));
    orders.charts("hyperliquid ETH/USDC perp");
    // One in a market Ferris does not list is no button.
    let unknown = "id:open-orders-order-hyperliquid-7002 >> text:DOGE";
    assert!(!pressable(orders.app.screen(), unknown));
    orders.press("id:open-orders-cancel-hyperliquid-7001");
    orders.app.wait_for_gone(row, WAIT).unwrap();
    assert!(orders.still_charts("hyperliquid ETH/USDC perp"));
}
