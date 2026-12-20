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

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::bitcoin::Period,
    widgets::common::bitcoin::{Choice, hashrate, save_period, saved_period, short},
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
    /// Both, in the order the controls list them.
    pub const ALL: [Self; 2] = [Self::Hashrate, Self::Difficulty];
    /// The one plotted until told otherwise.
    pub const DEFAULT: Self = Self::Hashrate;

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Hashrate => "hashrate",
            Self::Difficulty => "difficulty",
        }
    }

    /// What the controls call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hashrate => "Hashrate",
            Self::Difficulty => "Difficulty",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|measure| measure.id() == id)
    }

    /// Both as choices of the controls.
    pub fn choices() -> Vec<Choice> {
        Self::ALL
            .into_iter()
            .map(|measure| Choice {
                id: measure.id(),
                label: measure.label(),
            })
            .collect()
    }

    /// A figure of it: a hashrate with its unit (`921.8 EH/s`), a
    /// difficulty in short (`134.7T`).
    pub fn written(self, value: f64) -> String {
        match self {
            Self::Hashrate => hashrate(value),
            Self::Difficulty => short(value),
        }
    }
}

fn save_measure<S: Serializer>(
    measure: &Option<Measure>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match measure {
        Some(measure) => serializer.serialize_str(measure.id()),
        None => serializer.serialize_none(),
    }
}

/// One Bitcoin Hashrate's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinHashrateSettings {
    /// `None` is a year.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_period"
    )]
    period: Option<Period>,
    /// `None` is the hashrate.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_measure"
    )]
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
            .with_period(saved_period(&value, &Period::HASHRATE).unwrap_or(DEFAULT_PERIOD))
            .with_measure(
                value
                    .get("measure")
                    .and_then(Value::as_str)
                    .and_then(Measure::from_id)
                    .unwrap_or(Measure::DEFAULT),
            )
            .with_epoch(switch("showEpoch"))
            .with_grid(switch("showGrid"))
    }
}

impl BitcoinHashrateSettings {
    /// The stretch of time plotted.
    pub fn period(&self) -> Period {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    /// These settings plotting `period`; one the hashrate does not take is
    /// the default.
    #[must_use]
    pub fn with_period(mut self, period: Period) -> Self {
        let offered = Period::HASHRATE.contains(&period);
        self.period = (offered && period != DEFAULT_PERIOD).then_some(period);
        self
    }

    /// What is plotted.
    pub fn measure(&self) -> Measure {
        self.measure.unwrap_or(Measure::DEFAULT)
    }

    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = (measure != Measure::DEFAULT).then_some(measure);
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
