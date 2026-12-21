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

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::bitcoin::{MempoolPoint, Period},
    widgets::common::{
        bitcoin::{count, fee_rate_unit, vsize},
        choice::{self, Choice, Offer, save},
    },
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
    /// The one plotted until told otherwise.
    pub const DEFAULT: Self = Self::Backlog;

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

impl Choice for Measure {
    const ALL: &'static [Self] = &[Self::Backlog, Self::Count, Self::Inflow, Self::MinFee];

    fn id(self) -> &'static str {
        match self {
            Self::Backlog => "vsize",
            Self::Count => "count",
            Self::Inflow => "inflow",
            Self::MinFee => "minFee",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Count => "Transactions",
            Self::Inflow => "Inflow",
            Self::MinFee => "Min Fee",
        }
    }
}

/// One Bitcoin Mempool's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinMempoolSettings {
    /// `None` is a day.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    period: Option<Period>,
    /// `None` is the backlog.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    measure: Option<Measure>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for BitcoinMempoolSettings {
    fn from(value: Value) -> Self {
        Self::default()
            .with_period(choice::read(&value, "period", DEFAULT_PERIOD))
            .with_measure(choice::read(&value, "measure", Measure::DEFAULT))
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

/// The settings' choices as the controls pick them: of the periods, the
/// ones the mempool's history takes.
pub(super) const PERIOD: Offer<BitcoinMempoolSettings, Period> = Offer {
    name: "Period",
    choices: &Period::MEMPOOL,
    read: BitcoinMempoolSettings::period,
    write: BitcoinMempoolSettings::with_period,
};
pub(super) const MEASURE: Offer<BitcoinMempoolSettings, Measure> = Offer {
    name: "Measure",
    choices: Measure::ALL,
    read: BitcoinMempoolSettings::measure,
    write: BitcoinMempoolSettings::with_measure,
};

impl BitcoinMempoolSettings {
    /// The stretch of time plotted.
    pub fn period(&self) -> Period {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    /// These settings plotting `period`; one the mempool's history does
    /// not take is the default.
    #[must_use]
    pub fn with_period(mut self, period: Period) -> Self {
        self.period =
            choice::kept(period, DEFAULT_PERIOD).filter(|period| PERIOD.choices.contains(period));
        self
    }

    /// What is plotted of the mempool.
    pub fn measure(&self) -> Measure {
        self.measure.unwrap_or(Measure::DEFAULT)
    }

    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = choice::kept(measure, Measure::DEFAULT);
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
