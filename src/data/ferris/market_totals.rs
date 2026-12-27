//! Every recorded market added up, through Ferris: open interest, volume and
//! funding by exchange or by coin.
//!
//! - `GET /v1/market-totals?by=exchange` and `?by=coin&limit=2000`
//!   ([`Ferris::market_totals_query`]): every one of them, a row each, with
//!   what they add up to and the exchanges that are silent.
//! - `GET /v1/market-totals?by=coin&marketIds=…`
//!   ([`Ferris::coin_totals_query`]): the coins of up to [`MOST`] markets
//!   named by their catalog ids, a row each. A row says which of those
//!   markets it is of, so `1000PEPE` and `kPEPE` both find PEPE's.
//!
//! Shares, changes, rates and weights are in percent (`6.12` is 6.12%).
//! Ferris works them out once a minute, so a watched request is asked again no
//! sooner ([`REFRESH`]).
//!
//! The reply is read leniently: a member of the wrong type is none, a row
//! without its key is left out, and only a reply without its rows fails.

use std::{rc::Rc, time::Duration};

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
/// The most coins Ferris answers with, which is what is asked for: more than
/// there are, so a search finds every one.
const EVERY_COIN: u32 = 2000;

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

/// An exchange's market, by its catalog id.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub exchange: String,
    pub market_id: String,
}

/// A coin's markets, or an exchange's, added up. Each contract counts once;
/// amounts are in US dollars, shares, changes and rates in percent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Total {
    /// The coin (`PEPE`), or the exchange's id.
    pub key: String,
    pub open_interest: Option<f64>,
    /// Its share of everything recorded.
    pub open_interest_share: Option<f64>,
    /// How the open interest moved over a day, in dollars, so with the
    /// price; none before a day is recorded.
    pub open_interest_24h: Option<f64>,
    pub volume_24h: Option<f64>,
    pub volume_share: Option<f64>,
    /// Its perpetuals' funding a year weighted by open interest.
    pub funding_apr: Option<f64>,
    /// The exchanges behind it, the largest first.
    pub members: Vec<Member>,
    /// How many markets it adds up.
    pub markets: Option<f64>,
    /// The one with the most open interest.
    pub largest: Option<Listed>,
    /// The markets asked about that are of this coin.
    pub market_ids: Vec<String>,
}

impl Total {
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
        let listed = |market: &Value| {
            Some(Listed {
                exchange: string(market, "exchange")?,
                market_id: string(market, "marketId")?,
            })
        };
        Some(Self {
            key: string(row, "key")?,
            open_interest: number(row, "oiUsd"),
            open_interest_share: number(row, "oiShare"),
            open_interest_24h: number(row, "oi24h"),
            volume_24h: number(row, "volume24hUsd"),
            volume_share: number(row, "volumeShare"),
            funding_apr: number(row, "fundingApr"),
            members: list("members").filter_map(member).collect(),
            markets: number(row, "markets"),
            largest: row.get("largest").and_then(listed),
            market_ids: list("marketIds")
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
        })
    }
}

/// Everything recorded, added up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Whole {
    pub open_interest: Option<f64>,
    pub open_interest_24h: Option<f64>,
    pub volume_24h: Option<f64>,
    /// How many exchanges it is of.
    pub exchanges: Option<f64>,
}

/// The totals asked for, as Ferris last added them up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    /// The one with the most open interest first, those with none last.
    pub rows: Vec<Rc<Total>>,
    /// Whether the rows are coins, or exchanges.
    pub coins: bool,
    pub whole: Whole,
    /// The exchanges with no value for some minutes, which are in no total.
    pub silent: Vec<String>,
    /// When the last round was recorded, in Unix milliseconds.
    pub recorded_ms: Option<f64>,
    /// Ferris has recorded nothing for some minutes.
    pub stale: bool,
}

