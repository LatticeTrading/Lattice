//! The Bitcoin Mining's settings, saved in its tab's record:
//!
//! - `period`: the stretch of time plotted (`"3m"`, `"3y"`, `"all"`; a
//!   year while left out);
//! - `measure`: what is plotted (`"difficulty"`, `"revenue"`, `"fees"`,
//!   `"feeShare"`; the hashrate while left out);
//! - `showEpoch`: the figures under the plot, shown while left out: the
//!   difficulty epoch's, or beside what miners earn, theirs of a day;
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::bitcoin::{MiningSeries, Period},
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
    /// What a block earns its miner: the subsidy and the fees.
    Revenue,
    /// The fees in a block.
    Fees,
    /// The fees' part of what a block earns.
    FeeShare,
}

impl Measure {
    /// The history it is read from.
    pub fn series(self) -> MiningSeries {
        match self {
            Self::Hashrate | Self::Difficulty => MiningSeries::Hashrate,
            Self::Revenue | Self::Fees | Self::FeeShare => MiningSeries::Revenue,
        }
    }
}

impl Choice for Measure {
    const ALL: &'static [Self] = &[
        Self::Hashrate,
        Self::Difficulty,
        Self::Revenue,
        Self::Fees,
        Self::FeeShare,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Hashrate => "hashrate",
            Self::Difficulty => "difficulty",
            Self::Revenue => "revenue",
            Self::Fees => "fees",
            Self::FeeShare => "feeShare",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Hashrate => "Hashrate",
            Self::Difficulty => "Difficulty",
            Self::Revenue => "Miner Revenue",
            Self::Fees => "Fees",
            Self::FeeShare => "Fee Share",
        }
    }
}

/// One Bitcoin Mining's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinHashrateSettings {
    /// The period (a year while left out), the measure (the hashrate) and
    /// the grid.
    #[serde(flatten)]
    picked: Picked<Measure>,
    /// `Some(false)` hides the figures under the plot; `None` shows them.
    #[serde(rename = "showEpoch", skip_serializing_if = "Option::is_none")]
    show_figures: Option<bool>,
}

impl From<Value> for BitcoinHashrateSettings {
    fn from(value: Value) -> Self {
        let figures = value.get("showEpoch").and_then(Value::as_bool);
        Self::default()
            .with_saved(&value)
            .with_figures(figures.unwrap_or(true))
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
    /// Whether the measure's figures show under the plot.
    pub fn figures(&self) -> bool {
        self.show_figures.unwrap_or(true)
    }

    /// Whether the figures of `series` show under the plot: only one
    /// series' do, those of the measure plotted.
    pub fn figures_of(&self, series: MiningSeries) -> bool {
        self.figures() && self.measure().series() == series
    }

    #[must_use]
    pub fn with_figures(mut self, shown: bool) -> Self {
        self.show_figures = (!shown).then_some(false);
        self
    }
}
