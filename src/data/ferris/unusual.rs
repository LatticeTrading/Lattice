//! What is far from a market's own usual now, as Ferris's recorder worked it
//! out: moves of open interest and price in an hour, funding, and the day's
//! volume, each held against the market's last 30 days.
//!
//! - `GET /v1/recorder/unusual` ([`Ferris::unusual_query`]): every measure of
//!   a market that is twice or more its usual large move away from its median,
//!   the furthest first. Ferris works them out once a minute, so a watched
//!   request is asked again no sooner. Everything showing any shares the one
//!   request; what narrows it is the view's.
//!
//! A market is learned for some days before anything of it counts
//! ([`Unusual::learning_days`]). What was recorded minutes ago says nothing of
//! now: a view reads the request through [`answer`].
//!
//! The reply is read leniently: a row without its market, its figure or how
//! many times its usual that is is left out, as is one of a measure that came
//! later, and only a reply without its list fails.

use std::rc::Rc;

use serde_json::Value;

use super::{
    Ferris,
    recorder::{self, Missing, REFRESH},
    reply::{number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, QueryState, Subject};

/// The least times its usual large move a row is away: what the request asks
/// for.
pub const LEAST_TIMES: f64 = 2.0;
/// The most rows Ferris gives.
const LIMIT: u32 = 500;

/// What is measured of a market.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Measure {
    /// How far its open interest moved in an hour, in percent.
    OpenInterest,
    /// The same of its price.
    Price,
    /// Its funding, in percent a year.
    Funding,
    /// How far its volume of 24 hours is above the median one, in percent.
    Volume,
}

impl Measure {
    fn read(name: &str) -> Option<Self> {
        Some(match name {
            "openInterest1h" => Self::OpenInterest,
            "price1h" => Self::Price,
            "funding" => Self::Funding,
            "volume24h" => Self::Volume,
            _ => return None,
        })
    }
}

/// One measure of one market that is far from its usual.
#[derive(Clone, Debug, PartialEq)]
pub struct Deviation {
    /// The exchange's id.
    pub exchange: String,
    /// The market's id in the exchange's catalog.
    pub market_id: String,
    pub symbol: String,
    pub measure: Measure,
    /// What it is now, in the measure's percent.
    pub value: f64,
    /// Its median, and how far from that it is on all but the furthest
    /// twentieth of its days.
    pub usual: Option<f64>,
    pub usual_large: Option<f64>,
    /// How many times that it is away now.
    pub times: f64,
    /// Since when (Unix milliseconds).
    pub since_ms: Option<f64>,
    pub oi_usd: Option<f64>,
}

impl Deviation {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            exchange: string(value, "exchange")?.to_ascii_lowercase(),
            market_id: string(value, "marketId")?,
            symbol: string(value, "symbol")?,
            measure: Measure::read(&string(value, "measure")?)?,
            value: number(value, "value")?,
            usual: number(value, "usual"),
            usual_large: number(value, "usualLarge"),
            times: number(value, "times")?,
            since_ms: number(value, "since"),
            oi_usd: number(value, "oiUsd"),
        })
    }

    /// What tells it from every other: its market and its measure.
    pub fn key(&self) -> (String, Measure) {
        (self.market_id.clone(), self.measure)
    }
}

/// What is unusual, as Ferris last worked it out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unusual {
    /// When the recorder last read the markets (Unix milliseconds).
    pub recorded_at: Option<f64>,
    /// It has read nothing for some minutes.
    pub stale: bool,
    /// The days of the longest history any market has, and how many a market
    /// is learned for.
    pub history_days: Option<f64>,
    pub needed_days: Option<f64>,
    /// How many markets have fewer.
    pub learning: Option<f64>,
    /// The furthest from its usual first.
    pub rows: Vec<Deviation>,
}

impl Unusual {
    /// What `reply` lists; an error when it lists nothing.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply has no rows"))?;
        let mut rows: Vec<Deviation> = rows.iter().filter_map(Deviation::read).collect();
        rows.sort_by(|a, b| b.times.total_cmp(&a.times));
        Ok(Self {
            recorded_at: number(reply, "recordedAt"),
            stale: stale(reply),
            history_days: number(reply, "historyDays"),
            needed_days: number(reply, "neededDays"),
            learning: number(reply, "learning"),
            rows,
        })
    }

    /// How many days are recorded of how many it takes, while no market has
    /// enough of them.
    pub fn learning_days(&self) -> Option<(f64, f64)> {
        let (days, needed) = (self.history_days?, self.needed_days?);
        (days < needed).then_some((days, needed))
    }
}

/// What a watched request says as of `now` (Unix milliseconds): what is
/// unusual, why that is not known, or neither while it is on its way.
pub fn answer(state: &QueryState<Unusual>, now: f64) -> Result<Option<Rc<Unusual>>, Missing> {
    recorder::lasting(state, now, |unusual| (unusual.stale, unusual.recorded_at))
}

impl Ferris {
    /// What is unusual on every exchange.
    pub fn unusual_query(&self) -> QuerySpec<Unusual> {
        let path = format!("/v1/recorder/unusual?minTimes={LEAST_TIMES}&limit={LIMIT}");
        self.get_query("ferris:recorder:unusual", Ok(path), Unusual::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: "All exchanges".to_owned(),
                detail: "Unusual activity".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_reads_leniently_the_furthest_first() {
        let row = |measure: &str, times: Value| {
            json!({ "exchange": "Bybit", "marketId": "wet", "symbol": "WET/USDT", "coin": "WET",
                    "measure": measure, "value": 18.4, "usual": 0.1, "usualLarge": 2.1,
                    "times": times, "since": 1_798_338_600_000_u64, "oiUsd": 6_400_000 })
        };
        let mut bare = row("funding", json!(3.0));
        for member in ["usual", "usualLarge", "since", "oiUsd"] {
            bare[member] = Value::Null;
        }
        let reply = json!({
            "recordedAt": 1_798_340_820_000_u64, "stale": false,
            "historyDays": 9, "neededDays": 7, "learning": 212,
            "rows": [bare, row("openInterest1h", json!(8.7)), row("mood", json!(9.0)),
                     row("price1h", Value::Null), "not a row"],
        });
        let unusual = Unusual::read(&reply).unwrap();
        let [first, second] = &unusual.rows[..] else {
            panic!("two rows");
        };
        assert_eq!((first.measure, first.times), (Measure::OpenInterest, 8.7));
        assert_eq!(
            (first.exchange.as_str(), first.usual_large),
            ("bybit", Some(2.1))
        );
        assert_eq!(second.measure, Measure::Funding);
        assert_eq!(
            (second.usual_large, second.since_ms, second.oi_usd),
            (None, None, None)
        );
        assert_eq!(
            (unusual.learning, unusual.learning_days()),
            (Some(212.0), None)
        );

        let young = json!({ "historyDays": 3, "neededDays": 7, "rows": [] });
        let young = Unusual::read(&young).unwrap();
        assert_eq!(young.learning_days(), Some((3.0, 7.0)));
        assert!(Unusual::read(&json!({ "stale": false })).is_err());
    }
}
