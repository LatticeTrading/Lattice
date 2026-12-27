use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use nsh_core::prelude::*;
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{EMPTY, UNAVAILABLE, cell_of, refused},
    settings::{Column, CorrelationFinderSettings, Days},
    view::{progress, summary},
};
use crate::{
    data::{
        ferris::{
            MarketSelection,
            correlations::{Correlated, Correlations},
        },
        net::ApiError,
    },
    layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{
        Category, WidgetKind,
        common::{
            choice::Choice,
            ferris_bench::{
                FERRIS, Routes, answer, asked, member, route_of, services, start, start_manual,
            },
            figures::NONE,
            table::TableSettings,
        },
        picker::Picker,
    },
};

/// A row of `exchange`'s catalog.
fn listed(exchange: &str, base: &str) -> Value {
    json!({
        "exchange": exchange, "symbol": format!("{base}/USDT"), "base": base, "quote": "USDT",
        "type": "perp", "active": true, "category": "linear", "settle": "USDT",
        "marketId": id(exchange, base), "info": { "exchangeSymbol": format!("{base}USDT") },
    })
}

/// A catalog id, which is an array written as text and needs encoding in a
/// query.
fn id(exchange: &str, base: &str) -> String {
    format!("[\"{exchange}\",\"perp\",null,\"\",\"{base}USDT\"]")
}

fn ether() -> MarketSelection {
    MarketSelection::from_catalog(&listed("bybit", "ETH"), "bybit").expect("it is a market")
}

fn row(base: &str, figures: [Option<f64>; 3]) -> Value {
    let [correlation, beta, samples] = figures;
    json!({
        "marketId": id("bybit", base), "symbol": format!("{base}/USDT"), "base": base,
        "correlation": correlation, "beta": beta, "samples": samples,
    })
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &CorrelationFinderSettings| serde_json::to_value(settings).unwrap();
    let defaults = CorrelationFinderSettings::default();
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(defaults.market(), MarketSelection::bybit_btc_usdt());
    assert_eq!(
        (defaults.days(), defaults.sort()),
        (Days::D90, Column::Correlation)
    );
    assert!(defaults.descending());
    assert_eq!(defaults.link(), Some(LinkColor::Blue));
    // The default market picked saves nothing.
    let picked = defaults
        .clone()
        .with_market(Some(MarketSelection::bybit_btc_usdt()));
    assert_eq!(picked, defaults);

    let other = defaults
        .clone()
        .with_linked_market(ether())
        .with_days(Days::D365)
        .sorted_by(Column::Beta)
        .sorted_by(Column::Beta)
        .toggled(Column::Days)
        .with_link(Some(LinkColor::Red));
    let value = saved(&other);
    assert_eq!(value["market"]["marketId"], id("bybit", "ETH"));
    assert_eq!(value["days"], "365");
    assert_eq!(
        (&value["sort"], &value["reversed"]),
        (&json!("beta"), &json!(true))
    );
    assert_eq!(value["columns"], json!(["correlation", "beta"]));
    assert_eq!(value["linkColor"], "red");
    assert_eq!(CorrelationFinderSettings::from(value), other);

    // A column that goes takes the order by it with it, and the last one
    // that can go stays.
    let fewer = other.toggled(Column::Beta);
    assert_eq!(
        (fewer.sort(), fewer.descending()),
        (Column::Correlation, true)
    );
    assert_eq!(fewer.clone().toggled(Column::Correlation), fewer);

    let damaged = json!({
        "market": "BTC", "days": 12, "sort": "volume", "columns": 3, "columnOrder": "beta",
        "linkColor": 7,
    });
    assert_eq!(CorrelationFinderSettings::from(damaged), defaults);
    assert_eq!(CorrelationFinderSettings::from(json!([1])), defaults);
    assert!(
        Days::ALL
            .iter()
            .all(|days| days.id() == days.count().to_string())
    );
}

#[test]
fn a_row_writes_two_decimals_and_a_dash_for_what_is_not_known() {
    let read = |row: &Correlated| {
        Column::ALL
            .iter()
            .map(|column| cell_of(row, *column).0)
            .collect::<Vec<_>>()
    };
    let mut market = Correlated {
        market_id: "new".to_owned(),
        symbol: "NEW/USDT".to_owned(),
        correlation: Some(-0.004),
        beta: Some(1.306),
        samples: Some(90.0),
    };
    assert_eq!(read(&market), ["NEW/USDT", "0.00", "1.31", "90"]);
    (market.correlation, market.beta, market.samples) = (None, None, Some(11.0));
    assert_eq!(read(&market), ["NEW/USDT", NONE, NONE, "11"]);

    let mut list = Correlations {
        rows: vec![market],
        through_ms: Some(1_798_156_800_000.0),
        loaded: Some(150.0),
        of: Some(150.0),
    };
    assert_eq!(summary(&list), "1 market · closes through Dec 25 2026");
    assert_eq!(progress(&list), None);
    list.loaded = Some(40.0);
    assert_eq!(progress(&list).unwrap(), "Loaded 40 of 150 markets");
}

