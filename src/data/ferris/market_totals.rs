//! Every recorded market added up, through Ferris: what a coin's perpetuals
//! pay in funding on all exchanges together, weighted by open interest.
//!
//! - `GET /v1/market-totals?by=coin&marketIds=…`
//!   ([`Ferris::coin_totals_query`]): the coins of up to [`MOST`] markets
//!   named by their catalog ids, a row each. A row says which of those
//!   markets it is of, so `1000PEPE` and `kPEPE` both find PEPE's. Rates and
//!   weights are in percent (`6.12` is 6.12% a year). Ferris works it out
//!   once a minute, so a watched request is asked again no sooner
//!   ([`REFRESH`]).
//!
//! The reply is read leniently: a member of the wrong type is none, a coin
//! without its name is left out, and only a reply without its rows fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Ferris,
    reply::{encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often watched totals are asked again.
pub const REFRESH: Duration = Duration::from_secs(60);
/// The most markets one request may name.
pub const MOST: usize = 100;

/// An exchange's part in a coin's funding.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// The exchange's id.
    pub exchange: String,
    /// Its share of the coin's open interest, and what it pays a year, both
    /// in percent.
    pub weight: f64,
    pub apr: f64,
}

/// A coin's markets added up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoinTotal {
    /// The coin (`PEPE`).
    pub coin: String,
    /// Its perpetuals' funding a year weighted by open interest, in percent.
    pub funding_apr: Option<f64>,
    /// The exchanges behind it, the largest first.
    pub members: Vec<Member>,
    /// The markets asked about that are of this coin.
    pub market_ids: Vec<String>,
}

impl CoinTotal {
    fn read(row: &Value) -> Option<Self> {
        let list = |name: &str| {
            row.get(name)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        let member = |member: &Value| {
            Some(Member {
                exchange: member.get(0)?.as_str()?.to_owned(),
                weight: member.get(1)?.as_f64()?,
                apr: member.get(2)?.as_f64()?,
            })
        };
        Some(Self {
            coin: string(row, "key")?,
            funding_apr: number(row, "fundingApr"),
            members: list("members").filter_map(member).collect(),
            market_ids: list("marketIds")
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
        })
    }
}

/// The coins asked about, as Ferris last added them up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoinTotals {
    pub coins: Vec<CoinTotal>,
    /// Ferris has recorded nothing for some minutes.
    pub stale: bool,
}

impl CoinTotals {
    /// The totals in `reply`; an error when it holds no rows.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply has no rows"))?;
        Ok(Self {
            coins: rows.iter().filter_map(CoinTotal::read).collect(),
            stale: stale(reply),
        })
    }

    /// The coin of the market with the catalog id `market`.
    pub fn of(&self, market: &str) -> Option<&CoinTotal> {
        let mut coins = self.coins.iter();
        coins.find(|coin| coin.market_ids.iter().any(|id| id == market))
    }
}

impl Ferris {
    /// The coins of `markets`, at most [`MOST`] catalog ids: one request
    /// shared by everything asking for the same ones.
    pub fn coin_totals_query(&self, markets: &[String]) -> QuerySpec<CoinTotals> {
        let ids = Value::from(markets).to_string();
        let path = format!("/v1/market-totals?by=coin&marketIds={}", encoded(&ids));
        self.get_query(
            format!("ferris:market-totals:coin:{ids}"),
            Ok(path),
            CoinTotals::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: "Coin funding".to_owned(),
            detail: format!("Weighted by open interest, for {} markets", markets.len()),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_coin_is_found_by_each_of_its_markets() {
        const BYBIT: &str = "[\"bybit\",\"perp\",\"linear\",null,\"1000PEPEUSDT\"]";
        const HYPERLIQUID: &str = "[\"hyperliquid\",\"perp\",null,\"\",\"kPEPE\"]";
        let totals = CoinTotals::read(&json!({
            "source": "ferris", "recordedAt": 1_798_340_820_000_u64, "stale": false, "by": "coin",
            "rows": [
                { "key": "BTC", "fundingApr": null, "members": [], "marketIds": ["BTC"] },
                { "key": "PEPE", "fundingApr": 6.12,
                  "members": [["binance", 41.2, 7.3], ["bybit", null, 6.6], ["hyperliquid", 13.1, 2.1]],
                  "marketIds": [BYBIT, HYPERLIQUID] },
                { "fundingApr": 1, "marketIds": ["nameless"] },
            ],
        }))
        .unwrap();
        let pepe = totals.of(BYBIT).unwrap();
        assert_eq!((pepe.coin.as_str(), pepe.funding_apr), ("PEPE", Some(6.12)));
        assert_eq!(totals.of(HYPERLIQUID), Some(pepe));
        let members: Vec<&str> = pepe.members.iter().map(|m| m.exchange.as_str()).collect();
        assert_eq!(members, ["binance", "hyperliquid"]);
        assert_eq!(totals.of("BTC").unwrap().funding_apr, None);
        assert_eq!(totals.of("nameless"), None);
        assert!(CoinTotals::read(&json!({ "by": "coin" })).is_err());
    }
}
