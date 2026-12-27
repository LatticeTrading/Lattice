use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

use nsh_core::prelude::*;
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    curve::{Asked, Contract, Curve, annualised, basis},
    picker,
    session::scopes_of,
    settings::{Column, CurveSettings, Margin},
    view::{Drawn, cell_of},
};
use crate::{
    data::{
        ferris::{Capabilities, MarketSelection, StatsSnapshot, universe::FeedSnap},
        net::ApiError,
    },
    layout,
    link::LinkColor,
    widgets::{
        Category, WidgetKind,
        common::{
            ferris_bench::{FERRIS, Routes, answer, start_manual_at, workspace},
            figures::NONE,
            table::{TableSettings, Tone, order_of},
            xy_plot::Layer,
        },
    },
};

const DAY: f64 = 86_400_000.0;
/// 26 March 2027, 08:00 UTC, and 90 days before it.
const MARCH: f64 = 1_806_048_000_000.0;
const NOW: f64 = MARCH - 90.0 * DAY;

/// A market as its exchange's catalog and its statistics list it.
fn market(exchange: &str, name: &str, base: &str, kind: &str, inverse: bool) -> Value {
    let quote = if inverse { "USD" } else { "USDT" };
    let category = match (exchange, inverse) {
        ("bybit", true) => json!("inverse"),
        ("bybit", false) => json!("linear"),
        _ => Value::Null,
    };
    json!({
        "exchange": exchange, "symbol": format!("{base}/{quote}"), "base": base, "quote": quote,
        "type": kind, "active": true, "category": category,
        "settle": if inverse { base } else { quote },
        "marketId": format!("[\"{exchange}\",\"{kind}\",\"{name}\"]"),
        "exchangeMarketId": name, "info": { "exchangeSymbol": name },
    })
}

fn field(value: Value) -> Value {
    json!({ "state": "available", "value": value, "receivedTimestamp": NOW - 1_000.0 })
}

/// `market` marked at `mark`, over an index of 100.
fn priced(mut market: Value, mark: Value, volume: Value) -> Value {
    let price =
        |amount: &Value| json!({ "amount": amount, "baseAsset": "BTC", "quoteAsset": "USD" });
    let mark = if mark.is_null() {
        json!({ "state": "unavailable", "value": null })
    } else {
        field(price(&mark))
    };
    // What settles in the coin says its volume in coins alone.
    let coins = market["settle"] == market["base"];
    let volume = if coins {
        json!({ "baseVolume": volume, "quoteVolume": null })
    } else {
        json!({ "baseVolume": null, "quoteVolume": volume })
    };
    market["fields"] = json!({
        "markPrice": mark,
        "indexPrice": field(price(&json!("100"))),
        "volume24h": field(volume),
    });
    market
}

fn paying(mut market: Value, percent: &str, volume: f64) -> Value {
    let funding = json!({ "rate": "0.0001", "equivalents": { "annualizedPercent": percent } });
    market["fields"] = json!({
        "funding": field(funding),
        "volume24h": field(json!({ "quoteVolume": volume })),
        "markPrice": field(json!({ "amount": "100", "baseAsset": "BTC", "quoteAsset": "USD" })),
    });
    market
}

/// The statistics Ferris has of `exchange`'s markets of one `kind` and
/// margin type. KuCoin's one scope has both.
fn markets_of(exchange: &str, kind: &str, inverse: bool) -> Vec<Value> {
    let future = |name: &str, base: &str, mark: Value, volume: f64| {
        priced(
            market(exchange, name, base, "future", inverse),
            mark,
            json!(volume),
        )
    };
    match (exchange, kind, inverse) {
        ("binance", "future", false) => vec![
            future("BTCUSDT_270326", "BTC", json!("100.95"), 3_000_000.0),
            future("BTCUSDT_270625", "BTC", json!("102"), 0.0),
            future("ETHUSDT_270326", "ETH", json!("101"), 9_000_000.0),
        ],
        ("binance", "future", true) => {
            vec![future("BTCUSD_270326", "BTC", json!("101"), 80.0)]
        }
        ("bybit", "future", false) => vec![
            // Seven days left.
            future("BTCUSDT-02JAN27", "BTC", json!("100.1"), 500.0),
            future("BTCUSDT-26MAR27", "BTC", Value::Null, 500.0),
            future("BTCUSDT-25JUN27", "BTC", json!("101.5"), 500.0),
            // Expired.
            future("BTCUSDT-25DEC26", "BTC", json!("100"), 500.0),
        ],
        ("bybit", "future", true) => vec![future("BTCUSDH27", "BTC", json!("101"), 1.0)],
        ("kucoin", "future", _) => {
            let mut dated = priced(
                market("kucoin", "XBTMH27", "BTC", "future", true),
                json!("100.8"),
                json!(1.0),
            );
            dated["expiry"] = json!(MARCH);
            vec![dated]
        }
        ("binance", "perp", false) => {
            let perp = |name: &str, percent: &str, volume| {
                paying(
                    market("binance", name, "BTC", "perp", false),
                    percent,
                    volume,
                )
            };
            vec![perp("BTCUSDT", "5.5", 9e9), perp("BTCUSDT2", "80", 1e3)]
        }
        ("kucoin", "perp", _) => {
            vec![paying(
                market("kucoin", "XBTUSDM", "BTC", "perp", true),
                "-1.2",
                1e6,
            )]
        }
        _ => Vec::new(),
    }
}

