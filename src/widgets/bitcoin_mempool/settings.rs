//! The Bitcoin Mempool's settings, saved in its tab's record:
//!
//! - `period`: the stretch of time plotted (`"2h"`, `"1w"`, `"all"`; a day
//!   while left out);
//! - `measure`: what is plotted of the mempool (`"count"`, `"inflow"`,
//!   `"minFee"`; the backlog's size while left out);
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::bitcoin::{MempoolPoint, Period},
    widgets::common::bitcoin::{Choice, count, fee_rate_unit, save_period, saved_period, vsize},
};

/// The period plotted until told otherwise.
pub(crate) const DEFAULT_PERIOD: Period = Period::H24;

/// What is plotted of the mempool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Measure {
    /// The virtual size of everything waiting.
    Backlog,
    /// How many transactions wait.
    Count,
    /// What comes in, in virtual bytes a second.
    Inflow,
    /// The lowest fee rate the node accepts.
    MinFee,
}

impl Measure {
    /// Every measure, in the order the controls list them.
    pub const ALL: [Self; 4] = [Self::Backlog, Self::Count, Self::Inflow, Self::MinFee];
    /// The one plotted until told otherwise.
    pub const DEFAULT: Self = Self::Backlog;

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Backlog => "vsize",
            Self::Count => "count",
            Self::Inflow => "inflow",
            Self::MinFee => "minFee",
        }
    }

    /// What the controls call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Count => "Transactions",
            Self::Inflow => "Inflow",
            Self::MinFee => "Min Fee",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|measure| measure.id() == id)
    }

    /// Every measure as a choice of the controls.
    pub fn choices() -> Vec<Choice> {
        Self::ALL
            .into_iter()
            .map(|measure| Choice {
                id: measure.id(),
                label: measure.label(),
            })
            .collect()
    }

    /// What `point` says of it.
    pub fn of(self, point: &MempoolPoint) -> Option<f64> {
        match self {
            Self::Backlog => point.vsize,
            Self::Count => point.count,
            Self::Inflow => point.inflow,
            Self::MinFee => point.min_fee,
        }
    }

    /// A figure of it, with its unit.
    pub fn written(self, value: f64) -> String {
        match self {
            Self::Backlog => vsize(value),
            Self::Count => format!("{} txs", count(value)),
            Self::Inflow => format!("{} vB/s", count(value)),
            Self::MinFee => fee_rate_unit(value),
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

/// One Bitcoin Mempool's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinMempoolSettings {
    /// `None` is a day.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_period"
    )]
    period: Option<Period>,
    /// `None` is the backlog.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_measure"
    )]
    measure: Option<Measure>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for BitcoinMempoolSettings {
    fn from(value: Value) -> Self {
        Self::default()
            .with_period(saved_period(&value, &Period::MEMPOOL).unwrap_or(DEFAULT_PERIOD))
            .with_measure(
                value
                    .get("measure")
                    .and_then(Value::as_str)
                    .and_then(Measure::from_id)
                    .unwrap_or(Measure::DEFAULT),
            )
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

impl BitcoinMempoolSettings {
    /// The stretch of time plotted.
    pub fn period(&self) -> Period {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    /// These settings plotting `period`; one the mempool's history does
    /// not take is the default.
    #[must_use]
    pub fn with_period(mut self, period: Period) -> Self {
        let offered = Period::MEMPOOL.contains(&period);
        self.period = (offered && period != DEFAULT_PERIOD).then_some(period);
        self
    }

    /// What is plotted of the mempool.
    pub fn measure(&self) -> Measure {
        self.measure.unwrap_or(Measure::DEFAULT)
    }

    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = (measure != Measure::DEFAULT).then_some(measure);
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
