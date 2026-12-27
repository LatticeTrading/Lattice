//! Hyperliquid's TWAP orders in progress, everybody's, through Ferris
//! (`GET /v1/hyperliquid/twaps`), which puts them together from the public
//! trades: a TWAP is known once one of its slices has traded.
//!
//! A reply is Ferris's own memory, so a watched list is asked again every
//! fifteen seconds ([`REFRESH`]). It is read leniently: an order without its
//! market, its side, its wallet or its times is left out, and a figure that
//! is missing is none. How much of one is filled is missing until Ferris has
//! read its slices, which is not nothing filled.

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris, Side,
    rankings::{SOURCE_URL, VENUE},
    reply::{Site, number, string},
};
use crate::data::{
    net::{ApiError, QuerySpec, Subject, Watch},
    portfolio::evm_address,
};

/// How often a watched list is asked again.
pub const REFRESH: Duration = Duration::from_secs(15);
/// The most orders asked for, the most Ferris sends.
pub const LIMIT: usize = 500;
const SITE: Site = Site {
    within: SOURCE_URL,
    home: SOURCE_URL,
};

/// A TWAP order in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct Twap {
    pub id: String,
    pub address: String,
    /// What Hyperliquid calls its market (`ZEC`, `xyz:SILVER`, `@107`).
    pub coin: String,
    pub side: Side,
    /// How much it trades in all, and has traded, in the coin.
    pub size: Option<f64>,
    pub filled: Option<f64>,
    /// What the slices traded at, on average.
    pub average: Option<f64>,
    /// What [`Self::size`] is worth at the last price, in US dollars.
    pub notional: Option<f64>,
    pub reduce_only: bool,
    /// Its slices differ in size.
    pub randomize: bool,
    /// When it began and when it ends, in Unix milliseconds.
    pub started_ms: f64,
    pub ends_ms: f64,
}

impl Twap {
    fn read(value: &Value) -> Option<Self> {
        let id = match value.get("id")? {
            Value::Number(id) => id.to_string(),
            Value::String(id) => id.clone(),
            _ => return None,
        };
        let flag = |name: &str| value.get(name).and_then(Value::as_bool) == Some(true);
        Some(Self {
            id,
            address: evm_address(&string(value, "address")?)?,
            coin: string(value, "coin")?,
            side: match string(value, "side")?.as_str() {
                "buy" => Side::Buy,
                "sell" => Side::Sell,
                _ => return None,
            },
            size: number(value, "size").filter(|size| *size > 0.0),
            filled: number(value, "filledSize"),
            average: number(value, "averagePrice"),
            notional: number(value, "notional"),
            reduce_only: flag("reduceOnly"),
            randomize: flag("randomize"),
            started_ms: number(value, "startedAt")?,
            ends_ms: number(value, "endsAt")?,
        })
    }

    /// How much of it is filled, as a fraction.
    pub fn share(&self) -> Option<f64> {
        Some((self.filled? / self.size?).clamp(0.0, 1.0))
    }

    /// What is left of it to trade, in US dollars at the last price.
    pub fn left(&self) -> Option<f64> {
        Some(self.notional? * (1.0 - self.share()?))
    }

    /// How much of its time is gone at `at_ms`, as a fraction; none for an
    /// order that lasts no time.
    pub fn elapsed(&self, at_ms: f64) -> Option<f64> {
        let lasts = self.ends_ms - self.started_ms;
        (lasts > 0.0).then(|| ((at_ms - self.started_ms) / lasts).clamp(0.0, 1.0))
    }
}

/// The TWAPs in progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Twaps {
    pub twaps: Vec<Twap>,
    /// Since when Ferris has read the trades without a break, in Unix
    /// milliseconds: one that has not traded since is not known.
    pub watching_since_ms: Option<f64>,
    pub credit: Credit,
}

impl Twaps {
    /// The list in `reply`; an error when it holds none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let twaps = reply
            .get("twaps")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no TWAPs"))?;
        Ok(Self {
            twaps: twaps.iter().filter_map(Twap::read).collect(),
            watching_since_ms: number(reply, "watchingSince"),
            credit: Credit::read(reply, &SITE),
        })
    }
}

impl Ferris {
    /// Watches the TWAPs in progress worth `least` US dollars or more in
    /// all: one request shared by everything asking for the same.
    pub fn watch_twaps(&self, least: u32) -> Watch<Twaps> {
        let path = if least == 0 {
            format!("/v1/hyperliquid/twaps?limit={LIMIT}")
        } else {
            format!("/v1/hyperliquid/twaps?minNotional={least}&limit={LIMIT}")
        };
        let query: QuerySpec<Twaps> = self
            .get_query(format!("ferris:{path}"), Ok(path), Twaps::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: VENUE.to_owned(),
                name: "Hyperliquid TWAPs".to_owned(),
                detail: "In progress".to_owned(),
            });
        self.queries.watch(query)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn orders_read_leniently_and_what_is_not_read_yet_is_not_zero() {
        // The contract's example, one whose slices were not read, and rows
        // that are no orders.
        let list = Twaps::read(&json!({
            "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz",
            "fetchedAt": 1_798_337_000_000_u64, "stale": false,
            "watchingSince": 1_798_300_000_000_u64,
            "twaps": [
                { "id": 3_119_121, "address": "0x0123456789ABCDEF0123456789abcdef01234567",
                  "coin": "ZEC", "side": "sell", "size": 134.96, "filledSize": 33.74,
                  "averagePrice": 806.4, "notional": 108_832.0, "reduceOnly": false,
                  "randomize": true, "startedAt": 1_000.0, "endsAt": 5_000.0 },
                { "id": 7, "address": "0x0123456789abcdef0123456789abcdef01234567",
                  "coin": "xyz:SILVER", "side": "buy", "size": 10.0, "filledSize": null,
                  "averagePrice": null, "notional": 500.0, "startedAt": 0, "endsAt": 0 },
                { "id": 8, "coin": "BTC", "side": "buy", "startedAt": 0, "endsAt": 1 },
                { "id": 9, "address": "0x0123456789abcdef0123456789abcdef01234567",
                  "coin": "BTC", "side": "long", "startedAt": 0, "endsAt": 1 },
                null,
            ],
        }))
        .unwrap();
        let [sell, unread] = &list.twaps[..] else {
            panic!("two orders: {:?}", list.twaps);
        };
        assert_eq!((sell.id.as_str(), sell.side), ("3119121", Side::Sell));
        assert_eq!(sell.address, "0x0123456789abcdef0123456789abcdef01234567");
        assert_eq!(sell.share(), Some(0.25));
        assert_eq!(sell.left(), Some(81_624.0));
        assert_eq!(sell.elapsed(2_000.0), Some(0.25));
        assert_eq!(sell.elapsed(9_000.0), Some(1.0));
        assert_eq!((unread.share(), unread.left()), (None, None));
        assert_eq!(unread.elapsed(1.0), None);
        assert_eq!(list.watching_since_ms, Some(1_798_300_000_000.0));

        assert!(Twaps::read(&json!({ "twaps": null })).is_err());
    }
}