fn snapshot(markets: &[Value]) -> Value {
    json!({
        "timestamp": NOW,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

fn capabilities() -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let exchange = |id: &str, fields: Value| {
        json!({
            "exchange": id,
            "features": { "fetchMarkets": every },
            "marketStats": {
                "state": "supported", "scope": { "exchange": id, "params": {} },
                "fields": fields, "pollIntervalMs": 30_000, "staleAfterMs": 90_000,
            },
        })
    };
    let on = json!({ "state": "supported" });
    let perp = json!({ "funding": on, "markPrice": on, "volume24h": on });
    let future = json!({ "markPrice": on, "indexPrice": on, "volume24h": on });
    let both = json!({ "perp": perp, "future": future });
    json!({ "exchanges": [
        exchange("bybit", both.clone()),
        exchange("binance", both.clone()),
        // Perpetuals alone: nothing of it is asked for.
        exchange("hyperliquid", json!({ "perp": perp })),
        exchange("kucoin", both),
    ] })
}

/// What each scope the widget reads has answered.
fn snaps() -> Vec<Rc<FeedSnap>> {
    let capabilities: Capabilities = serde_json::from_value(capabilities()).unwrap();
    let scopes = scopes_of(&capabilities).into_iter();
    scopes
        .map(|scope| {
            let inverse = scope.params.get("category") == Some(&json!("inverse"));
            let kind = scope.partition.product.as_str();
            let markets = markets_of(&scope.exchange, kind, inverse);
            let snapshot: StatsSnapshot = serde_json::from_value(snapshot(&markets)).unwrap();
            Rc::new(FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), None))
        })
        .collect()
}

fn curve_of(asset: &str, margin: Margin) -> Curve {
    let venues = ["bybit", "binance", "kucoin"].map(str::to_owned);
    let asked = Asked {
        asset: asset.to_owned(),
        margin,
    };
    Curve::of(&snaps(), &venues, &asked, NOW)
}

