//! Hyperliquid's outcome markets through Ferris: shares that pay a dollar,
//! or nothing, by what happens. A share's price is what the market makes of
//! its chance.
//!
//! - `GET /v1/outcomes` ([`Outcomes`]): the markets open now, each a question
//!   of one outcome or several: the Fed's next decision, whether a coin
//!   touches a level. Ferris leaves out the sports. It takes a group and a
//!   coin too, which the app does not ask by: there is one list, and its
//!   widgets show what they want of it.
//! - `GET /v1/outcomes/{id}/history` ([`OutcomeHistory`]): what an outcome's
//!   share closed at, an hour a point. An hour without a trade has none, and
//!   a market's history goes when it settles.
//!
//! Probabilities, prices and `change24h` are fractions of the dollar (`0.012`
//! is 1.2 points). The outcomes of one question are scaled to add up to one,
//! which their prices, and so the history, are not. A share nobody quotes on
//! both sides has no price and so no probability: that is `null`, never 0. A
//! market of type `range` pays between two levels: it has no probability but
//! the price it implies.
//!
//! Ferris keeps each for a minute, so what is watched is asked again every
//! minute ([`REFRESH`]). A reply is read member by member: a figure of the
//! wrong type is none, and a market or an outcome without its name is left
//! out.

use std::{rc::Rc, time::Duration};

use serde_json::Value;

use super::{
    Credit, Ferris,
    rankings::{SITE, VENUE},
    reply::{encoded, number, string},
};
use crate::data::net::{ApiError, Subject, Watch};

/// How often a watched list or history is asked again.
pub const REFRESH: Duration = Duration::from_secs(60);

/// What a market is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    /// What a central bank decides.
    Rates,
    /// Where a price goes.
    Price,
    Other,
}

/// How a market is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settles {
    /// By whether the price reaches the level before it expires.
    Touch,
    /// By whether the price is above the level when it expires.
    Above,
    /// Between two levels, by where the price is when it expires.
    Range,
    /// By what is decided, or as its title says.
    Otherwise,
}

/// One thing that may happen, and what a share that says so is worth.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// What its history goes by.
    pub id: String,
    pub name: String,
    pub probability: Option<f64>,
    /// How far its price moved in 24 hours, as a difference.
    pub change_24h: Option<f64>,
    /// What was traded of both its sides in 24 hours, in US dollars.
    pub volume_24h: Option<f64>,
    /// The shares outstanding that say it happens.
    pub shares: Option<f64>,
}

impl Outcome {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: string(value, "id")?,
            name: string(value, "name")?,
            probability: amount(value, "probability"),
            change_24h: number(value, "change24h"),
            volume_24h: amount(value, "volume24h"),
            shares: amount(value, "shares"),
        })
    }
}

/// A question, and what may come of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Market {
    pub title: String,
    pub topic: Topic,
    pub settles: Settles,
    /// The coin whose price it is about.
    pub asset: Option<String>,
    /// What Hyperliquid calls the perpetual whose price settles it: `BTC`,
    /// `xyz:GOLD` where the coin is XAU. An older Ferris does not say, and
    /// most coins are called what they are.
    pub perp: Option<String>,
    /// The price it asks about.
    pub level: Option<f64>,
    /// The two it pays between, and the price that implies.
    pub bounds: Option<(f64, f64)>,
    pub implied_price: Option<f64>,
    /// When it is settled, in Unix milliseconds.
    pub expires_ms: Option<f64>,
    pub outcomes: Vec<Outcome>,
}

impl Market {
    fn read(value: &Value) -> Option<Self> {
        let named = |name| value.get(name).and_then(Value::as_str);
        let outcomes = value.get("outcomes").and_then(Value::as_array)?;
        let settles = match named("type") {
            Some("touch") => Settles::Touch,
            Some("above") => Settles::Above,
            Some("range") => Settles::Range,
            _ => Settles::Otherwise,
        };
        Some(Self {
            title: string(value, "title")?,
            topic: match named("group") {
                Some("rates") => Topic::Rates,
                Some("price") => Topic::Price,
                _ => Topic::Other,
            },
            settles,
            asset: string(value, "asset"),
            perp: string(value, "perp").or_else(|| string(value, "asset")),
            level: amount(value, "level").filter(|level| *level > 0.0),
            bounds: amount(value, "low").zip(amount(value, "high")),
            implied_price: amount(value, "impliedPrice"),
            expires_ms: amount(value, "expiresAt"),
            outcomes: outcomes.iter().filter_map(Outcome::read).collect(),
        })
    }
}

/// The markets open, as Ferris last had them.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcomes {
    pub markets: Vec<Rc<Market>>,
    pub credit: Credit,
}

