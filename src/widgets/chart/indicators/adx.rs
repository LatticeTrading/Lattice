//! The average directional index (Wilder's): how much of the bars' recent
//! ranges went one way, whichever it was.
//!
//! A bar moved up by how far its high is over the one before's, and down
//! by how far its low is under it; only the larger counts, where it is
//! more than nothing. Both, smoothed as Wilder did
//! ([`supertrend::smoothed`]) and taken over the smoothed true range, are
//! the two directions, +DI and -DI, in hundredths, from bar `length` on.
//! The index is Wilder's average of how far they are apart as a share of
//! their sum, in hundredths, from bar `2 * length - 1` on.
//!
//! Bars that never moved have no direction, and add nothing to the index.

use super::{series::Line, supertrend};
use crate::data::ferris::Candle;

/// The level a market is said to be trending above.
pub(super) const LINES: [f64; 1] = [25.0];

/// Its lines over `bars` (oldest first): the index, then the two
/// directions, up in the rising bars' color and down in the falling ones'.
pub(super) fn lines(bars: &[Candle], length: usize) -> Vec<Line> {
    let length = length.max(1);
    let moves = |way: fn(&Candle, &Candle) -> (f64, f64)| {
        let moved = bars.windows(2).map(move |pair| {
            let (this, other) = way(&pair[0], &pair[1]);
            if this > other && this > 0.0 {
                this
            } else {
                0.0
            }
        });
        supertrend::smoothed(moved, length)
    };
    let up = |before: &Candle, bar: &Candle| (bar.high - before.high, before.low - bar.low);
    let down = |before: &Candle, bar: &Candle| (before.low - bar.low, bar.high - before.high);
    let ranges = (1..bars.len()).map(|at| supertrend::true_range(bars, at));
    let ranges = supertrend::smoothed(ranges, length);
    let share = |moved: Vec<f64>| -> Vec<f64> {
        let shares = moved.iter().zip(&ranges);
        // Over no range there is no direction, which is no number.
        shares.map(|(moved, range)| 100.0 * moved / range).collect()
    };
    let (up, down) = (share(moves(up)), share(moves(down)));
    let apart = up.iter().zip(&down).map(|(up, down)| match up + down {
        both if both > 0.0 => 100.0 * (up - down).abs() / both,
        _ => 0.0,
    });
    let index = supertrend::smoothed(apart, length);
    vec![
        Line::from(2 * length - 1, index),
        Line::from(length, up).sided(true).named("+DI"),
        Line::from(length, down).sided(false).named("-DI"),
    ]
}
