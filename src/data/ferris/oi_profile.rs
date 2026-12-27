//! How much open interest of a market was added and removed at each price over
//! a stretch of time, as Ferris's recorder worked it out from what it wrote
//! down.
//!
//! - `GET /v1/recorder/oi-profile` ([`Ferris::oi_profile_query`]): each step
//!   of some minutes puts the change of the market's open interest over it at
//!   the price the market was at, added or removed. A step over a gap in the
//!   record is in no row, and counted ([`Profile::skipped`]). Ferris works it
//!   out anew once a minute, so a watched request is asked again no sooner.
//!
//! A change is a net one: a new position that takes a closed one's place leaves
//! no trace.
//!
//! The reply is a table whose columns are found by their names. A row without
//! its two prices, or without a figure, is left out, and only a reply without
//! columns or rows fails.

use serde_json::Value;

use super::{
    Ferris,
    recorder::REFRESH,
    reply::{encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// What a server answers of a market its recorder does not have.
const NOT_RECORDED: &str = "NOT_RECORDED";

/// Whether `error` says that the recorder does not have the market, as a
/// server that does not have the route at all does not.
pub fn is_not_recorded(error: &ApiError) -> bool {
    error.code == NOT_RECORDED
}

/// What is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileAsked {
    /// The market's id in its exchange's catalog.
    pub market_id: String,
    /// The stretch, in Unix milliseconds: up to now where it has no end.
    pub from: f64,
    pub to: Option<f64>,
    /// How many price ranges.
    pub rows: u32,
}

/// What came and went between two prices, as the market is quoted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileRow {
    pub low: f64,
    pub high: f64,
    /// In coins, neither under nothing.
    pub added: f64,
    pub removed: f64,
}

/// A market's open interest by price.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// The recorder has read nothing for some minutes.
    pub stale: bool,
    pub coin: String,
    /// When what is recorded of the stretch begins (Unix milliseconds); none
    /// where nothing is.
    pub covered_from: Option<f64>,
    /// How many steps are in no row, as they were over a gap.
    pub skipped: f64,
    /// What was added less what was removed, in coins.
    pub net: Option<f64>,
    pub rows: Vec<ProfileRow>,
}

impl Profile {
    /// What `reply` holds; an error when it holds no table.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let list = |name: &str| reply.get(name).and_then(Value::as_array);
        let (Some(columns), Some(rows)) = (list("columns"), list("rows")) else {
            return Err(ApiError::invalid_response("the reply holds no table"));
        };
        let place = |name: &str| columns.iter().position(|column| column == name);
        let (low, high) = (place("low"), place("high"));
        let (added, removed) = (place("added"), place("removed"));
        let read = |row: &Value| {
            let figure = |at: Option<usize>| row.get(at?)?.as_f64().filter(|x| x.is_finite());
            let amount = |at| figure(at).filter(|amount| *amount >= 0.0);
            let row = ProfileRow {
                low: figure(low)?,
                high: figure(high)?,
                added: amount(added)?,
                removed: amount(removed)?,
            };
            (row.low < row.high).then_some(row)
        };
        Ok(Self {
            stale: stale(reply),
            coin: string(reply, "coin").unwrap_or_default(),
            covered_from: number(reply, "coveredFrom"),
            skipped: number(reply, "skippedSteps").unwrap_or_default(),
            net: number(reply, "net"),
            rows: rows.iter().filter_map(read).collect(),
        })
    }
}

impl Ferris {
    /// The open interest by price `asked` for.
    pub fn oi_profile_query(&self, asked: &ProfileAsked) -> QuerySpec<Profile> {
        let ProfileAsked {
            market_id,
            from,
            to,
            rows,
        } = asked;
        let to = to.map_or_else(String::new, |to| format!("&to={to:.0}"));
        let market = encoded(market_id);
        let path =
            format!("/v1/recorder/oi-profile?marketId={market}&from={from:.0}{to}&rows={rows}");
        self.get_query(
            format!("ferris:recorder:oi-profile:{path}"),
            Ok(path),
            Profile::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: market_id.clone(),
            detail: "Open interest by price".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_is_read_by_its_columns_names() {
        // The contract's example, its columns in another order and with rows
        // that lack something.
        let reply = json!({
            "source": "ferris", "recordedAt": 1_798_340_820_000_u64, "stale": false,
            "coin": "BTC", "coveredFrom": 1_797_735_600_000_u64, "skippedSteps": 3, "net": 1240.5,
            "columns": ["added", "low", "high", "note", "removed"],
            "rows": [[310.2, 49100, 49150, "", 122.9], [95.0, 49150, 49200, "", 401.7],
                     [null, 49200, 49250, "", 1.0], [1.0, 49250, 49250, "", 1.0], "no row"],
        });
        let profile = Profile::read(&reply).unwrap();
        let row = |low, high, added, removed| ProfileRow {
            low,
            high,
            added,
            removed,
        };
        assert_eq!(
            profile.rows,
            [
                row(49_100.0, 49_150.0, 310.2, 122.9),
                row(49_150.0, 49_200.0, 95.0, 401.7),
            ]
        );
        assert_eq!((profile.net, profile.skipped), (Some(1240.5), 3.0));
        assert_eq!(profile.covered_from, Some(1_797_735_600_000.0));

        // Nothing recorded of the stretch is no failure.
        let none = json!({ "coveredFrom": null, "columns": ["low"], "rows": [] });
        assert_eq!(Profile::read(&none).unwrap().covered_from, None);
        assert!(Profile::read(&json!({ "net": 1 })).is_err());
    }
}
