//! The exchanges beside each other, through Ferris: what each trades against
//! the open interest it holds, how tight and how deep its book of one coin
//! is, and how its volume moves with another exchange's.
//!
//! - `GET /v1/exchanges?coin=BTC` ([`Ferris::exchange_comparison_query`]):
//!   a row per exchange, whose spread and depth are of `coin`'s perpetual
//!   (BTC, ETH or SOL). Ferris works it out every five minutes from what it
//!   records, so a watched request is asked again no sooner ([`REFRESH`]).
//!
//! The reply is read leniently: a figure of the wrong type is none, a row
//! without its exchange is left out, and only a reply without its rows fails.

use std::{collections::HashMap, rc::Rc, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched comparison is asked again.
pub const REFRESH: Duration = Duration::from_secs(5 * 60);

/// One exchange's figures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compared {
    /// What its perpetuals traded in 24 hours, as it publishes it, and their
    /// open interest, each contract counted once, both in US dollars.
    pub volume_24h: Option<f64>,
    pub open_interest: Option<f64>,
    /// How many of its markets give no open interest.
    pub open_interest_missing: Option<f64>,
    /// Between the best bid and offer, in basis points.
    pub spread_bps: Option<f64>,
    /// What rests within 10 basis points of the middle on the thinner side,
    /// in US dollars: the median of 24 hours.
    pub depth: Option<f64>,
    /// Its book does not reach that far: there is at least this much.
    pub depth_is_floor: bool,
    /// How its BTC volume by the minute moves with that of
    /// [`Self::timing_against`]: a rank correlation, -1 to 1.
    pub timing: Option<f64>,
    pub timing_against: Option<String>,
}

impl Compared {
    fn read(row: &Value) -> Self {
        Self {
            volume_24h: number(row, "perpVolume24hUsd"),
            open_interest: number(row, "openInterestUsd"),
            open_interest_missing: number(row, "openInterestMissing"),
            spread_bps: number(row, "spreadBps"),
            depth: number(row, "depth10BpsUsd"),
            depth_is_floor: row.get("depthIsFloor").and_then(Value::as_bool) == Some(true),
            timing: number(row, "volumeTiming"),
            timing_against: string(row, "volumeTimingAgainst"),
        }
    }

    /// The day's volume over the open interest.
    pub fn turnover(&self) -> Option<f64> {
        let held = self.open_interest.filter(|held| *held > 0.0)?;
        Some(self.volume_24h? / held)
    }
}

/// The exchanges compared, as Ferris last worked it out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comparison {
    /// Each exchange's figures, by its id.
    pub exchanges: HashMap<String, Rc<Compared>>,
    /// Ferris has not worked it out for some time.
    pub stale: bool,
}

impl Comparison {
    /// The comparison in `reply`; an error when it holds no rows.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("exchanges")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no exchanges"))?;
        let read = |row: &Value| Some((string(row, "exchange")?, Rc::new(Compared::read(row))));
        Ok(Self {
            exchanges: rows.iter().filter_map(read).collect(),
            stale: stale(reply),
        })
    }
}

impl Ferris {
    /// The exchanges compared, their books by `coin`'s: one request shared by
    /// everything showing it.
    pub fn exchange_comparison_query(&self, coin: &str) -> QuerySpec<Comparison> {
        let path = format!("/v1/exchanges?coin={coin}");
        self.get_query(format!("ferris:{path}"), Ok(path), Comparison::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: "Exchanges compared".to_owned(),
                detail: format!("Volume, spread and depth by {coin}"),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_comparison_reads_each_exchange_and_what_it_lacks() {
        // The contract's example, and an exchange with next to nothing.
        let comparison = Comparison::read(&json!({
            "source": "ferris", "sourceUrl": null, "stale": false, "coin": "BTC",
            "exchanges": [
                { "exchange": "bybit", "perpVolume24hUsd": 9_100_000_000_u64,
                  "openInterestUsd": 7_000_000_000_u64, "openInterestMissing": 0, "markets": 640,
                  "spreadBps": 0.02, "depth10BpsUsd": 14_200_000, "depthIsFloor": false,
                  "volumeTiming": 0.55, "volumeTimingAgainst": "binance" },
                { "exchange": "variational", "perpVolume24hUsd": 5, "openInterestUsd": null,
                  "depthIsFloor": true, "volumeTiming": null },
                { "exchange": "empty", "perpVolume24hUsd": 5, "openInterestUsd": 0 },
                { "perpVolume24hUsd": 1 },
            ],
        }))
        .unwrap();
        assert_eq!(comparison.exchanges.len(), 3);
        let bybit = &comparison.exchanges["bybit"];
        assert_eq!(bybit.turnover(), Some(1.3));
        assert_eq!(
            (bybit.depth, bybit.depth_is_floor),
            (Some(14_200_000.0), false)
        );
        assert_eq!(bybit.timing_against.as_deref(), Some("binance"));
        let variational = &comparison.exchanges["variational"];
        assert_eq!((variational.turnover(), variational.timing), (None, None));
        assert!(variational.depth_is_floor);
        assert_eq!(comparison.exchanges["empty"].turnover(), None);
        assert!(Comparison::read(&json!({ "coin": "BTC" })).is_err());
    }
}
