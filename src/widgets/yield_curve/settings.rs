//! The Yield Curve's settings, saved in its tab's record:
//!
//! - `compare`: how long ago the curve it is compared with is of (`7d`,
//!   `90d`, `365d`); a month while left out;
//! - `real`: `true` draws the real curve too;
//! - `showGrid`: `false` hides the grid.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use serde::Serialize;
use serde_json::Value;

use crate::widgets::common::{
    choice::{self, Choice, Offer, save},
    latest::Since,
};

/// One Yield Curve's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct YieldCurveSettings {
    /// `None` is a month.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    compare: Option<Since>,
    /// `Some(true)` draws the real curve; `None` does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    real: Option<bool>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for YieldCurveSettings {
    fn from(value: Value) -> Self {
        let switch = |name: &str, default| {
            let saved = value.get(name).and_then(Value::as_bool);
            saved.unwrap_or(default)
        };
        Self::default()
            .with_compare(choice::read(&value, "compare", Since::DEFAULT))
            .with_real(switch("real", false))
            .with_grid(switch("showGrid", true))
    }
}

/// What to compare with, as the plot's badge and the panel's row pick it.
pub(super) const COMPARE: Offer<YieldCurveSettings, Since> = Offer {
    name: "Compare with",
    choices: Since::ALL,
    read: YieldCurveSettings::compare,
    write: YieldCurveSettings::with_compare,
};

impl YieldCurveSettings {
    /// How long ago the curve it is compared with is of.
    pub fn compare(&self) -> Since {
        self.compare.unwrap_or(Since::DEFAULT)
    }

    #[must_use]
    pub fn with_compare(mut self, since: Since) -> Self {
        self.compare = choice::kept(since, Since::DEFAULT);
        self
    }

    /// Whether the real curve is drawn too.
    pub fn real(&self) -> bool {
        self.real.unwrap_or(false)
    }

    #[must_use]
    pub fn with_real(mut self, drawn: bool) -> Self {
        self.real = drawn.then_some(true);
        self
    }

    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    #[must_use]
    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }
}
