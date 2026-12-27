//! The Open Orders' settings, saved in its tab's record:
//!
//! - `account` or `accounts`: the accounts it follows besides the connected
//!   wallet's (what every widget that shows accounts saves: [`Watched`]);
//! - `showWallet`: `false` leaves the connected wallet's own orders out;
//! - `confirmCancelAll`: `false` cancels every order at the first press of
//!   `Cancel all` (asked again in place while left out);
//! - `linkColor`: the link color its markets are sent to.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a member of the wrong type is its default.

use serde::Serialize;
use serde_json::Value;

use crate::{
    link::{LinkColor, WidgetLink},
    widgets::common::accounts::{AccountSettings, Watched},
};

/// One Open Orders widget's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct OpenOrdersSettings {
    /// The accounts whose orders are listed to be read alone.
    #[serde(flatten)]
    watched: Watched,
    /// `Some(false)` leaves the connected wallet's orders out; `None` lists
    /// them.
    #[serde(rename = "showWallet", skip_serializing_if = "Option::is_none")]
    wallet: Option<bool>,
    /// `Some(false)` cancels every order at the first press; `None` asks
    /// again.
    #[serde(rename = "confirmCancelAll", skip_serializing_if = "Option::is_none")]
    confirm: Option<bool>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for OpenOrdersSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        let on = |name: &str| members.get(name).and_then(Value::as_bool).unwrap_or(true);
        Self {
            watched: Watched::read(&members),
            link: WidgetLink::read(&members),
            ..Self::default()
        }
        .with_wallet(on("showWallet"))
        .with_confirm(on("confirmCancelAll"))
    }
}

impl AccountSettings for OpenOrdersSettings {
    const TEST_ID: &'static str = "open-orders";

    fn watched(&self) -> &Watched {
        &self.watched
    }

    fn with_watched(mut self, watched: Watched) -> Self {
        self.watched = watched;
        self
    }
}

impl OpenOrdersSettings {
    /// Whether the connected wallet's own orders are listed.
    pub fn wallet(&self) -> bool {
        self.wallet.unwrap_or(true)
    }

    /// These settings listing the connected wallet's own orders, or not.
    #[must_use]
    pub fn with_wallet(mut self, wallet: bool) -> Self {
        self.wallet = (!wallet).then_some(false);
        self
    }

    /// Whether cancelling every order is asked for again before it is done.
    pub fn confirm(&self) -> bool {
        self.confirm.unwrap_or(true)
    }

    /// These settings asking again (or not) before every order is cancelled.
    #[must_use]
    pub fn with_confirm(mut self, confirm: bool) -> Self {
        self.confirm = (!confirm).then_some(false);
        self
    }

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