fn contract<'a>(curve: &'a Curve, name: &str) -> &'a Contract {
    let mut contracts = curve.contracts.iter();
    contracts
        .find(|contract| contract.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

fn near(left: f64, right: f64) -> bool {
    (left - right).abs() < 1e-9
}

#[test]
fn a_basis_is_restated_a_year() {
    let yearly = annualised(0.0095, 90.0).unwrap();
    assert_eq!(crate::format::signed_percent(yearly), "+3.85%");
    assert!(near(basis(100.95, 100.0).unwrap(), 0.0095));
    assert!(near(basis(99.0, 100.0).unwrap(), -0.01));
    // Nothing of what is no price, or has no time left.
    assert_eq!(basis(100.0, 0.0), None);
    assert_eq!(basis(0.0, 100.0), None);
    assert_eq!(annualised(0.01, 0.0), None);
}

#[test]
fn bitcoins_curve_has_the_contracts_of_three_exchanges() {
    let curve = curve_of("BTC", Margin::All);
    let names: Vec<&str> = curve.contracts.iter().map(|c| c.name.as_str()).collect();
    // The first to expire first; the expired one and another coin's are not
    // among them, and KuCoin's is by the day the server says.
    assert_eq!(
        names,
        [
            "BTCUSDT-02JAN27",
            "BTCUSD_270326",
            "BTCUSDT_270326",
            "BTCUSDT-26MAR27",
            "XBTMH27",
            "BTCUSDT_270625",
            "BTCUSDT-25JUN27",
        ]
    );
    let march = contract(&curve, "BTCUSDT_270326");
    assert!(near(march.days, 90.0));
    assert!(near(march.annualised.unwrap(), 0.0095 * 365.0 / 90.0));
    assert_eq!(march.volume, Some(3_000_000.0));
    // One the server says no day of is named, and not placed.
    assert_eq!(curve.undated, ["Bybit BTCUSDH27"]);

    // A line an exchange and margin type, with what its own perpetual pays:
    // the most traded one's.
    let lines: Vec<_> = curve
        .lines
        .iter()
        .map(|line| (line.series.name(), line.venue, line.funding))
        .collect();
    assert_eq!(
        lines,
        [
            ("Binance COIN-M".to_owned(), 1, None),
            ("Binance USDT-M".to_owned(), 1, Some(0.055)),
            ("Bybit USDT-M".to_owned(), 0, None),
            ("KuCoin COIN-M".to_owned(), 2, Some(-0.012)),
        ]
    );
    // A volume said in coins is at the mark.
    assert_eq!(contract(&curve, "BTCUSD_270326").volume, Some(8_080.0));

    let coins: Vec<_> = curve
        .coins
        .iter()
        .map(|coin| (coin.base.as_str(), coin.contracts))
        .collect();
    assert_eq!(coins, [("ETH", 1), ("BTC", 7)]);
    assert_eq!(picker::matching(&curve.coins, " bt").len(), 1);
    assert_eq!(picker::matching(&curve.coins, "").len(), 2);

    // One margin type alone.
    let inverse = curve_of("btc", Margin::Inverse);
    assert_eq!(inverse.contracts.len(), 2);
    assert!(inverse.lines.iter().all(|line| line.series.inverse()));
    assert_eq!(curve_of("BTC", Margin::Linear).contracts.len(), 5);
    assert!(curve_of("DOGE", Margin::All).contracts.is_empty());
}

#[test]
fn a_contract_is_on_its_line_while_it_has_the_days_and_a_basis() {
    let curve = curve_of("BTC", Margin::All);
    let drawn = |least| {
        let drawn = Drawn::of(&curve, least);
        let layers = drawn.figure.layers.iter().map(|layer| match layer {
            Layer::Line(line) => {
                let points = line.points.iter();
                points.map(|(_, y)| y.is_some()).collect::<Vec<_>>()
            }
            Layer::Dots(dots) => vec![true; dots.len()],
            _ => panic!("lines and dots"),
        });
        layers.collect::<Vec<_>>()
    };
    // Bybit's line is the third: its week-old one is not on it, and the one
    // with no mark price is a gap, never zero.
    let bybit = 2 * 2;
    assert_eq!(drawn(14)[bybit], [false, true]);
    assert_eq!(drawn(14)[bybit + 1], [true]);
    assert_eq!(drawn(7)[bybit], [true, false, true]);
    assert_eq!(drawn(180)[bybit], [true]);

    // Its table row says a dash for what is not known.
    let read = |name: &str, column| cell_of(contract(&curve, name), column);
    assert_eq!(read("BTCUSDT-26MAR27", Column::Basis).0, NONE);
    assert_eq!(read("BTCUSDT-26MAR27", Column::Annualised).0, NONE);
    let march = |column| read("BTCUSDT_270326", column);
    assert_eq!(march(Column::Contract).0, "Binance BTCUSDT_270326");
    assert_eq!(march(Column::Expiry).0, "Mar 26 2027");
    assert_eq!(march(Column::Days).0, "90");
    assert_eq!(march(Column::Basis), ("+0.95%".to_owned(), Tone::Up));
    assert_eq!(march(Column::Annualised).0, "+3.85%");
    assert_eq!(march(Column::Volume).0, "$3.000M");
    assert_eq!(read("BTCUSDT-02JAN27", Column::Days).0, "7.0");
    // Nothing traded: faint, in the table and on the plot.
    for column in [Column::Contract, Column::Annualised, Column::Volume] {
        assert_eq!(read("BTCUSDT_270625", column).1, Tone::Faint);
    }
    assert_eq!(read("BTCUSDT_270625", Column::Volume).0, "$0");
    let on = Drawn::of(&curve, 14);
    let Layer::Dots(dots) = &on.figure.layers[3] else {
        panic!("Binance's dots");
    };
    assert_ne!(dots[0].ink, dots[1].ink);

    // The first to expire is first, and the largest yearly basis.
    let order = |settings: &CurveSettings| {
        order_of(&curve, settings.sort(), settings.descending(), |_| true)
    };
    let settings = CurveSettings::default();
    assert_eq!(order(&settings), [0, 1, 2, 3, 4, 5, 6]);
    let yearly = order(&settings.sorted_by(Column::Annualised));
    assert_eq!(curve.contracts[yearly[0]].name, "BTCUSDT-02JAN27");
    assert_eq!(curve.contracts[yearly[6]].name, "BTCUSDT-26MAR27");
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &CurveSettings| serde_json::to_value(settings).unwrap();
    let defaults = CurveSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!((defaults.asset(), defaults.min_days()), ("BTC", 14));
    assert_eq!(defaults.link(), Some(LinkColor::Blue));
    let written = json!({ "asset": "btc", "minDays": 14, "margin": "all", "excludedVenues": [] });
    assert_eq!(CurveSettings::from(written), defaults);

    let value = json!({
        "asset": "ETH", "minDays": 30, "margin": "inverse",
        "excludedVenues": ["binance", "kucoin"], "sort": "volume", "reversed": true,
        "columns": ["days", "volume"], "linkColor": "red",
    });
    let settings = CurveSettings::from(value.clone());
    assert_eq!(settings.margin(), Margin::Inverse);
    assert_eq!(settings.excluded(), ["binance", "kucoin"]);
    assert_eq!(saved(&settings), value);
    let back = settings.clone().with_venue(" Binance ", true);
    assert_eq!(back.excluded(), ["kucoin"]);
    // A column that goes takes the order by it with it; the last one stays.
    let fewer = settings.toggled(Column::Volume).unwrap();
    assert_eq!(fewer.sort(), Column::Expiry);
    assert!(fewer.toggled(Column::Days).is_none());

    let damaged = json!({
        "asset": 7, "minDays": "many", "margin": "cross", "excludedVenues": [3, ""],
        "sort": "price", "linkColor": 7,
    });
    assert_eq!(CurveSettings::from(damaged), defaults);
    assert_eq!(CurveSettings::from(json!([1])), defaults);
    assert_eq!(defaults.with_min_days(9_999).min_days(), 180);
}

#[test]
fn the_registry_lists_it_as_a_widget_a_market_gives_its_coin() {
    let kind = WidgetKind::from_id("futures-curve").expect("the widget is registered");
    assert_eq!(kind.title(), "Futures Curve");
    assert_eq!(kind.category(), Category::Market);
    let ether = MarketSelection {
        base: "ETH".into(),
        ..MarketSelection::bybit_btc_usdt()
    };
    let sent = crate::widgets::WidgetSettings::new(kind).with_market(&ether);
    assert_eq!(sent.unwrap().to_value(), json!({ "asset": "ETH" }));
}

/// A Futures Curve beside a blue chart.
#[component]
fn Beside() -> impl IntoElement {
    workspace(|workspace| {
        layout::spawn(workspace, WidgetKind::Chart);
        layout::spawn(workspace, WidgetKind::FuturesCurve);
    })
}

/// The bodies of the statistics asked for.
type Asks = Arc<Mutex<Vec<Value>>>;

/// Answers as Ferris would, KuCoin's futures with an error while `broken`.
fn routes(asks: &Asks, broken: bool) -> Routes {
    let body = |request: &HttpRequest| match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    };
    let asks = asks.clone();
    let stats = move |request: HttpRequest, reply: StubReply| {
        let body: Value = body(&request);
        asks.lock().unwrap().push(body.clone());
        let word = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let (exchange, kind) = (word(&body["exchange"]), word(&body["params"]["type"]));
        if broken && exchange == "kucoin" && kind == "future" {
            let error = json!({ "code": "EXCHANGE_ERROR", "message": "KuCoin is down" });
            return answer(reply, 502, &error);
        }
        let inverse = body["params"]["category"] == "inverse";
        answer(
            reply,
            200,
            &snapshot(&markets_of(&exchange, &kind, inverse)),
        );
    };
    let catalog = move |request: HttpRequest, reply: StubReply| {
        let body: Value = body(&request);
        let exchange = body["exchange"].as_str().unwrap_or_default();
        let markets: Vec<Value> = [("future", false), ("future", true), ("perp", false)]
            .into_iter()
            .flat_map(|(kind, inverse)| markets_of(exchange, kind, inverse))
            .collect();
        answer(reply, 200, &json!({ "markets": markets }));
    };
    vec![
        (
            format!("GET {FERRIS}/v1/capabilities*"),
            StubRoute::Handler(Arc::new(|_, reply| answer(reply, 200, &capabilities()))),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarketStats"),
            StubRoute::Handler(Arc::new(stats)),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            StubRoute::Handler(Arc::new(catalog)),
        ),
    ]
}

