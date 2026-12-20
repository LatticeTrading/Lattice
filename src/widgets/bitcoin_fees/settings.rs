//! The Bitcoin Fees' settings, saved in its tab's record:
//!
//! - `showBlocks`: the projected blocks under the rates and the backlog,
//!   shown while left out.
//!
//! It is left out of the saved form while it holds its default, and read
//! leniently: a switch that is not a boolean is on.

use serde::Serialize;
use serde_json::Value;

/// One Bitcoin Fees' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinFeesSettings {
    /// `Some(false)` hides the projected blocks; `None` shows them.
    #[serde(rename = "showBlocks", skip_serializing_if = "Option::is_none")]
    show_blocks: Option<bool>,
}

impl From<Value> for BitcoinFeesSettings {
    fn from(value: Value) -> Self {
        Self::default().with_blocks(
            value
                .get("showBlocks")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        )
    }
}

impl BitcoinFeesSettings {
    /// Whether the projected blocks show.
    pub fn blocks(&self) -> bool {
        self.show_blocks.unwrap_or(true)
    }

    #[must_use]
    pub fn with_blocks(mut self, shown: bool) -> Self {
        self.show_blocks = (!shown).then_some(false);
        self
    }
}
