//! The Open Orders' settings, saved in its tab's record:
//!
//! - `confirmCancelAll`: `false` cancels every order at the first press of
//!   `Cancel all` (asked again in place while left out);
//! - `linkColor`: the link color its markets are sent to.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a member of the wrong type is its default.

use serde::Serialize;
use serde_json::Value;

use crate::link::{LinkColor, WidgetLink};

/// One Open Orders widget's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct OpenOrdersSettings {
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
        let confirm = members.get("confirmCancelAll").and_then(Value::as_bool);
        Self::default()
            .with_confirm(confirm.unwrap_or(true))
            .with_link(WidgetLink::read(&members).color)
    }
}

impl OpenOrdersSettings {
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