fn open(asks: &Asks, broken: bool) -> Headless {
    let now = UNIX_EPOCH + Duration::from_millis(NOW as u64);
    let root = nsh_testing::windowed_root::<Beside>();
    let (app, _) = start_manual_at(root, routes(asks, broken), now);
    app
}

#[test]
fn the_widget_shows_a_coins_contracts_and_sends_the_one_pressed() {
    let asks = Asks::default();
    let mut app = open(&asks, false);
    app.wait_until("three exchanges", WAIT, |screen| {
        let texts = screen.texts();
        [
            "Binance BTCUSDT_270326",
            "Bybit BTCUSDT-02JAN27",
            "KuCoin XBTMH27",
        ]
        .iter()
        .all(|name| texts.contains(name))
    })
    .unwrap();
    assert!(app.shows("+3.85%"));
    // The perpetuals' funding beside the lines, and why one is left out.
    assert!(app.shows("Perp funding/yr") && app.shows("+5.50%"));
    assert!(
        app.shows("Left out, as the server does not say their day of expiry yet: Bybit BTCUSDH27.")
    );
    // Nothing was asked of an exchange with no dated futures.
    let of = |exchange: &str| {
        let asks = asks.lock().unwrap();
        asks.iter()
            .filter(|ask| ask["exchange"] == exchange)
            .count()
    };
    assert_eq!((of("hyperliquid"), of("kucoin")), (0, 2));

    // The markets a press finds a contract in are asked for once the app has
    // started. A press sends the contract to the blue chart: KuCoin's, routed by the
    // day the server says.
    app.run_for(Duration::from_secs(5)).unwrap();
    app.press("text:KuCoin XBTMH27").unwrap();
    app.wait_until("the chart's market", WAIT, |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.starts_with("BTC/USD ") && text.ends_with("KuCoin"))
    })
    .unwrap();

    // Another coin, by the badge.
    app.press("id:futures-curve-coin").unwrap();
    app.wait_for("id:futures-curve-pick-ETH").unwrap();
    assert!(app.shows("7 contracts"));
    app.press("id:futures-curve-pick-ETH").unwrap();
    app.wait_for("Binance ETHUSDT_270326").unwrap();
    assert!(!app.shows("KuCoin XBTMH27"));
}

