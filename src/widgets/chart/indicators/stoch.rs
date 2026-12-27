//! The stochastic oscillator: where the close is within the last `length`
//! bars, from 0 (their lowest low) to 100 (their highest high). %K is that
//! smoothed by a simple average over `smooth` bars, %D the simple average
//! of %K over `signal`.
//!
//! Bars that never left one price have no range to be anywhere in: they
//! have no value, nor has an average with one of them in it.

use super::{donchian, series::Line, window};
use crate::data::ferris::Candle;

/// The lowest and the highest it reads, and the levels marked between.
pub(super) const RANGE: (f64, f64) = (0.0, 100.0);
pub(super) const GUIDES: [f64; 2] = [80.0, 20.0];

/// The least part of its size a range is of: under it the values differ by
/// the rounding of what they were computed with alone.
const LEAST: f64 = 1e-12;

/// Its lines over `bars` (oldest first): %K, then %D.
pub(super) fn lines(bars: &[Candle], length: usize, smooth: usize, signal: usize) -> Vec<Line> {
    let first = length.max(1) - 1;
    let closes = bars.iter().skip(first).map(|bar| bar.close);
    let extremes = donchian::extremes(bars, length);
    of(first, closes, &extremes, smooth, signal)
}

/// The lines of `values`, the first of them bar `first`'s, each within the
/// highest and the lowest beside it in `extremes`.
pub(super) fn of(
    first: usize,
    values: impl Iterator<Item = f64>,
    extremes: &[(f64, f64)],
    smooth: usize,
    signal: usize,
) -> Vec<Line> {
    let (smooth, signal) = (smooth.max(1), signal.max(1));
    let within = values.zip(extremes).map(|(value, (high, low))| {
        let span = high - low;
        if span > high.abs().max(low.abs()) * LEAST {
            100.0 * (value - low) / span
        } else {
            f64::NAN
        }
    });
    let main = window::means(&within.collect::<Vec<_>>(), smooth);
    let slow = window::means(&main, signal);
    let first = first + smooth - 1;
    vec![
        Line::from(first, main).named("%K"),
        Line::from(first + signal - 1, slow)
            .colored_after(1)
            .named("%D"),
    ]
}
