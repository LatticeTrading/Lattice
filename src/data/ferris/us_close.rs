//! What an exchange's markets were worth when New York's stock exchanges
//! last closed, through Ferris, which records every market's mark price.
//!
//! - `GET /v1/us-close` ([`Ferris::us_close_query`]): when the last regular
//!   session closed (16:00 there, 13:00 on short days), when the next one
//!   does, and the mark price of each market nearest to that close. It
//!   changes once a trading day; everything showing an exchange's shares one
//!   request.
//!
//! The reply's columns are found by their names. A row without its market or
//! a price is left out, and only a reply without columns or rows fails.

use std::{collections::HashMap, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{encoded, number},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched reply is asked again: a close shows within minutes.
const REFRESH: Duration = Duration::from_secs(5 * 60);
/// How long after a close its prices may take to be there, in milliseconds:
/// they are of a round up to ten minutes from it, and asked for every five.
const DUE_WITHIN: f64 = 20.0 * 60_000.0;

/// An exchange's prices at the last New York close.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsClose {
    /// When it was (Unix milliseconds); none where nothing was recorded at
    /// it, or Ferris does not know the year's holidays.
    pub closed_at: Option<f64>,
    /// When the next one is.
    pub next_close_at: Option<f64>,
    /// Each market's mark price then, by its catalog id.
    prices: HashMap<String, f64>,
}

impl UsClose {
    /// The close in `reply`; an error when it is no table.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let list = |name: &str| {
            let list = reply.get(name).and_then(Value::as_array);
            list.ok_or_else(|| ApiError::invalid_response(format!("the reply has no {name}")))
        };
        let (columns, rows) = (list("columns")?, list("prices")?);
        let place = |name: &str| columns.iter().position(|column| column == name);
        let (market, price) = (place("marketId"), place("price"));
        let read = |row: &Value| {
            let price = row.get(price?)?.as_f64()?;
            let market = row.get(market?)?.as_str()?.to_owned();
            (price.is_finite() && price > 0.0).then_some((market, price))
        };
        Ok(Self {
            closed_at: number(reply, "closedAt"),
            next_close_at: number(reply, "nextCloseAt"),
            prices: rows.iter().filter_map(read).collect(),
        })
    }

    /// When it closed and the mark price then of the market with the catalog
    /// id `market_id`.
    pub fn price(&self, market_id: &str) -> Option<(f64, f64)> {
        self.closed_at.zip(self.prices.get(market_id).copied())
    }

    /// Whether, as of `now` (Unix milliseconds), New York has closed again
    /// since, long enough ago for the newer prices to be there.
    pub fn is_outdated(&self, now: f64) -> bool {
        self.next_close_at
            .is_some_and(|next| now > next + DUE_WITHIN)
    }
}

impl Ferris {
    /// `exchange`'s prices at the last New York close.
    pub fn us_close_query(&self, exchange: &str) -> QuerySpec<UsClose> {
        self.get_query(
            format!("ferris:us-close:{exchange}"),
            Ok(format!("/v1/us-close?exchange={}", encoded(exchange))),
            UsClose::read,
        )
        .refresh_every(REFRESH)
        .keep_equal()
        .subject(Subject {
            exchange: exchange.to_owned(),
            name: "US close".to_owned(),
            detail: "Prices at the last New York close".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_close_reads_its_prices_by_the_names_of_their_columns() {
        const GOLD: &str = "[\"hyperliquid\",\"perp\",null,\"xyz\",\"xyz:GOLD\"]";
        const TSLA: &str = "[\"hyperliquid\",\"perp\",null,\"xyz\",\"xyz:TSLA\"]";
        // The contract's example, its columns the other way round, with rows
        // that say no price.
        let reply = json!({
            "timestamp": 1_798_345_000_000_u64, "exchange": "hyperliquid",
            "closedAt": 1_798_135_200_000_u64, "nextCloseAt": 1_798_491_600_000_u64,
            "columns": ["price", "marketId"],
            "prices": [[3643.7, GOLD], [391.64, TSLA], [null, "A"], [0, "B"], [1.0, null]],
        });
        let close = UsClose::read(&reply).unwrap();
        assert_eq!(close.price(GOLD), Some((1_798_135_200_000.0, 3643.7)));
        assert_eq!(close.price(TSLA), Some((1_798_135_200_000.0, 391.64)));
        assert_eq!((close.price("A"), close.price("B")), (None, None));
        // It is the last one until the next is due.
        assert!(!close.is_outdated(1_798_491_600_000.0));
        assert!(close.is_outdated(1_798_491_600_000.0 + 3_600_000.0));

        let none = json!({
            "closedAt": null, "nextCloseAt": null, "columns": ["marketId", "price"], "prices": [],
        });
        let none = UsClose::read(&none).unwrap();
        assert_eq!((none.closed_at, none.is_outdated(9e15)), (None, false));
        assert!(UsClose::read(&json!({ "closedAt": 1 })).is_err());
    }
}