impl Outcomes {
    /// The markets in `reply`; an error when it lists none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("markets")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no outcome markets"))?;
        let markets = rows.iter().filter_map(Market::read).map(Rc::new);
        Ok(Self {
            markets: markets.collect(),
            credit: Credit::read(reply, &SITE),
        })
    }

    /// The outcome that goes by `id`, with the market it is of.
    pub fn outcome(&self, id: &str) -> Option<(&Rc<Market>, &Outcome)> {
        self.markets.iter().find_map(|market| {
            let outcome = market.outcomes.iter().find(|outcome| outcome.id == id)?;
            Some((market, outcome))
        })
    }
}

/// What an outcome's share closed at, hour by hour.
#[derive(Clone, Debug, PartialEq)]
pub struct OutcomeHistory {
    /// When an hour began, in Unix milliseconds, and the price it closed
    /// at, oldest first.
    pub points: Vec<(f64, f64)>,
    pub credit: Credit,
}

impl OutcomeHistory {
    /// The history in `reply`; an error when it holds none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("history")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply holds no history"))?;
        let at = |row: &Value, place: usize| row.get(place).and_then(Value::as_f64);
        let mut points: Vec<(f64, f64)> = rows
            .iter()
            .filter_map(|row| Some((at(row, 0)?, at(row, 1)?)))
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self {
            points,
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// [`number`] for what is counted: one below zero is no figure.
fn amount(value: &Value, name: &str) -> Option<f64> {
    number(value, name).filter(|number| *number >= 0.0)
}

impl Ferris {
    /// Watches the outcome markets open now: one request for every widget
    /// showing them, asked again every [`REFRESH`].
    pub fn watch_outcomes(&self) -> Watch<Outcomes> {
        const PATH: &str = "/v1/outcomes";
        let query = self
            .get_query(
                format!("ferris:{PATH}"),
                Ok(PATH.to_owned()),
                Outcomes::read,
            )
            .refresh_every(REFRESH)
            .subject(subject("Every market open"));
        self.queries.watch(query)
    }

    /// Watches the price of the outcome that goes by `id`, an hour a point,
    /// asked again every [`REFRESH`].
    pub fn watch_outcome_history(&self, id: &str) -> Watch<OutcomeHistory> {
        let path = format!("/v1/outcomes/{}/history?interval=1h", encoded(id));
        let query = self
            .get_query(format!("ferris:{path}"), Ok(path), OutcomeHistory::read)
            .refresh_every(REFRESH)
            .subject(subject(&format!("Price of outcome {id}")));
        self.queries.watch(query)
    }
}

/// What the connection panel calls a request for `detail`.
fn subject(detail: &str) -> Subject {
    Subject {
        exchange: VENUE.to_owned(),
        name: "Outcome markets".to_owned(),
        detail: detail.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn markets_read_with_what_is_missing_missing() {
        let read = Outcomes::read(&json!({
            "markets": [
                { "group": "price", "type": "range", "title": "BTC on 1 Jan", "asset": "BTC",
                  "level": null, "low": 40_000, "high": 60_000, "impliedPrice": 49_100.5,
                  "expiresAt": 1_798_761_600_000_u64,
                  "outcomes": [
                      { "id": "7", "name": "Yes", "probability": null, "change24h": -0.02,
                        "volume24h": -5.0, "shares": "many" },
                      { "name": "Nobody's" },
                  ] },
                { "group": "weather", "type": "bucket", "title": "Snow", "level": 0,
                  "outcomes": [] },
                { "title": "No outcomes named" },
                { "group": "price", "outcomes": [] },
            ],
        }))
        .unwrap();
        assert_eq!(read.markets.len(), 2);
        let range = &read.markets[0];
        assert_eq!((range.topic, range.settles), (Topic::Price, Settles::Range));
        assert_eq!(range.bounds, Some((40_000.0, 60_000.0)));
        assert_eq!(range.outcomes.len(), 1);
        let (market, outcome) = read.outcome("7").unwrap();
        assert!(Rc::ptr_eq(market, range));
        assert_eq!(outcome.change_24h, Some(-0.02));
        assert_eq!(
            (outcome.probability, outcome.volume_24h, outcome.shares),
            (None, None, None)
        );
        let snow = &read.markets[1];
        assert_eq!(
            (snow.topic, snow.settles),
            (Topic::Other, Settles::Otherwise)
        );
        assert_eq!((snow.level, snow.bounds), (None, None));
        assert!(Outcomes::read(&json!({ "detail": "Not Found" })).is_err());
    }

    #[test]
    fn a_history_reads_oldest_first() {
        let read = OutcomeHistory::read(&json!({
            "history": [[2000, 0.7], [1000, 0.66], [3000, null], "x"],
        }))
        .unwrap();
        assert_eq!(read.points, [(1000.0, 0.66), (2000.0, 0.7)]);
        assert!(OutcomeHistory::read(&json!({ "id": "7" })).is_err());
    }
}
