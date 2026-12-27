//! The DEX Pools' tests: what its settings save, how a gap is worked out and
//! written, and the widget over a stubbed Ferris.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};
use nsh_engine::{HttpBody, HttpRequest};
use nsh_testing::{Headless, StubReply, StubRoute, WAIT};
use serde_json::{Value, json};

use super::{
    session::{Reference, UNAVAILABLE, gap_text, price_of, waiting},
    settings::{Column, DexPoolsSettings, Least},
    view::summary,
};
use crate::{
    data::ferris::{Candle, MarketSelection, dex_pools::DexPools},
    link::LinkColor,
    shell::clock::ClockPrefs,
    widgets::{
        WidgetKind,
        common::{
            ferris_bench::{
                FERRIS, Routes, answer, asked, member, route_of, start, start_manual, workspace_of,
            },
            table::TableSettings,
        },
    },
};

/// A catalog id, which is an array written as text.
fn id(base: &str) -> String {
    format!("[\"bybit\",\"perp\",null,\"\",\"{base}USDT\"]")
}

fn listed(base: &str) -> Value {
    json!({
        "exchange": "bybit", "symbol": format!("{base}/USDT"), "base": base, "quote": "USDT",
        "type": "perp", "active": true, "category": "linear", "settle": "USDT",
        "marketId": id(base), "info": { "exchangeSymbol": format!("{base}USDT") },
    })
}

fn market(base: &str) -> MarketSelection {
    MarketSelection::from_catalog(&listed(base), "bybit").expect("it is a market")
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    let saved = |settings: &DexPoolsSettings| serde_json::to_value(settings).unwrap();
    let defaults = DexPoolsSettings::from(json!({}));
    assert_eq!(saved(&defaults), json!({}));
    assert_eq!(defaults.market(), MarketSelection::bybit_btc_usdt());
    assert_eq!(defaults.least().dollars(), 100_000);
    assert_eq!(
        (defaults.sort(), defaults.descending()),
        (Column::Liquidity, true)
    );
    assert_eq!(defaults.link(), Some(LinkColor::DEFAULT));

    let chosen = json!({ "minLiquidity": 1_000_000, "sort": "gap", "linkColor": "" });
    let read = DexPoolsSettings::from(chosen.clone());
    assert_eq!(saved(&read), chosen);
    let sent = read.with_linked_market(market("HYPE"));
    assert_eq!(sent.market().base, "HYPE");
    assert_eq!(DexPoolsSettings::from(saved(&sent)), sent);

    let odd = json!({ "market": "HYPE", "minLiquidity": 5, "sort": "fee", "linkColor": 7 });
    assert_eq!(saved(&DexPoolsSettings::from(odd)), json!({}));
    assert_eq!(Least::Million.dollars(), 1_000_000);
}

#[test]
fn a_gap_is_of_one_coin_and_none_without_a_price() {
    let gap = |pool, market, multiplier| {
        let gap = Reference::Price(market).gap(Some(pool), Some(multiplier));
        gap_text(gap.unwrap())
    };
    assert_eq!(gap(101.0, 100.0, 1.0), "+100 bps");
    assert_eq!(gap(99.97, 100.0, 1.0), "-3.0 bps");
    assert_eq!(gap(100.0, 100.0, 1.0), "0.0 bps");
    assert_eq!(gap(99.9999, 100.0, 1.0), "0.0 bps");
    assert_eq!(gap(300.0, 100.0, 1.0), "+20,000 bps");
    // One of the market's is a thousand of the pool's.
    assert_eq!(gap(0.0101, 10.0, 1_000.0), "+100 bps");

    assert_eq!(Reference::Unpriced.gap(Some(1.0), Some(1.0)), None);
    assert_eq!(Reference::Foreign.gap(Some(1.0), Some(1.0)), None);
    assert_eq!(Reference::Price(1.0).gap(None, Some(1.0)), None);
    // How many coins one is may not be known, which is not one.
    assert_eq!(Reference::Price(1.0).gap(Some(1.0), None), None);
}

