//! Volume: what traded in each bar, as a column a bucket of the plot from
//! nothing up, in the rising bars' color where the bucket closed at or
//! above its open and the falling ones' where it closed under it.
//!
//! A column is what traded in every bar the plot merged into its bucket.
//! Over the bars it stands along the bottom of the plot's area on a scale
//! of its own; in a pane it fills the pane.
//!
//! A chart with no volume says so in the indicator's row and draws no
//! column: a tick chart, whose points are single trades and not bars that
//! rose or fell, and a market whose venue sends none.

use super::{
    Over,
    series::{Columns, Line, Note, Output},
};
use crate::{data::ferris::Candle, format::reaches};

/// What a row says of a market whose venue sends no volume: Volume's, and
/// that of an anchored average, which weighs what traded.
pub(super) const NO_VOLUME: &str = "This market reports no volume";
/// What one says of the bars of two markets, whose volumes are not one.
pub(super) const OF_TWO: &str = "Not on a ratio or spread";
/// What its row says on a tick chart.
const ON_TICKS: &str = "No volume on a tick chart";

/// What traded in `bucket`; none where the venue sent none, or what is no
/// amount.
pub(super) fn of(bucket: &Candle) -> Option<f64> {
    bucket
        .volume
        .filter(|volume| volume.is_finite() && *volume >= 0.0)
}

/// What traded in `bar`, as an average weighs it or a sum adds it up: no
/// number where the venue sent none, so what it is in is none too.
pub(super) fn weight(bar: &Candle) -> f64 {
    of(bar).unwrap_or(f64::NAN)
}

/// [`weight`] of each of `bars`.
pub(super) fn weights(bars: &[Candle]) -> Vec<f64> {
    bars.iter().map(weight).collect()
}

/// Why nothing that takes in volume can be computed over `over`'s bars:
/// they are of two markets, or none of them has any. Nothing where some
/// has, or there is no bar yet.
pub(super) fn missing(over: &Over) -> Option<Note> {
    if over.pair {
        return Some(Note::Says(OF_TWO));
    }
    let none = !over.bars.is_empty() && over.bars.iter().all(|bar| of(bar).is_none());
    none.then_some(Note::Says(NO_VOLUME))
}

/// Its columns over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over) -> Output {
    let note = if over.ticks {
        Some(Note::Says(ON_TICKS))
    } else {
        missing(over)
    };
    match note {
        Some(note) => note.into(),
        None => Output {
            columns: Some(Columns::summed(Line::from(0, weights(over.bars)))),
            ..Output::default()
        },
    }
}

/// The sizes [`text`] counts in, smallest first: each one's size, letter
/// and decimals.
const UNITS: [(f64, &str, usize); 4] =
    [(1e3, "k", 1), (1e6, "M", 2), (1e9, "B", 2), (1e12, "T", 2)];

/// An amount traded as it is written: thousands to trillions short
/// (`19.3k`, `1.25M`, `1.25B`), smaller ones with the decimals that tell
/// them apart. One that would round to the next step is written as that
/// one is (`1.00B`, not `1000.00M`; `1.0k`, not `1000.00`; `1.00`, not
/// `1.0000`). One under nothing (a running sum) is written as its size is,
/// after a minus sign.
pub(super) fn text(volume: f64) -> String {
    match volume {
        under if under < 0.0 => format!("-{}", text(-under)),
        large if reaches(large, 1_000.0, 2) => {
            let (size, letter, places) = UNITS
                .into_iter()
                .find(|&(size, _, places)| !reaches(large / size, 1_000.0, places as i32))
                .unwrap_or(UNITS[UNITS.len() - 1]);
            format!("{:.places$}{letter}", large / size)
        }
        small if reaches(small, 1.0, 4) => format!("{small:.2}"),
        tiny => format!("{tiny:.4}"),
    }
}
