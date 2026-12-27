//! A coin's largest pools on decentralized exchanges, as GeckoTerminal
//! reports them, through Ferris (`GET /v1/dex/pools/{symbol}`).
//!
//! Ferris finds the coin's contracts and asks for the pools of at most five
//! chains, one after another: a reply may come before all of them are in, and
//! names the chains still waited for ([`DexPools::pending`]). It keeps a
//! chain's pools for five minutes, so a watched list is asked again as often.
//!
//! A reply is read leniently: a pool without its pair is left out, a figure
//! that is missing is none, and only a reply without its list fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris,
    reply::{Site, encoded, number, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject, Watch};

/// How often a watched list is asked again, and how soon after a failure.
pub const REFRESH: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(60);
/// How long after a reply with chains still to come it is asked again.
pub const ASK_AGAIN: Duration = Duration::from_secs(10);
/// The site the pools are credited to.
pub const SOURCE_URL: &str = "https://www.geckoterminal.com";
const SITE: Site = Site {
    within: SOURCE_URL,
    home: SOURCE_URL,
};

/// The pools asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolsOf {
    /// The coin, as its market calls it (`HYPE`, `kPEPE`).
    pub symbol: String,
    /// The catalog id of the market, which says which coin of that name is
    /// meant, and that a stock is none.
    pub market_id: String,
    /// The least a pool holds, in US dollars.
    pub least: u32,
}

impl PoolsOf {
    fn path(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("marketId", &self.market_id);
        query.append_pair("minLiquidity", &self.least.to_string());
        let symbol = encoded(&self.symbol);
        format!("/v1/dex/pools/{symbol}?{}", query.finish())
    }

    /// What tells the request apart among Ferris's.
    pub fn key(&self) -> String {
        format!("ferris:{}", self.path())
    }
}

/// A pool of the coin and another.
#[derive(Clone, Debug, PartialEq)]
pub struct Pool {
    /// The two (`WHYPE/USDC`).
    pub pair: String,
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub address: Option<String>,
    /// What a trade in it pays, in percent.
    pub fee: Option<f64>,
    /// What one coin costs in it, in US dollars.
    pub price: Option<f64>,
    /// What both of its sides are worth, in US dollars.
    pub liquidity: Option<f64>,
    /// What traded in it over 24 hours, in US dollars.
    pub volume: Option<f64>,
    /// When it was made, in Unix milliseconds.
    pub created_ms: Option<f64>,
    /// Its page on GeckoTerminal.
    pub url: Option<String>,
}

impl Pool {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            pair: string(value, "pair")?,
            chain: string(value, "chain"),
            dex: string(value, "dex"),
            address: string(value, "address"),
            fee: number(value, "feePercent"),
            price: number(value, "priceUsd").filter(|price| *price > 0.0),
            liquidity: number(value, "liquidityUsd"),
            volume: number(value, "volume24h"),
            created_ms: number(value, "createdAt"),
            url: string(value, "url").filter(|page| SITE.page(page).is_some()),
        })
    }
}

/// A coin's largest pools.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DexPools {
    /// The one with the most in it first.
    pub pools: Vec<Pool>,
    /// The chains whose pools are still on their way.
    pub pending: Vec<String>,
    /// How many of the pools' coins one of the market's is: `1000PEPE` is a
    /// thousand PEPE.
    pub multiplier: Option<f64>,
    pub credit: Credit,
}

impl DexPools {
    /// The pools in `reply`; an error when it lists none at all.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let pools = reply
            .get("pools")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no pools"))?;
        let mut pools: Vec<Pool> = pools.iter().filter_map(Pool::read).collect();
        // They come a chain after another.
        let holds = |pool: &Pool| pool.liquidity.unwrap_or(f64::NEG_INFINITY);
        pools.sort_by(|a, b| holds(b).total_cmp(&holds(a)));
        let pending = reply.get("chainsPending").and_then(Value::as_array);
        Ok(Self {
            pools,
            pending: pending
                .into_iter()
                .flatten()
                .filter_map(|chain| Some(chain.as_str()?.to_owned()))
                .collect(),
            multiplier: number(reply, "multiplier").filter(|multiplier| *multiplier > 0.0),
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// Whether `error` says that no coin's contracts are known by the symbol
/// asked about.
pub fn is_unmapped(error: &ApiError) -> bool {
    error.code == "TOKEN_NOT_MAPPED"
}

impl Ferris {
    /// Watches the pools `of` asks for: one request shared by everything
    /// showing the same.
    pub fn watch_dex_pools(&self, of: &PoolsOf) -> Watch<DexPools> {
        let query: QuerySpec<DexPools> = self
            .get_query(of.key(), Ok(of.path()), DexPools::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .subject(Subject {
                exchange: "ferris".to_owned(),
                name: "DEX pools".to_owned(),
                detail: of.symbol.clone(),
            });
        self.queries.watch(query)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_request_names_the_market_by_its_whole_id() {
        let of = PoolsOf {
            symbol: "HYPE".to_owned(),
            market_id: r#"["bybit","perp"]"#.to_owned(),
            least: 100_000,
        };
        assert_eq!(
            of.path(),
            "/v1/dex/pools/HYPE?marketId=%5B%22bybit%22%2C%22perp%22%5D&minLiquidity=100000"
        );
    }

    #[test]
    fn a_reply_reads_leniently_and_opens_no_page_of_another_site() {
        // The contract's example, with a pool that says little and one that
        // is none.
        let reply = json!({
            "source": "geckoterminal", "sourceUrl": "https://www.geckoterminal.com",
            "fetchedAt": 1_798_344_000_000_u64, "stale": false, "symbol": "HYPE",
            "geckoId": "hyperliquid", "multiplier": 1, "chainsPending": ["base", "solana"],
            "pools": [
                { "chain": "hyperevm", "address": "0x00", "dex": "project-x",
                  "pair": "WHYPE/USDC", "feePercent": 0.05, "priceUsd": 69.39,
                  "liquidityUsd": 13_771_252.7, "volume24h": 11_673_493.5,
                  "createdAt": 1_767_000_000_000_u64,
                  "url": "https://www.geckoterminal.com/hyperevm/pools/0x00" },
                { "pair": "WHYPE/USDT", "feePercent": null, "priceUsd": 0, "volume24h": "12",
                  "url": "https://evil.example/pools/0x00" },
                { "chain": "base" },
            ],
        });
        let list = DexPools::read(&reply).unwrap();
        assert_eq!((list.pools.len(), list.pending.len()), (2, 2));
        assert_eq!(list.multiplier, Some(1.0));
        let [first, second] = &list.pools[..] else {
            unreachable!()
        };
        assert_eq!((first.fee, first.price), (Some(0.05), Some(69.39)));
        assert!(first.url.is_some());
        assert_eq!((second.fee, second.price), (None, None));
        assert_eq!((second.liquidity, second.volume), (None, None));
        assert_eq!(second.url, None);
        assert!(DexPools::read(&json!({ "symbol": "HYPE" })).is_err());
    }
}