#[test]
fn a_price_is_the_markets_for_two_hours() {
    let bar = Candle {
        time: 0.0,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 100.0,
        volume: None,
    };
    assert_eq!(price_of(&[bar], 7_199.0), Some(100.0));
    assert_eq!(price_of(&[bar], 7_200.0), None);
    assert_eq!(price_of(&[], 0.0), None);
}

#[test]
fn the_strip_names_the_market_and_never_a_total() {
    let list = DexPools::read(&json!({ "pools": [], "fetchedAt": 1_798_344_000_000_u64 })).unwrap();
    let says = |reference| summary(&list, &market("HYPE"), reference, ClockPrefs::default());
    assert_eq!(
        says(Reference::Price(69.1)),
        "Top pools of HYPE · gap to Bybit HYPE/USDT at 69.100 · as of Dec 27 04:00"
    );
    assert!(says(Reference::Foreign).contains("Bybit HYPE/USDT is not priced in dollars"));
    assert!(says(Reference::Unpriced).contains("Bybit HYPE/USDT has no price now"));
    assert_eq!(waiting(0), None);
    assert_eq!(waiting(1).unwrap(), "Loading 1 more chain…");
    assert_eq!(waiting(2).unwrap(), "Loading 2 more chains…");
}

fn pool(pair: &str, price: Value, liquidity: f64) -> Value {
    json!({
        "chain": "hyperevm", "address": "0x01", "dex": "project-x", "pair": pair,
        "feePercent": 0.05, "priceUsd": price, "liquidityUsd": liquidity,
        "volume24h": 11_673_493.5, "createdAt": 1_767_000_000_000_u64,
        "url": "https://www.geckoterminal.com/hyperevm/pools/0x01",
    })
}

fn pools(pending: &[&str], pools: &[Value]) -> Value {
    json!({
        "source": "geckoterminal", "sourceUrl": "https://www.geckoterminal.com",
        "fetchedAt": 1_798_344_000_000_u64, "stale": false, "symbol": "HYPE",
        "geckoId": "hyperliquid", "multiplier": 1, "chainsPending": pending, "pools": pools,
    })
}

/// A Ferris that lists HYPE on Bybit, whose price is 100, and answers its
/// pools as `reply` says.
fn routes(reply: impl Fn() -> (u16, Value) + Send + Sync + 'static) -> Routes {
    let every = json!({
        "state": "supported", "supportedProducts": ["perp"], "marketScope": "marketSpecific",
    });
    let capabilities = json!({ "exchanges": [
        { "exchange": "bybit", "features": { "fetchMarkets": every, "fetchOhlcv": every } },
    ] });
    let handler = |handle: Box<dyn Fn(HttpRequest, StubReply) + Send + Sync>| {
        StubRoute::Handler(Arc::new(handle))
    };
    vec![
        (
            format!("GET {FERRIS}/v1/capabilities"),
            handler(Box::new(move |_, to| answer(to, 200, &capabilities))),
        ),
        (
            format!("POST {FERRIS}/v1/fetchMarkets"),
            handler(Box::new(|_, to| {
                answer(to, 200, &json!([listed("BTC"), listed("HYPE")]));
            })),
        ),
        (
            format!("POST {FERRIS}/v1/fetchOHLCV"),
            handler(Box::new(|request, to| {
                assert!(matches!(request.body, HttpBody::Bytes(_)));
                let hour = (unix_ms() / 3_600_000.0).floor() * 3_600_000.0;
                let bar = |ago: f64| json!([hour - ago * 3_600_000.0, 90, 110, 80, 100, 5]);
                answer(to, 200, &json!([bar(1.0), bar(0.0)]));
            })),
        ),
        (
            format!("GET {FERRIS}/v1/dex/pools/*"),
            handler(Box::new(move |_, to| {
                let (status, body) = reply();
                answer(to, status, &body);
            })),
        ),
    ]
}

#[component]
fn Hype() -> impl IntoElement {
    let hype = serde_json::to_value(market("HYPE")).unwrap();
    workspace_of(WidgetKind::DexPools, Some(json!({ "market": hype })))
}

