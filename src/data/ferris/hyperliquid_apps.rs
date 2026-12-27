//! The apps people trade on Hyperliquid through, by the fees each adds to
//! their orders (its builder code), through Ferris: `GET
//! /v1/hyperliquid/apps?days=` ([`Apps`]).
//!
//! Hyperliquid publishes a day's trades of each app about two days later.
//! Ferris reads them once a day for the apps whose address it knows, and
//! keeps the days' totals: an app nobody told it of is in none of them, and
//! while it still fetches the past it has fewer days than were asked for
//! ([`Apps::days_stored`]).
//!
//! Units: volumes and fees are US dollars, `sharePercent` is in percent
//! (`2.25`), `feeBps` in basis points; wallets are counted a day and
//! averaged over longer. A row counts one side of a trade, so a share is of
//! twice what Hyperliquid traded; Ferris sends none until it knows that of
//! every day asked for. A reply is read member by member: a figure of the
//! wrong type is none, never zero, and a row without a name is left out.

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris,
    rankings::{SITE, VENUE},
    reply::{number, string},
};
use crate::data::net::{ApiError, Subject, Watch};

/// How often a watched reply is asked again: another day comes once a day,
/// the past a few days an hour. And how soon after a failure.
pub const REFRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(60);

/// The days a reply is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Days {
    One,
    Seven,
    Thirty,
}

impl Days {
    /// Every one the route takes.
    pub const ALL: [Self; 3] = [Self::One, Self::Seven, Self::Thirty];

    pub fn count(self) -> u32 {
        match self {
            Self::One => 1,
            Self::Seven => 7,
            Self::Thirty => 30,
        }
    }
}

/// An app, and what was traded through it.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub volume: Option<f64>,
    /// Its volume over as many days before.
    pub previous_volume: Option<f64>,
    /// Its part of Hyperliquid's volume, in percent.
    pub share_percent: Option<f64>,
    /// What it charged on top of Hyperliquid's fees.
    pub fees: Option<f64>,
    /// The same of its volume, in basis points.
    pub fee_bps: Option<f64>,
    /// The wallets that traded through it a day.
    pub wallets: Option<f64>,
    /// The part of its volume on the exchanges others built on Hyperliquid.
    pub builder_volume: Option<f64>,
}

impl App {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            name: string(value, "name")?,
            volume: amount(value, "volumeUsd"),
            previous_volume: amount(value, "previousVolumeUsd"),
            share_percent: amount(value, "sharePercent"),
            fees: amount(value, "feesUsd"),
            fee_bps: amount(value, "feeBps"),
            wallets: amount(value, "walletsPerDay"),
            builder_volume: amount(value, "builderDexVolumeUsd"),
        })
    }

    /// How far its volume moved from the days before, as a fraction;
    /// nothing after days without any.
    pub fn change(&self) -> Option<f64> {
        let before = self.previous_volume.filter(|before| *before > 0.0)?;
        Some(self.volume? / before - 1.0)
    }

    /// The part of its volume on the exchanges others built, as a fraction.
    pub fn builder_part(&self) -> Option<f64> {
        let volume = self.volume.filter(|volume| *volume > 0.0)?;
        Some(self.builder_volume? / volume)
    }
}

/// The apps over some days, as Ferris last had them.
#[derive(Clone, Debug, PartialEq)]
pub struct Apps {
    /// The apps, the one most was traded through first.
    pub apps: Vec<App>,
    /// The days asked for, and how many Ferris has of all it fetches.
    pub days: Option<f64>,
    pub days_stored: Option<f64>,
    /// When the first day began and the last one ended, in Unix
    /// milliseconds.
    pub from_ms: Option<f64>,
    pub to_ms: Option<f64>,
    /// `stale` here is a newest day more than three days old.
    pub credit: Credit,
}

impl Apps {
    /// The apps in `reply`; an error when it lists none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("apps")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no apps"))?;
        let mut apps: Vec<App> = rows.iter().filter_map(App::read).collect();
        // One without a volume after all that have one.
        let volume = |app: &App| app.volume.unwrap_or(-1.0);
        apps.sort_by(|a, b| volume(b).total_cmp(&volume(a)));
        Ok(Self {
            apps,
            days: amount(reply, "days"),
            days_stored: amount(reply, "daysStored"),
            from_ms: amount(reply, "from"),
            to_ms: amount(reply, "to"),
            credit: Credit::read(reply, &SITE),
        })
    }

    /// How many of how many days Ferris has, while it has not fetched as
    /// many as were asked for.
    pub fn fetching(&self) -> Option<(f64, f64)> {
        self.days_stored
            .zip(self.days)
            .filter(|(stored, asked)| stored < asked)
    }
}

/// [`number`] for what is counted: one below zero is no figure.
fn amount(value: &Value, name: &str) -> Option<f64> {
    number(value, name).filter(|number| *number >= 0.0)
}

impl Ferris {
    /// Watches the apps over `days`: one request for every widget showing
    /// the same, asked again every [`REFRESH`].
    pub fn watch_hyperliquid_apps(&self, days: Days) -> Watch<Apps> {
        let path = format!("/v1/hyperliquid/apps?days={}", days.count());
        let query = self
            .get_query(format!("ferris:{path}"), Ok(path), Apps::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .subject(Subject {
                exchange: VENUE.to_owned(),
                name: "Hyperliquid apps".to_owned(),
                detail: format!("Volume and fees · {}D", days.count()),
            });
        self.queries.watch(query)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn apps_read_by_volume_with_what_is_missing_missing() {
        let apps = Apps::read(&json!({
            "days": 7, "daysStored": 3, "from": 1000, "to": 2000,
            "apps": [
                { "name": "Quiet", "volumeUsd": null, "previousVolumeUsd": 5.0 },
                { "name": "Small", "volumeUsd": 50.0, "previousVolumeUsd": 0.0,
                  "builderDexVolumeUsd": 10.0 },
                { "id": "nameless", "volumeUsd": 900.0 },
                { "name": "Large", "volumeUsd": 150.0, "previousVolumeUsd": 100.0,
                  "feesUsd": -1.0, "sharePercent": "2" },
                { "name": "Idle", "volumeUsd": 0.0, "builderDexVolumeUsd": 0.0 },
            ],
        }))
        .unwrap();
        let names: Vec<&str> = apps.apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Large", "Small", "Idle", "Quiet"]);
        let [large, small, idle, quiet] = &apps.apps[..] else {
            panic!("four apps");
        };
        assert_eq!(large.change(), Some(0.5));
        assert_eq!((large.fees, large.share_percent), (None, None));
        // After no volume there is no saying how far it moved, and of none
        // no part is anywhere.
        assert_eq!((small.change(), small.builder_part()), (None, Some(0.2)));
        assert_eq!((idle.builder_part(), quiet.change()), (None, None));

        assert_eq!(apps.fetching(), Some((3.0, 7.0)));
        let whole = Apps::read(&json!({ "days": 1, "daysStored": 30, "apps": [] })).unwrap();
        assert_eq!(whole.fetching(), None);
        assert!(Apps::read(&json!({ "days": 7 })).is_err());
    }
}