#[test]
fn a_refusal_says_what_is_not_there() {
    let btc = MarketSelection::bybit_btc_usdt();
    let said = |status, code: &str| refused(&ApiError::api(Some(status), code, "no"), &btc);
    assert_eq!(said(404, "HTTP_ERROR").as_deref(), Some(UNAVAILABLE));
    assert_eq!(said(503, "RECORDER_OFF").as_deref(), Some(UNAVAILABLE));
    assert!(
        said(501, "UNSUPPORTED_FEATURE")
            .unwrap()
            .starts_with("Bybit publishes no")
    );
    assert!(
        said(400, "VALIDATION_ERROR")
            .unwrap()
            .ends_with("of Bybit BTC/USDT.")
    );
    // Any other failure is asked again, and says so itself.
    assert_eq!(said(503, "BUSY"), None);
    assert_eq!(refused(&ApiError::network("offline"), &btc), None);
}

/// A Ferris that lists Bybit's markets, and answers what moved with one of
/// them as `figures` says of its catalog id.
fn routes(figures: impl Fn(&str) -> (u16, Value) + Send + Sync + 'static) -> Routes {
    let every = json!({
        "state": "supported", "supportedProducts": ["perp"], "marketScope": "marketSpecific",
    });
    let capabilities = json!({ "exchanges": [
        { "exchange": "bybit", "features": { "fetchMarkets": every, "fetchOhlcv": every } },
    ] });
    vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Handler(Arc::new(move |_: HttpRequest, reply: StubReply| {
                answer(reply, 200, &capabilities);
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            StubRoute::Handler(Arc::new(|request: HttpRequest, reply: StubReply| {
                let body: Value = match &request.body {
                    HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
                    _ => Value::Null,
                };
                let exchange = body["exchange"].as_str().unwrap_or_default();
                let bases = ["BTC", "ETH", "SOL", "NEW"];
                let rows = bases.map(|base| listed(exchange, base));
                answer(reply, 200, &json!(rows));
            })),
        ),
        (
            format!("GET {FERRIS}/v1/correlations*"),
            StubRoute::Handler(Arc::new(move |request: HttpRequest, reply: StubReply| {
                let (_, query) = route_of(&request);
                let (status, body) = figures(member(&query, "market").unwrap_or_default());
                answer(reply, status, &body);
            })),
        ),
    ]
}

/// What moved with bitcoin, and with ether.
fn figures(market: &str) -> (u16, Value) {
    let rows = if market == id("bybit", "ETH") {
        vec![row("SOL", [Some(0.91), Some(1.2), Some(90.0)])]
    } else {
        vec![
            row("ETH", [Some(0.87), Some(1.31), Some(90.0)]),
            row("SOL", [Some(0.62), Some(1.75), Some(90.0)]),
            row("NEW", [None, None, Some(11.0)]),
        ]
    };
    let reply = json!({
        "days": 90, "through": 1_798_156_800_000_u64, "loaded": 150, "of": 150, "rows": rows,
    });
    (200, reply)
}

/// A finder, with buttons that send ether and take the finder's color away.
#[component]
fn Linked() -> impl IntoElement {
    let services = services();
    provide_context(Clock::restore());
    let mut saved = StoredWorkspace::default();
    layout::normalize(&mut saved);
    layout::spawn(&mut saved, WidgetKind::CorrelationFinder);
    let workspace = signal(saved);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    let send = move |color: LinkColor| {
        workspace.update(|state| {
            layout::link_market(state, color, &ether(), None);
        });
    };
    let button = |name: &'static str, color: LinkColor| {
        view()
            .px(px(8.0))
            .role(AccessibilityRole::Button)
            .label(name)
            .on_press(move || send(color))
            .child(text(name))
    };
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .h(px(24.0))
                .flex_none()
                .flex_row()
                .child(button("send to blue", LinkColor::Blue))
                .child(button("send to red", LinkColor::Red)),
        )
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// The markets listed, top to bottom.
fn order(app: &Headless) -> Vec<String> {
    let texts = app.screen().texts();
    let pairs = ["ETH/USDT", "SOL/USDT", "NEW/USDT"];
    texts
        .iter()
        .filter(|text| pairs.contains(&&***text))
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_market_sent_to_its_color_refills_the_table() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Linked>(), routes(figures));
    // The default market is asked about by the id its catalog gives it.
    app.wait_for("0.87").unwrap();
    assert_eq!(order(&app), ["ETH/USDT", "SOL/USDT", "NEW/USDT"]);
    assert!(app.shows("3 markets · closes through Dec 25 2026"));
    let first = |network: &nsh_testing::StubNetwork| {
        let asked = asked(network);
        asked
            .into_iter()
            .filter(|asked| asked.starts_with("/v1/correlations"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        first(&network),
        [
            "/v1/correlations?exchange=bybit&market=%5B%22bybit%22%2C%22perp%22%2Cnull%2C%22%22%2C%22BTCUSDT%22%5D&days=90"
        ]
    );

    // A title orders the rows, the ones with no figure last both ways.
    app.press("label:Sort by Beta").unwrap();
    app.wait_for("Beta ▾").unwrap();
    assert_eq!(order(&app), ["SOL/USDT", "ETH/USDT", "NEW/USDT"]);
    app.press("label:Sort by Beta").unwrap();
    app.wait_for("Beta ▴").unwrap();
    assert_eq!(order(&app), ["ETH/USDT", "SOL/USDT", "NEW/USDT"]);

    // Another color's market is not its own.
    app.press("label:send to red").unwrap();
    app.settle();
    assert!(app.shows("0.87"));
    app.press("label:send to blue").unwrap();
    app.wait_for("0.91").unwrap();
    assert!(!app.shows("0.87") && !app.shows("NEW/USDT"));
    assert!(
        app.screen()
            .matches("label:Change market: Bybit ETH/USDT PERP USDT-M")
            .unwrap()
    );
    assert!(first(&network)[1].contains("ETHUSDT"));
}

#[test]
fn the_settings_pick_the_days_and_hide_columns() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Linked>(), routes(figures));
    app.wait_for("0.87").unwrap();
    app.press("Widget settings").unwrap();
    app.wait_for("id:correlation-finder-settings").unwrap();
    app.press("id:correlation-finder-settings >> label:Beta")
        .unwrap();
    app.wait_for_gone("id:correlation-finder-title-beta", WAIT)
        .unwrap();
    assert!(!app.shows("1.31") && app.shows("0.87"));
    app.press("id:correlation-finder-settings >> label:Period")
        .unwrap();
    app.press("role:option[30D]").unwrap();
    app.wait_until("30 days are asked for", WAIT, |_| {
        asked(&network)
            .iter()
            .any(|asked| asked.ends_with("days=30"))
    })
    .unwrap();
}

