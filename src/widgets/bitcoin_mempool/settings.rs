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
        bitcoin::period_plot::{PeriodSettings, Picked},
        choice::Choice,
    },
};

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
    /// What `point` says of it.
    pub fn of(self, point: &MempoolPoint) -> Option<f64> {
        match self {
            Self::Backlog => point.vsize,
            Self::Count => point.count,
            Self::Inflow => point.inflow,
            Self::MinFee => point.min_fee,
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
    /// The period (a day while left out), the measure (the backlog) and
    /// the grid.
    #[serde(flatten)]
    picked: Picked<Measure>,
}

impl From<Value> for BitcoinMempoolSettings {
    fn from(value: Value) -> Self {
        Self::default().with_saved(&value)
    }
}

impl PeriodSettings for BitcoinMempoolSettings {
    type Measure = Measure;

    const TEST_ID: &'static str = "bitcoin-mempool";
    const PERIODS: &'static [Period] = &Period::MEMPOOL;
    const DEFAULT_PERIOD: Period = Period::H24;
    const DEFAULT_MEASURE: Measure = Measure::Backlog;

    fn picked(&self) -> &Picked<Measure> {
        &self.picked
    }

    fn with_picked(mut self, picked: Picked<Measure>) -> Self {
        self.picked = picked;
        self
    }
}
