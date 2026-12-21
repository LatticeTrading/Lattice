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

use super::series::Note;
use crate::data::ferris::Candle;

/// What a row says of a market whose venue sends no volume: Volume's, and
/// that of an anchored average, which weighs what traded.
pub(super) const NO_VOLUME: &str = "This market reports no volume";
/// What its row says on a tick chart.
const ON_TICKS: &str = "No volume on a tick chart";

/// What traded in `bucket`; none where the venue sent none, or what is no
/// amount.
pub(super) fn of(bucket: &Candle) -> Option<f64> {
    bucket
        .volume
        .filter(|volume| volume.is_finite() && *volume >= 0.0)
}

/// Why it shows nothing of `bars` (oldest first; a tick chart's points
/// where `ticks` says so): on a tick chart, and where none of the bars
/// has volume. Nothing where it shows some, or has no bar yet.
pub(super) fn note(bars: &[Candle], ticks: bool) -> Option<Note> {
    if ticks {
        return Some(Note::Says(ON_TICKS));
    }
    let none = !bars.is_empty() && bars.iter().all(|bar| of(bar).is_none());
    none.then_some(Note::Says(NO_VOLUME))
}

/// The sizes [`text`] counts in, smallest first: each one's size, letter
/// and decimals.
const UNITS: [(f64, &str, usize); 4] =
    [(1e3, "k", 1), (1e6, "M", 2), (1e9, "B", 2), (1e12, "T", 2)];

/// An amount traded as it is written: thousands to trillions short
/// (`19.3k`, `1.25M`, `1.25B`), smaller ones with the decimals that tell
/// them apart. One that would round to a thousand of its size is written
/// in the next (`1.00B`, not `1000.00M`).
pub(super) fn text(volume: f64) -> String {
    match volume {
        large if large >= 1_000.0 => {
            let (size, letter, places) = UNITS
                .into_iter()
                .find(|&(size, _, places)| {
                    let figures = 10_f64.powi(places as i32);
                    (large / size * figures).round() < 1_000.0 * figures
                })
                .unwrap_or(UNITS[UNITS.len() - 1]);
            format!("{:.places$}{letter}", large / size)
        }
        small if small >= 1.0 => format!("{small:.2}"),
        tiny => format!("{tiny:.4}"),
    }
}
