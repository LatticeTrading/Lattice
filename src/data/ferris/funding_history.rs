//! What an exchange's perpetuals have paid in funding, through Ferris: the
//! settled rates of the last 7, 30 and 90 days added up, and where the last
//! one stands among 90 days of them; and their mean over each day, or each
//! eight hours, of the last while.
//!
//! - `GET /v1/funding-summary/{exchange}`
//!   ([`Ferris::funding_summary_query`]): a row per market, whose members
//!   the reply names once (`columns`). Figures are in percent (`1.21` is
//!   1.21%), and `null` for a market with less past than a figure needs.
//!   Ferris works it out every five minutes, so a watched request is asked
//!   again no sooner ([`REFRESH`]).
//! - `GET /v1/funding-grid/{exchange}?bucket=…&count=…`
//!   ([`Ferris::funding_grid_query`]): the newest stretches of time, oldest
//!   first, and each market's mean settled rate in each, in percent a year;
//!   `null` where none was settled. As fresh as the summary.
//!
//! The replies are read leniently: a row without its market is left out, a
//! figure of the wrong type is no figure, and only a reply without its rows
//! fails.

use std::{collections::HashMap, time::Duration};

use serde_json::Value;

use super::{Ferris, reply::stale};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched summary is asked again.
pub const REFRESH: Duration = Duration::from_secs(5 * 60);

/// The windows the settled rates are added up over, in days.
pub const WINDOWS: [u32; 3] = [7, 30, 90];

/// What one market has paid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settled {
    /// When the first and the last settlement kept were, in Unix
    /// milliseconds.
    pub first_ms: Option<f64>,
    pub last_ms: Option<f64>,
    /// The settled rates of each of [`WINDOWS`] added up, in percent of the
    /// position: above zero, longs paid.
    pub paid: [Option<f64>; 3],
    /// The share of the last 90 days' settlements at or below the last one,
    /// 0 to 100, each restated per year first.
    pub percentile: Option<f64>,
}

/// What an exchange's perpetuals have paid, as Ferris last worked it out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FundingSummary {
    /// Each market's, by its catalog id.
    pub markets: HashMap<String, Settled>,
    /// The exchange publishes no settled rates: these are the rates seen
    /// nearest each settlement.
    pub sampled: bool,
    /// The past is all there; until then Ferris is still fetching it.
    pub complete: bool,
    /// The exchange did not answer the latest time.
    pub stale: bool,
}

impl FundingSummary {
    /// The summary in `reply`; an error when it holds no rows.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let list = |name: &str| reply.get(name).and_then(Value::as_array);
        let (Some(columns), Some(rows)) = (list("columns"), list("rows")) else {
            return Err(ApiError::invalid_response("the reply has no rows"));
        };
        let place = |name: &str| columns.iter().position(|column| column == name);
        let market = place("marketId")
            .ok_or_else(|| ApiError::invalid_response("the reply's rows name no market"))?;
        let [first, last, percentile] = ["firstTime", "lastTime", "percentile90d"].map(place);
        let paid = WINDOWS.map(|days| place(&format!("paid{days}dPercent")));
        let read = |row: &Value| {
            let figure = |at: Option<usize>| row.get(at?)?.as_f64();
            let settled = Settled {
                first_ms: figure(first),
                last_ms: figure(last),
                paid: paid.map(figure),
                percentile: figure(percentile).filter(|share| (0.0..=100.0).contains(share)),
            };
            Some((row.get(market)?.as_str()?.to_owned(), settled))
        };
        Ok(Self {
            markets: rows.iter().filter_map(read).collect(),
            sampled: reply.get("by").and_then(Value::as_str) == Some("recorder"),
            complete: reply.get("complete").and_then(Value::as_bool) != Some(false),
            stale: stale(reply),
        })
    }
}

/// A stretch of time a grid gives a market's mean rate over, on the UTC
/// clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    Day,
    EightHours,
}

impl Bucket {
    /// How a request names it.
    const fn id(self) -> &'static str {
        match self {
            Self::Day => "1d",
            Self::EightHours => "8h",
        }
    }

    /// How long it is, in milliseconds.
    pub const fn ms(self) -> f64 {
        match self {
            Self::Day => 86_400_000.0,
            Self::EightHours => 28_800_000.0,
        }
    }
}

/// What an exchange's perpetuals paid in each of the last buckets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FundingGrid {
    /// When each bucket starts, in Unix milliseconds, oldest first.
    pub times: Vec<f64>,
    /// Each market's mean rate in each of them, in percent a year, by its
    /// catalog id: as many as there are times.
    pub markets: HashMap<String, Vec<Option<f64>>>,
    /// The exchange did not answer the latest time.
    pub stale: bool,
}

