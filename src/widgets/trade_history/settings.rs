//! The Trade History's settings, saved in its tab's record: the accounts it
//! watches (`account` or `accounts`, what every widget that shows
//! accounts saves: [`Watched`]), left out while it watches none, and
//! `linkColor` (the link color its markets are sent to), left out while it
//! is the default one; both read leniently.

use serde::Serialize;
use serde_json::Value;

use crate::{
    link::{LinkColor, WidgetLink},
    widgets::common::accounts::{AccountSettings, Watched},
};

/// One Trade History's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct TradeHistorySettings {
    /// The accounts whose trades show.
    #[serde(flatten)]
    watched: Watched,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for TradeHistorySettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        Self {
            watched: Watched::read(&members),
            link: WidgetLink::read(&members),
        }
    }
}

impl TradeHistorySettings {
    /// The link color its markets are sent to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}

impl AccountSettings for TradeHistorySettings {
    const TEST_ID: &'static str = "trade-history";

    fn watched(&self) -> &Watched {
        &self.watched
    }

    fn with_watched(mut self, watched: Watched) -> Self {
        self.watched = watched;
        self
    }
}
