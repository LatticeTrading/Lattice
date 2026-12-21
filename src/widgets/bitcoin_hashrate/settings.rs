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
        bitcoin::{hashrate, short},
        choice::{self, Choice, Offer, save},
    },
};

/// The period plotted until told otherwise.
pub(crate) const DEFAULT_PERIOD: Period = Period::Y1;

/// What is plotted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Measure {
    /// The network's hashrate, a point a day.
    Hashrate,
    /// The difficulty, which moves at a retarget.
    Difficulty,
}

impl Measure {
    /// The one plotted until told otherwise.
    pub const DEFAULT: Self = Self::Hashrate;

    /// A figure of it: a hashrate with its unit (`921.8 EH/s`), a
    /// difficulty in short (`134.7T`).
    pub fn written(self, value: f64) -> String {
        match self {
            Self::Hashrate => hashrate(value),
            Self::Difficulty => short(value),
        }
    }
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
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    period: Option<Period>,
    /// `None` is the hashrate.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    measure: Option<Measure>,
    /// `Some(false)` hides the epoch's figures; `None` shows them.
    #[serde(rename = "showEpoch", skip_serializing_if = "Option::is_none")]
    show_epoch: Option<bool>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for BitcoinHashrateSettings {
    fn from(value: Value) -> Self {
        let switch = |name: &str| value.get(name).and_then(Value::as_bool).unwrap_or(true);
        Self::default()
            .with_period(choice::read(&value, "period", DEFAULT_PERIOD))
            .with_measure(choice::read(&value, "measure", Measure::DEFAULT))
            .with_epoch(switch("showEpoch"))
            .with_grid(switch("showGrid"))
    }
}

/// The settings' choices as the controls pick them: of the periods, the
/// ones the hashrate takes.
pub(super) const PERIOD: Offer<BitcoinHashrateSettings, Period> = Offer {
    name: "Period",
    choices: &Period::HASHRATE,
    read: BitcoinHashrateSettings::period,
    write: BitcoinHashrateSettings::with_period,
};
pub(super) const MEASURE: Offer<BitcoinHashrateSettings, Measure> = Offer {
    name: "Measure",
    choices: Measure::ALL,
    read: BitcoinHashrateSettings::measure,
    write: BitcoinHashrateSettings::with_measure,
};

impl BitcoinHashrateSettings {
    /// The stretch of time plotted.
    pub fn period(&self) -> Period {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    /// These settings plotting `period`; one the hashrate does not take is
    /// the default.
    #[must_use]
    pub fn with_period(mut self, period: Period) -> Self {
        self.period =
            choice::kept(period, DEFAULT_PERIOD).filter(|period| PERIOD.choices.contains(period));
        self
    }

    /// What is plotted.
    pub fn measure(&self) -> Measure {
        self.measure.unwrap_or(Measure::DEFAULT)
    }

    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = choice::kept(measure, Measure::DEFAULT);
        self
    }

    /// Whether the epoch's figures show under the plot.
    pub fn epoch(&self) -> bool {
        self.show_epoch.unwrap_or(true)
    }

    #[must_use]
    pub fn with_epoch(mut self, shown: bool) -> Self {
        self.show_epoch = (!shown).then_some(false);
        self
    }

    /// Whether the plot draws its grid.
    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    #[must_use]
    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }
}