impl FundingGrid {
    /// The grid in `reply`; an error when it holds no times or markets.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let list = |name: &str| reply.get(name).and_then(Value::as_array);
        let (Some(times), Some(markets)) = (list("times"), list("markets")) else {
            return Err(ApiError::invalid_response("the reply has no grid"));
        };
        // A rate is found by its place, so no time may drop out.
        let times = times
            .iter()
            .map(Value::as_f64)
            .collect::<Option<Vec<f64>>>()
            .ok_or_else(|| ApiError::invalid_response("a time of the grid is no time"))?;
        let read = |market: &Value| {
            let mut rates: Vec<Option<f64>> = market
                .get("annualizedPercent")?
                .as_array()?
                .iter()
                .map(Value::as_f64)
                .collect();
            rates.resize(times.len(), None);
            Some((market.get("marketId")?.as_str()?.to_owned(), rates))
        };
        Ok(Self {
            markets: markets.iter().filter_map(read).collect(),
            stale: stale(reply),
            times,
        })
    }
}

impl Ferris {
    /// What `exchange`'s perpetuals paid in each of the last `count` buckets:
    /// one request shared by everything showing them.
    pub fn funding_grid_query(
        &self,
        exchange: &str,
        bucket: Bucket,
        count: usize,
    ) -> QuerySpec<FundingGrid> {
        let bucket = bucket.id();
        let path = format!("/v1/funding-grid/{exchange}?bucket={bucket}&count={count}");
        self.get_query(
            format!("ferris:funding-grid:{exchange}:{bucket}:{count}"),
            Ok(path),
            FundingGrid::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: exchange.to_owned(),
            name: "Funding over time".to_owned(),
            detail: format!("Mean settled rates of {count} × {bucket}"),
        })
    }

    /// What `exchange`'s perpetuals have paid: one request shared by
    /// everything showing it.
    pub fn funding_summary_query(&self, exchange: &str) -> QuerySpec<FundingSummary> {
        let path = format!("/v1/funding-summary/{exchange}");
        self.get_query(
            format!("ferris:funding-summary:{exchange}"),
            Ok(path),
            FundingSummary::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: exchange.to_owned(),
            name: "Funding paid".to_owned(),
            detail: "Settled rates of 7, 30 and 90 days".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_summary_reads_its_rows_by_the_names_of_their_columns() {
        const BTC: &str = "[\"hyperliquid\",\"perp\",null,\"\",\"BTC\"]";
        // The contract's example, and a market with little past.
        let mut reply = json!({
            "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz",
            "fetchedAt": 1_798_344_600_000_u64, "stale": false, "by": "venue", "complete": true,
            "columns": ["marketId", "firstTime", "lastTime", "lastRatePercent", "intervalMs",
                        "paid7dPercent", "paid30dPercent", "paid90dPercent", "percentile90d"],
            "rows": [
                [BTC, 1_790_568_000_000_u64, 1_798_344_000_017_u64, 0.00125, 3_600_000,
                 0.142, 0.655, 1.93, 41.7],
                ["NEW", 1_798_000_000_000_u64, 1_798_344_000_017_u64, 0.1, 3_600_000,
                 null, "0.1", null, 140],
                [null, 1, 2, 3, 4, 5, 6, 7, 8],
            ],
        });
        let summary = FundingSummary::read(&reply).unwrap();
        assert_eq!(summary.markets.len(), 2);
        let btc = &summary.markets[BTC];
        assert_eq!(btc.paid, [Some(0.142), Some(0.655), Some(1.93)]);
        assert_eq!(btc.percentile, Some(41.7));
        assert_eq!(btc.first_ms, Some(1_790_568_000_000.0));
        let new = &summary.markets["NEW"];
        assert_eq!((new.paid, new.percentile), ([None; 3], None));
        assert!(summary.complete && !summary.sampled && !summary.stale);

        reply["by"] = json!("recorder");
        reply["complete"] = json!(false);
        // Another order of the columns is read as well.
        reply["columns"] = json!(["paid7dPercent", "marketId"]);
        reply["rows"] = json!([[0.5, BTC]]);
        let summary = FundingSummary::read(&reply).unwrap();
        assert_eq!(summary.markets[BTC].paid, [Some(0.5), None, None]);
        assert!(summary.sampled && !summary.complete);
        assert!(FundingSummary::read(&json!({ "rows": [] })).is_err());
    }

    #[test]
    fn a_grid_keeps_each_rate_at_its_time() {
        // The contract's example, and a market whose row is short.
        let mut reply = json!({
            "source": "bybit", "fetchedAt": 1_798_344_600_000_u64, "stale": true, "bucket": "1d",
            "times": [1_798_156_800_000_u64, 1_798_243_200_000_u64, 1_798_329_600_000_u64],
            "markets": [
                { "marketId": "BTC", "annualizedPercent": [10.95, 0.0, null] },
                { "marketId": "NEW", "annualizedPercent": [null] },
                { "annualizedPercent": [1, 2, 3] },
            ],
        });
        let grid = FundingGrid::read(&reply).unwrap();
        assert_eq!(grid.times.len(), 3);
        assert_eq!(grid.markets.len(), 2);
        assert_eq!(grid.markets["BTC"], [Some(10.95), Some(0.0), None]);
        assert_eq!(grid.markets["NEW"], [None; 3]);
        assert!(grid.stale);

        // Rates cannot be told apart by times that are none.
        reply["times"][0] = json!("yesterday");
        assert!(FundingGrid::read(&reply).is_err());
        assert!(FundingGrid::read(&json!({ "times": [] })).is_err());
    }
}
