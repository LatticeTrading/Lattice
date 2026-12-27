//! The Bitcoin Mempool's session: its history's watch and its plot, which
//! are the shared ones of a measure over a period ([`PeriodPlot`]), of
//! what [`Measure`] states here.
//!
//! - The history of a period is one watched request, shared with every
//!   widget plotting the same period and asked again while watched: every
//!   minute over two hours or a day, every ten minutes over longer. The
//!   watch follows the settings: another period is watched before the last
//!   one is let go.
//! - Every measure is read from the one reply.
//! - The plot is made again while the widget shows; a hidden one keeps its
//!   watch and draws nothing.

use super::settings::Measure;
use crate::{
    data::{
        ferris::{
            Candle, Credit, Ferris,
            bitcoin::{MempoolHistory, Period},
        },
        net::Watch,
    },
    widgets::common::{
        bitcoin::{
            count, fee_rate_unit,
            period_plot::{PeriodMeasure, PeriodPlot},
            vsize,
        },
        plot,
    },
};

/// What the plot says in its middle while it has no point: asked for, not
/// answered; answered with none; and not answered at all.
pub(super) const LOADING: &str = "Loading mempool history…";
pub(super) const EMPTY: &str = "No mempool history for this period.";
pub(super) const UNAVAILABLE: &str = "Mempool history unavailable.";

impl PeriodMeasure for Measure {
    type History = MempoolHistory;
    /// One reply carries every measure.
    type Request = ();

    /// A backlog that grew is not a gain: the change has no color.
    const GAINS: bool = false;

    fn request(self) {}

    fn says(self) -> [&'static str; 3] {
        [LOADING, UNAVAILABLE, EMPTY]
    }

    fn watch(ferris: &Ferris, (): (), period: Period) -> Watch<MempoolHistory> {
        ferris.watch_bitcoin_mempool_history(period)
    }

    fn credit(history: &MempoolHistory) -> &Credit {
        &history.credit
    }

    /// A bar a point that says it.
    fn bars(self, history: &MempoolHistory) -> Vec<Candle> {
        plot::bars_of(
            history
                .points
                .iter()
                .filter_map(|point| Some((point.time_ms, self.of(point)?))),
        )
    }

    fn written(self, value: f64) -> String {
        match self {
            Self::Backlog => vsize(value),
            Self::Count => format!("{} txs", count(value)),
            Self::Inflow => format!("{} vB/s", count(value)),
            Self::MinFee => fee_rate_unit(value),
        }
    }
}

/// A Bitcoin Mempool's session state: its history's watch, and its plot
/// with what its view says of the period plotted.
pub(crate) type BitcoinMempoolSession = PeriodPlot<Measure>;
