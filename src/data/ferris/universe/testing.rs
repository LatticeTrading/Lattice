//! What the tests of the statistics' readers share: made-up scopes and
//! snapshots, for a [`Universe`](super::Universe) of them.

use std::rc::Rc;

use serde_json::{Value, json};

use super::super::{
    Capabilities, MarketStatsScope, Product, StatsFieldName, StatsSnapshot, stats_scopes,
};

/// When the made-up fields were received (Unix milliseconds).
pub(crate) const RECEIVED: f64 = 1_700_000_000_000.0;
/// How long they stay fresh.
pub(crate) const STALE_AFTER: f64 = 60_000.0;
/// How long the open interest of a [`swept`] scope does.
pub(crate) const SWEPT_STALE_AFTER: f64 = 660_000.0;

/// The capabilities of `exchange` alone, which serves every field of its
/// perpetuals and futures, polled every five seconds.
pub(crate) fn capabilities(exchange: &str) -> Value {
    let fields: serde_json::Map<String, Value> = StatsFieldName::ALL
        .into_iter()
        .map(|field| (field.as_str().to_owned(), json!({ "state": "supported" })))
        .collect();
    json!({ "exchanges": [{
        "exchange": exchange,
        "features": {},
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": exchange, "params": {} },
            "fields": { "perp": fields, "future": fields },
            "pollIntervalMs": 5000,
            "staleAfterMs": STALE_AFTER as u64,
        },
    }] })
}

/// The scope with the partition id `id` (`bybit:linear-perp`), its exchange
/// serving every field.
pub(crate) fn scope(id: &str) -> Rc<MarketStatsScope> {
    scope_in(capabilities(exchange_of(id)), id)
}

/// As [`scope`], of an exchange whose open interest Ferris reads market by
/// market, and which has options too.
pub(crate) fn swept(id: &str) -> Rc<MarketStatsScope> {
    let mut document = capabilities(exchange_of(id));
    let stats = &mut document["exchanges"][0]["marketStats"];
    stats["fieldStaleAfterMs"] = json!({ "openInterest": SWEPT_STALE_AFTER as u64 });
    stats["fields"]["option"] = stats["fields"]["perp"].clone();
    scope_in(document, id)
}

fn exchange_of(id: &str) -> &str {
    id.split(':').next().unwrap_or_default()
}

fn scope_in(document: Value, id: &str) -> Rc<MarketStatsScope> {
    let capabilities: Capabilities = serde_json::from_value(document).expect("the capabilities");
    stats_scopes(
        &capabilities,
        &[Product::Perp, Product::Future, Product::Option],
        &StatsFieldName::ALL,
    )
    .into_iter()
    .find(|scope| scope.partition.id == id)
    .map(Rc::new)
    .unwrap_or_else(|| panic!("no scope {id}"))
}

/// An active perpetual of `exchange`, settled in its quote asset, with the
/// catalog id `BASE-QUOTE` and no field.
pub(crate) fn perp(exchange: &str, base: &str, quote: &str) -> Value {
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "settle": quote,
        "marketId": format!("{base}-{quote}"),
        "type": "perp",
        "active": true,
        "fields": {},
    })
}

/// `market` with its field `name` holding `value`, received at `received`.
pub(crate) fn with(mut market: Value, name: &str, value: Value, received: f64) -> Value {
    market["fields"][name] = json!({
        "state": "available", "value": value, "receivedTimestamp": received,
    });
    market
}

/// `market` with the price `amount` as its field `name`.
pub(crate) fn priced(market: Value, name: &str, amount: &str, received: f64) -> Value {
    let price = json!({
        "amount": amount, "baseAsset": market["base"], "quoteAsset": market["quote"],
    });
    with(market, name, price, received)
}

/// A perpetual with a mark price and a 24h quote volume, both fresh at
/// [`RECEIVED`].
pub(crate) fn traded(exchange: &str, base: &str, quote: &str, mark: &str, volume: f64) -> Value {
    let market = priced(perp(exchange, base, quote), "markPrice", mark, RECEIVED);
    with(
        market,
        "volume24h",
        json!({ "quoteVolume": volume }),
        RECEIVED,
    )
}

/// A whole snapshot of `markets`.
pub(crate) fn snapshot(markets: Vec<Value>) -> Rc<StatsSnapshot> {
    Rc::new(serde_json::from_value(reply(markets)).expect("the snapshot"))
}

/// The reply a whole snapshot of `markets` is read from.
pub(crate) fn reply(markets: Vec<Value>) -> Value {
    json!({
        "timestamp": RECEIVED,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}