#[test]
fn an_exchange_that_does_not_answer_is_said_and_holds_up_no_other() {
    let mut app = open(&Asks::default(), true);
    app.wait_for("Binance BTCUSDT_270326").unwrap();
    app.wait_until("the warning", WAIT, |screen| {
        let texts = screen.texts();
        texts
            .iter()
            .any(|text| text.contains("Could not load KuCoin's futures: KuCoin is down"))
    })
    .unwrap();
    assert!(!app.shows("KuCoin XBTMH27"));
}

#[test]
fn an_error_marks_the_prices_kept_as_stale() {
    let venues = ["binance".to_owned()];
    let failed: Vec<Rc<FeedSnap>> = snaps()
        .iter()
        .map(|snap| {
            let error = ApiError::invalid_response("down");
            Rc::new(FeedSnap::new(
                snap.scope.clone(),
                snap.snapshot.clone(),
                Some(error),
            ))
        })
        .collect();
    let asked = Asked {
        asset: "BTC".to_owned(),
        margin: Margin::All,
    };
    let curve = Curve::of(&failed, &venues, &asked, NOW);
    let march = contract(&curve, "BTCUSDT_270326");
    assert!(march.stale && march.annualised.is_some());
    assert_eq!(cell_of(march, Column::Expiry).1, Tone::Muted);
}
