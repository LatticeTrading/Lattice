//! What the tests of the widgets that show DefiLlama's data share: the
//! routes of a stubbed Ferris ([`routes`], for [`super::ferris_bench`])
//! that answer as the live one does (shapes read off it on 2026-11-21).

use std::sync::Arc;

use nsh_engine::HttpRequest;
use nsh_testing::{StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

use super::ferris_bench::{FERRIS, Routes, answer, member, route_of};

/// A day, in milliseconds.
const DAY_MS: u64 = 86_400_000;
/// The start of the stubbed Hyperliquid's latest day, and its latest
/// reading (later that day, as the live history's last point is).
const LATEST_DAY_MS: u64 = 1_795_219_200_000;
pub(crate) const LATEST_MS: u64 = 1_795_268_687_000;
/// The days of history the stubbed Hyperliquid has, its TVL `days` days
/// before its latest day ([`day_tvl`]), and its latest reading.
pub(crate) const DAYS: u64 = 400;
pub(crate) const LATEST_TVL: f64 = 7_151_116_329.0;

/// The stubbed Hyperliquid's TVL at the start of the day `ago` days
/// before its latest.
pub(crate) fn day_tvl(ago: u64) -> f64 {
    7_000_000_000.0 - ago as f64 * 10_000_000.0
}

/// A row of the stubbed list.
fn row(slug: &str, name: &str, symbol: Value, category: &str, tvl: Value, parent: Value) -> Value {
    json!({
        "slug": slug, "name": name, "symbol": symbol, "category": category,
        "chains": match category {
            "CEX" => json!(["Ethereum", "Bitcoin", "Solana"]),
            "Derivatives" => json!(["Solana"]),
            _ => json!(["Ethereum", "Arbitrum"]),
        },
        "logo": format!("https://icons.llamao.fi/icons/protocols/{slug}"),
        "url": "https://example.com",
        "tvl": tvl,
        "change1h": 0.25, "change1d": -1.5, "change7d": if slug == "lido" { json!(null) } else { json!(4.0) },
        "mcap": if slug == "lido" { json!(1_000_000_000.0) } else { json!(null) },
        "parentSlug": parent,
        "listedAt": 1_668_170_565_000_u64,
    })
}

/// The stubbed list, largest TVL first, the ones with none last.
fn listed() -> Vec<Value> {
    vec![
        row(
            "binance-cex",
            "Binance CEX",
            json!("BNB"),
            "CEX",
            json!(108_117_746_518.9),
            Value::Null,
        ),
        row(
            "lido",
            "Lido",
            json!("LDO"),
            "Liquid Staking",
            json!(20_000_000_000.0),
            Value::Null,
        ),
        row(
            "aave-v3",
            "Aave V3",
            json!("AAVE"),
            "Lending",
            json!(15_500_000_000.0),
            json!("aave"),
        ),
        row(
            "hyperliquid-bridge",
            "Hyperliquid Bridge",
            json!("HYPE"),
            "Bridge",
            json!(5_646_770_916.9),
            json!("hyperliquid"),
        ),
        row(
            "jupiter-perpetual-exchange",
            "Jupiter Perpetual Exchange",
            json!("JUP"),
            "Derivatives",
            json!(567_102_609.6),
            json!("jupiter"),
        ),
        row(
            "trade[xyz]",
            "trade[XYZ]",
            Value::Null,
            "Derivatives",
            json!(950.0),
            Value::Null,
        ),
        row(
            "hyperliquid-perps",
            "Hyperliquid Perps",
            json!("HYPE"),
            "Derivatives",
            Value::Null,
            json!("hyperliquid"),
        ),
    ]
}

/// What the stubbed Ferris lists for `query` (`category`, `chain`, `search`
/// and `limit`, as the live route reads them). Unfiltered, it says DefiLlama
/// lists far more than it sends.
fn list_reply(query: &[(String, String)]) -> Value {
    let of = |name: &str| member(query, name);
    let mut rows = listed();
    if let Some(category) = of("category") {
        rows.retain(|row| row["category"] == category);
    }
    if let Some(chain) = of("chain") {
        rows.retain(|row| {
            let chains = row["chains"].as_array().expect("a row has its chains");
            chains.iter().any(|on| on == chain)
        });
    }
    if let Some(search) = of("search").map(str::to_lowercase) {
        rows.retain(|row| {
            ["slug", "name", "symbol"].iter().any(|member| {
                row[member]
                    .as_str()
                    .is_some_and(|text| text.to_lowercase().contains(&search))
            })
        });
    }
    let total = match (of("category"), of("chain"), of("search")) {
        (None, None, None) => 9_086,
        _ => rows.len(),
    };
    let limit = of("limit")
        .and_then(|limit| limit.parse().ok())
        .unwrap_or(500);
    rows.truncate(limit);
    json!({
        "source": "defillama", "sourceUrl": "https://defillama.com",
        "fetchedAt": LATEST_MS, "stale": false, "total": total, "protocols": rows,
    })
}

/// The stubbed chains, largest TVL first: one with every figure, one whose
/// protocols name it otherwise, and one of which little is known.
fn chains_reply() -> Value {
    json!({
        "source": "defillama", "sourceUrl": "https://defillama.com/chains",
        "fetchedAt": LATEST_MS, "stale": false, "total": 3,
        "chains": [
            { "name": "Solana", "symbol": "SOL", "geckoId": "solana",
              "tvl": 4_071_919_009.3, "dexVolume24h": 1_038_249_716.7,
              "dexVolume30d": 36_026_109_632.0_f64, "appFees24h": 5_100_000.0,
              "chainFees24h": 310_000.0, "stablecoins": 12_700_000_000.0_f64,
              "stablecoinsChange7d": -0.42 },
            { "name": "BSC", "symbol": "BNB", "geckoId": "binancecoin",
              "tvl": 3_618_339_683.0, "dexVolume24h": 2_100_000_000.0,
              "dexVolume30d": 60_000_000_000.0_f64, "appFees24h": 1_500_000.0,
              "chainFees24h": 120_000.0, "stablecoins": 14_120_000_000.0_f64,
              "stablecoinsChange7d": 1.3 },
            { "name": "Anubis", "symbol": null, "geckoId": null, "tvl": 463_000_000.0,
              "dexVolume24h": null, "dexVolume30d": null, "appFees24h": null,
              "chainFees24h": null, "stablecoins": null, "stablecoinsChange7d": null },
        ],
    })
}

/// What the stubbed Ferris says of the protocol `slug`; `None` for one
/// DefiLlama does not list.
fn protocol_reply(slug: &str) -> Option<Value> {
    let (name, category, parent, tvl, chains, extras, history) = match slug {
        "hyperliquid" => {
            let mut history: Vec<Value> = (0..DAYS)
                .rev()
                .map(|ago| json!([LATEST_DAY_MS - ago * DAY_MS, day_tvl(ago)]))
                .collect();
            history.push(json!([LATEST_MS, LATEST_TVL]));
            (
                "Hyperliquid",
                Value::Null,
                true,
                json!(LATEST_TVL),
                json!({ "Arbitrum": 76_910_273.0, "Hyperliquid L1": 7_074_206_055.0 }),
                json!({ "borrowed": 355_967_352.0 }),
                history,
            )
        }
        "binance-cex" => (
            "Binance CEX",
            json!("CEX"),
            false,
            json!(109_473_098_813.0),
            json!({ "Ethereum": 60_000_000_000.0, "Bitcoin": 49_473_098_813.0 }),
            json!({ "OwnTokens": 19_995_827_123.6 }),
            vec![
                json!([LATEST_DAY_MS - DAY_MS, 120_000_000_000.0]),
                json!([LATEST_DAY_MS, 110_000_000_000.0]),
                json!([LATEST_MS, 109_473_098_813.0]),
            ],
        ),
        "variational" => (
            "Variational",
            json!("Derivatives"),
            false,
            Value::Null,
            json!({}),
            json!({}),
            Vec::new(),
        ),
        _ => return None,
    };
    Some(json!({
        "source": "defillama",
        "sourceUrl": format!("https://defillama.com/protocol/{slug}"),
        "fetchedAt": LATEST_MS,
        "stale": false,
        "protocol": {
            "slug": slug, "name": name, "symbol": null, "category": category,
            "chains": [], "description": "A stubbed protocol.", "parentSlug": null,
            "isParent": parent, "mcap": null,
        },
        "tvl": tvl,
        "chainTvls": chains,
        "extraTvls": extras,
        "tvlHistory": history,
    }))
}

/// Answers the stubbed Ferris's DefiLlama routes.
fn stub(request: HttpRequest, reply: StubReply) {
    let (path, query) = route_of(&request);
    let (status, body) = match path.strip_prefix("/v1/defillama/protocol/") {
        _ if path == "/v1/defillama/protocols" => (200, list_reply(&query)),
        _ if path == "/v1/defillama/chains" => (200, chains_reply()),
        Some(slug) => match protocol_reply(slug) {
            Some(body) => (200, body),
            None => (
                404,
                json!({
                    "code": "PROTOCOL_NOT_FOUND",
                    "message": format!("protocol `{slug}` is not listed on DefiLlama"),
                }),
            ),
        },
        None => (
            404,
            json!({ "code": "NOT_FOUND", "message": "no such route" }),
        ),
    };
    answer(reply, status, &body);
}

/// The stubbed Ferris's DefiLlama routes.
pub(crate) fn routes() -> Routes {
    vec![(
        format!("GET {FERRIS}/v1/defillama/*"),
        StubRoute::Handler(Arc::new(stub)),
    )]
}

/// [`routes`] of a Ferris from before it had the chains.
pub(crate) fn routes_without_chains() -> Routes {
    let mut none = StubResponse::default();
    none.status = 404;
    let mut answered = vec![(format!("GET {FERRIS}/v1/defillama/chains*"), none.into())];
    answered.extend(routes());
    answered
}