#[test]
fn what_ferris_has_so_far_shows_and_the_rest_is_asked_for() {
    let whole = Arc::new(AtomicBool::new(false));
    let loaded = whole.clone();
    let answers = move |market: &str| {
        let (status, mut reply) = figures(market);
        if !loaded.load(Ordering::Relaxed) {
            reply["loaded"] = json!(40);
            reply["rows"].as_array_mut().expect("rows").truncate(1);
        }
        (status, reply)
    };
    let (mut app, _network) = start_manual(nsh_testing::windowed_root::<Linked>(), routes(answers));
    app.wait_for("Loaded 40 of 150 markets").unwrap();
    assert_eq!(order(&app), ["ETH/USDT"]);
    whole.store(true, Ordering::Relaxed);
    app.run_for(Duration::from_secs(10)).unwrap();
    assert_eq!(order(&app), ["ETH/USDT"]);
    app.run_for(Duration::from_secs(6)).unwrap();
    app.wait_for("SOL/USDT").unwrap();
    assert!(!app.shows("Loaded 40 of 150 markets"));
}

#[test]
fn a_server_without_the_figures_is_said_plainly() {
    let (mut app, _network) = start(
        nsh_testing::windowed_root::<Linked>(),
        routes(|_| (404, Value::Null)),
    );
    app.wait_for(UNAVAILABLE).unwrap();
    assert!(!app.shows(EMPTY) && !app.shows("Loading correlations…"));
}

#[test]
fn the_registry_lists_the_finder() {
    let kind = WidgetKind::from_id("correlation-finder").expect("it is registered");
    assert_eq!(kind.title(), "Correlation Finder");
    assert_eq!(kind.category(), Category::Charts);
}