impl Totals {
    /// The totals in `reply`; an error when it holds no rows.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply has no rows"))?;
        let mut rows: Vec<Rc<Total>> = rows.iter().filter_map(Total::read).map(Rc::new).collect();
        let size = |row: &Total| row.open_interest.unwrap_or(f64::NEG_INFINITY);
        rows.sort_by(|a, b| size(b).total_cmp(&size(a)));
        let whole = reply.get("total").unwrap_or(&Value::Null);
        let silent = reply.get("silent").and_then(Value::as_array);
        Ok(Self {
            rows,
            coins: reply.get("by").and_then(Value::as_str) == Some("coin"),
            whole: Whole {
                open_interest: number(whole, "oiUsd"),
                open_interest_24h: number(whole, "oi24h"),
                volume_24h: number(whole, "volume24hUsd"),
                exchanges: number(whole, "exchanges"),
            },
            silent: silent
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
            recorded_ms: number(reply, "recordedAt"),
            stale: stale(reply),
        })
    }

    /// The coin of the market with the catalog id `market`, when it was
    /// asked about.
    pub fn of(&self, market: &str) -> Option<&Total> {
        let mut rows = self.rows.iter();
        rows.find(|row| row.market_ids.iter().any(|id| id == market))
            .map(Rc::as_ref)
    }
}

impl Ferris {
    /// Every coin (`coins`), or every exchange, added up: one request shared
    /// by everything showing it.
    pub fn market_totals_query(&self, coins: bool) -> QuerySpec<Totals> {
        let path = if coins {
            format!("/v1/market-totals?by=coin&limit={EVERY_COIN}")
        } else {
            "/v1/market-totals?by=exchange".to_owned()
        };
        self.get_query(format!("ferris:{path}"), Ok(path), Totals::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: "Market totals".to_owned(),
                detail: if coins { "By coin" } else { "By exchange" }.to_owned(),
            })
    }

    /// The coins of `markets`, at most [`MOST`] catalog ids: one request
    /// shared by everything asking for the same ones.
    pub fn coin_totals_query(&self, markets: &[String]) -> QuerySpec<Totals> {
        let ids = Value::from(markets).to_string();
        let path = format!("/v1/market-totals?by=coin&marketIds={}", encoded(&ids));
        self.get_query(
            format!("ferris:market-totals:coin:{ids}"),
            Ok(path),
            Totals::read,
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
        let totals = Totals::read(&json!({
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
        assert_eq!((pepe.key.as_str(), pepe.funding_apr), ("PEPE", Some(6.12)));
        assert_eq!(totals.of(HYPERLIQUID), Some(pepe));
        let members: Vec<&str> = pepe.members.iter().map(|m| m.exchange.as_str()).collect();
        assert_eq!(members, ["binance", "hyperliquid"]);
        assert_eq!(totals.of("BTC").unwrap().funding_apr, None);
        assert_eq!(totals.of("nameless"), None);
        assert!(Totals::read(&json!({ "by": "coin" })).is_err());
    }

    #[test]
    fn totals_are_by_open_interest_with_what_has_none_last() {
        let totals = Totals::read(&json!({
            "recordedAt": 1_798_340_820_000_u64, "stale": true, "by": "exchange",
            "total": { "oiUsd": 3.0, "oi24h": 1.9, "volume24hUsd": 9.0, "exchanges": 13 },
            "silent": ["txflow", 7],
            "rows": [
                { "key": "nado", "oiUsd": null },
                { "key": "bybit", "oiUsd": 1.0, "oiShare": 33.3, "oi24h": null, "markets": 640,
                  "largest": { "exchange": "bybit", "marketId": "BTC" } },
                { "key": "binance", "oiUsd": 2.0, "largest": { "exchange": "binance" } },
            ],
        }))
        .unwrap();
        let keys: Vec<&str> = totals.rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["binance", "bybit", "nado"]);
        let bybit = &totals.rows[1];
        assert_eq!(
            (bybit.open_interest_share, bybit.open_interest_24h),
            (Some(33.3), None)
        );
        assert_eq!(bybit.largest.as_ref().unwrap().market_id, "BTC");
        assert_eq!(totals.rows[0].largest, None);
        assert_eq!(
            (totals.silent.as_slice(), totals.stale),
            (&["txflow".to_owned()][..], true)
        );
        assert_eq!(totals.whole.exchanges, Some(13.0));
        assert!(!totals.coins);
    }
}
