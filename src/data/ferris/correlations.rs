//! How an exchange's large perpetuals moved with one market, through
//! Ferris, which works it out of their daily closes.
//!
//! - `GET /v1/correlations` ([`Ferris::correlations_query`]): a row per
//!   market with its correlation with the market asked about, its beta to it
//!   and the days both have. A figure of too few days is `null`.
//!
//! Ferris loads an exchange's closes the first time it is asked about one,
//! the asked market first, and answers with what there is by then
//! ([`Correlations::loading`]); whoever shows it asks again
//! ([`ASK_AGAIN`]). Afterwards the figures change once a day.
//!
//! The reply is read leniently: a row without its market is left out, a
//! figure of the wrong type is no figure, and only a reply without its rows
//! fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Ferris,
    reply::{number, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched reply is asked again: a day that closed shows within
/// the hour. After a failure, sooner.
const REFRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);

/// How soon to ask again while Ferris is still loading closes.
pub const ASK_AGAIN: Duration = Duration::from_secs(15);

/// A market against the one asked about.
#[derive(Clone, Debug, PartialEq)]
pub struct Correlated {
    /// Its catalog id.
    pub market_id: String,
    /// Its pair: `ETH/USDT`.
    pub symbol: String,
    /// From -1 to 1.
    pub correlation: Option<f64>,
    /// How far it moved for each 1% of the market asked about.
    pub beta: Option<f64>,
    /// The days both have a return for.
    pub samples: Option<f64>,
}

/// An exchange's markets against one of them, most alike first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Correlations {
    pub rows: Vec<Correlated>,
    /// When the newest day used opened, in Unix milliseconds.
    pub through_ms: Option<f64>,
    /// How many of the markets compared are loaded, and of how many.
    pub loaded: Option<f64>,
    pub of: Option<f64>,
}

impl Correlations {
    /// The markets in `reply`; an error when it holds no rows.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply has no rows"))?;
        let read = |row: &Value| {
            Some(Correlated {
                market_id: string(row, "marketId")?,
                symbol: string(row, "symbol")?,
                correlation: number(row, "correlation").filter(|r| (-1.0..=1.0).contains(r)),
                beta: number(row, "beta"),
                samples: number(row, "samples"),
            })
        };
        Ok(Self {
            rows: rows.iter().filter_map(read).collect(),
            through_ms: number(reply, "through"),
            loaded: number(reply, "loaded"),
            of: number(reply, "of"),
        })
    }

    /// How many markets are loaded of how many, while more are on their way.
    pub fn loading(&self) -> Option<(f64, f64)> {
        self.loaded.zip(self.of).filter(|(loaded, of)| loaded < of)
    }
}

impl Ferris {
    /// `exchange`'s markets against the one its catalog calls `market_id`,
    /// over the last `days` days: one request shared by everything showing
    /// it.
    pub fn correlations_query(
        &self,
        exchange: &str,
        market_id: &str,
        days: u16,
    ) -> QuerySpec<Correlations> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("exchange", exchange);
        query.append_pair("market", market_id);
        query.append_pair("days", &days.to_string());
        self.get_query(
            format!("ferris:correlations:{exchange}:{market_id}:{days}"),
            Ok(format!("/v1/correlations?{}", query.finish())),
            Correlations::read,
        )
        .refresh_every(REFRESH)
        .retry_within(RETRY)
        .subject(Subject {
            exchange: exchange.to_owned(),
            name: "Correlations".to_owned(),
            detail: format!("Daily returns over {days} days"),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_reads_leniently_and_says_how_much_of_it_is_there() {
        // The contract's example, with a row and figures that are no such.
        let mut reply = json!({
            "exchange": "bybit",
            "market": { "marketId": "bybit:linear:BTCUSDT", "symbol": "BTC/USDT", "base": "BTC" },
            "days": 90, "through": 1_798_156_800_000_u64, "loaded": 150, "of": 150,
            "rows": [
                { "marketId": "bybit:linear:ETHUSDT", "symbol": "ETH/USDT", "base": "ETH",
                  "correlation": 0.87, "beta": 1.31, "samples": 90 },
                { "marketId": "bybit:linear:NEWUSDT", "symbol": "NEW/USDT", "base": "NEW",
                  "correlation": null, "beta": null, "samples": 11 },
                { "marketId": "bybit:linear:ODDUSDT", "symbol": "ODD/USDT",
                  "correlation": 7, "beta": "1" },
                { "symbol": "LOST/USDT", "correlation": 0.5 },
            ],
        });
        let read = Correlations::read(&reply).unwrap();
        assert_eq!(read.rows.len(), 3);
        let eth = &read.rows[0];
        assert_eq!(
            (eth.correlation, eth.beta, eth.samples),
            (Some(0.87), Some(1.31), Some(90.0))
        );
        let new = &read.rows[1];
        assert_eq!(
            (new.correlation, new.beta, new.samples),
            (None, None, Some(11.0))
        );
        let odd = &read.rows[2];
        assert_eq!((odd.correlation, odd.beta, odd.samples), (None, None, None));
        assert_eq!(read.through_ms, Some(1_798_156_800_000.0));
        assert_eq!(read.loading(), None);

        reply["loaded"] = json!(40);
        let read = Correlations::read(&reply).unwrap();
        assert_eq!(read.loading(), Some((40.0, 150.0)));
        assert!(Correlations::read(&json!({ "loaded": 0 })).is_err());
    }
}