/// The pairs shown, top to bottom.
fn pairs(app: &Headless) -> Vec<String> {
    let mut shown: Vec<(f32, String)> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter_map(|node| {
            let text = node.text.as_ref()?.text.text.to_string();
            let pair = text.split('\u{2002}').next()?.to_owned();
            pair.starts_with("WHYPE/")
                .then_some((node.bounds.origin.y.0, pair))
        })
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.dedup_by(|a, b| a.1 == b.1);
    shown.into_iter().map(|(_, pair)| pair).collect()
}

#[test]
fn a_pool_at_101_is_100_bps_over_a_market_at_100() {
    let rows = [
        pool("WHYPE/USDT", Value::Null, 9e5),
        pool("WHYPE/USDC", json!(101), 13_771_252.7),
        pool("WHYPE/UBTC", json!(99), 2e6),
    ];
    let (mut app, network) = start(
        nsh_testing::windowed_root::<Hype>(),
        routes(move || (200, pools(&[], &rows))),
    );
    app.wait_for("+100 bps").unwrap();
    for shown in [
        "-100 bps",
        "$13.77M",
        "project-x",
        "—",
        "WHYPE/USDC\u{2002}0.05%",
    ] {
        assert!(app.shows(shown), "{shown}");
    }
    // The coin is asked for by its market's whole id, the most liquid first.
    let asked = asked(&network);
    let route = asked.iter().find(|route| route.contains("/dex/")).unwrap();
    let url = format!("{FERRIS}{route}");
    let (path, query) = route_of(&HttpRequest::get(&url));
    assert_eq!(path, "/v1/dex/pools/HYPE");
    assert_eq!(member(&query, "marketId"), Some(id("HYPE").as_str()));
    assert_eq!(member(&query, "minLiquidity"), Some("100000"));
    assert_eq!(pairs(&app), ["WHYPE/USDC", "WHYPE/UBTC", "WHYPE/USDT"]);

    // Ordered by the gap, a pool with none is last either way.
    app.press("label:Sort by Gap").unwrap();
    app.press("label:Sort by Gap").unwrap();
    app.wait_for("Gap ▴").unwrap();
    assert_eq!(pairs(&app), ["WHYPE/UBTC", "WHYPE/USDC", "WHYPE/USDT"]);
}

#[test]
fn chains_on_their_way_are_said_and_asked_for_again() {
    let asked = Arc::new(AtomicUsize::new(0));
    let reply = {
        let asked = asked.clone();
        move || {
            let row = [pool("WHYPE/USDC", json!(101), 1e6)];
            match asked.fetch_add(1, Ordering::SeqCst) {
                0 => (200, pools(&["base", "solana"], &row)),
                _ => (200, pools(&[], &row)),
            }
        }
    };
    let (mut app, _) = start_manual(nsh_testing::windowed_root::<Hype>(), routes(reply));
    app.wait_for("Loading 2 more chains…").unwrap();
    assert!(app.shows("$1.000M"));
    app.run_for(Duration::from_secs(11)).unwrap();
    app.wait_for_gone("Loading 2 more chains…", WAIT).unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

#[test]
fn a_coin_without_pools_and_a_server_without_them_are_said_apart() {
    let root = nsh_testing::windowed_root::<Hype>;
    let unmapped = json!({ "code": "TOKEN_NOT_MAPPED", "message": "unknown symbol" });
    let (mut app, _) = start(root(), routes(move || (404, unmapped.clone())));
    app.wait_for("No pools mapped for HYPE.").unwrap();
    assert!(!app.shows(UNAVAILABLE));

    let missing = json!({ "detail": "Not Found" });
    let (mut app, _) = start(root(), routes(move || (404, missing.clone())));
    app.wait_for(UNAVAILABLE).unwrap();

    let (mut app, _) = start(root(), routes(|| (200, pools(&[], &[]))));
    app.wait_for("No pool holds that much.").unwrap();
}
