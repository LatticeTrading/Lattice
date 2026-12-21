//! The Bitcoin Hashrate's settings, saved in its tab's record:
//!
//! - `period`: the stretch of time plotted (`"3m"`, `"3y"`, `"all"`; a
//!   year while left out);
//! - `measure`: `"difficulty"` for the difficulty; the hashrate while left
//!   out;
//! - `showEpoch`: the difficulty epoch's figures under the plot, shown
//!   while left out;
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::bitcoin::Period,
    widgets::common::{
        bitcoin::period_plot::{PeriodSettings, Picked},
        choice::Choice,
    },
};

/// What is plotted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Measure {
    /// The network's hashrate, a point a day.
    Hashrate,
    /// The difficulty, which moves at a retarget.
    Difficulty,
}

impl Choice for Measure {
    const ALL: &'static [Self] = &[Self::Hashrate, Self::Difficulty];

    fn id(self) -> &'static str {
        match self {
            Self::Hashrate => "hashrate",
            Self::Difficulty => "difficulty",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Hashrate => "Hashrate",
            Self::Difficulty => "Difficulty",
        }
    }
}

/// One Bitcoin Hashrate's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinHashrateSettings {
    /// The period (a year while left out), the measure (the hashrate) and
    /// the grid.
    #[serde(flatten)]
    picked: Picked<Measure>,
    /// `Some(false)` hides the epoch's figures; `None` shows them.
    #[serde(rename = "showEpoch", skip_serializing_if = "Option::is_none")]
    show_epoch: Option<bool>,
}

impl From<Value> for BitcoinHashrateSettings {
    fn from(value: Value) -> Self {
        let epoch = value.get("showEpoch").and_then(Value::as_bool);
        Self::default()
            .with_saved(&value)
            .with_epoch(epoch.unwrap_or(true))
    }
}

impl PeriodSettings for BitcoinHashrateSettings {
    type Measure = Measure;

    const TEST_ID: &'static str = "bitcoin-hashrate";
    const PERIODS: &'static [Period] = &Period::HASHRATE;
    const DEFAULT_PERIOD: Period = Period::Y1;
    const DEFAULT_MEASURE: Measure = Measure::Hashrate;

    fn picked(&self) -> &Picked<Measure> {
        &self.picked
    }

    fn with_picked(mut self, picked: Picked<Measure>) -> Self {
        self.picked = picked;
        self
    }
}

impl BitcoinHashrateSettings {
    /// Whether the epoch's figures show under the plot.
    pub fn epoch(&self) -> bool {
        self.show_epoch.unwrap_or(true)
    }

    #[must_use]
    pub fn with_epoch(mut self, shown: bool) -> Self {
        self.show_epoch = (!shown).then_some(false);
        self
    }
}
