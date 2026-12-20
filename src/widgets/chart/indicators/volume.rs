//! Volume: what traded in each bar, as a column a bucket of the plot from
//! nothing up, in the rising bars' color where the bucket closed at or
//! above its open and the falling ones' where it closed under it.
//!
//! It is read from the scene's buckets, not computed over the series: a
//! column is what traded in every bar the plot merged into its bucket, as
//! the plot summed it. Over the bars it stands along the bottom of the
//! plot's area on a scale of its own; in a pane it fills the pane.
//!
//! A chart with no volume says so in the indicator's row and draws no
//! column: a tick chart, whose points are single trades and not bars that
//! rose or fell, and a market whose venue sends none.

use super::series::Columns;
use crate::{data::ferris::Candle, format::compact_count};

/// Its columns.
pub(super) const COLUMNS: Columns = Columns {
    of,
    missing: "No volume from this market",
    on_ticks: Some("No volume on a tick chart"),
};

/// What traded in `bucket`; none where the venue sent none, or what is no
/// amount.
fn of(bucket: &Candle) -> Option<f64> {
    bucket
        .volume
        .filter(|volume| volume.is_finite() && *volume >= 0.0)
}

/// An amount traded as it is written: thousands and millions short
/// (`19.3k`, `1.25M`), smaller ones with the decimals that tell them
/// apart.
pub(super) fn text(volume: f64) -> String {
    match volume {
        large if large >= 1_000.0 => compact_count(large),
        small if small >= 1.0 => format!("{small:.2}"),
        tiny => format!("{tiny:.4}"),
    }
}
