//! The PnL Calendar's settings, saved in its tab's record: the accounts it
//! watches (`account` or `accounts`, what every widget that shows
//! accounts saves: [`Watched`]), left out while it watches none and read
//! leniently. The month it shows is not saved: a calendar opens on today's.

use serde::Serialize;
use serde_json::Value;

use crate::widgets::common::accounts::{AccountSettings, Watched};

/// One PnL Calendar's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct PnlCalendarSettings {
    /// The accounts whose days show.
    #[serde(flatten)]
    watched: Watched,
}

impl From<Value> for PnlCalendarSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        Self {
            watched: Watched::read(&members),
        }
    }
}

impl AccountSettings for PnlCalendarSettings {
    const TEST_ID: &'static str = "pnl-calendar";

    fn watched(&self) -> &Watched {
        &self.watched
    }

    fn with_watched(mut self, watched: Watched) -> Self {
        self.watched = watched;
        self
    }
}
