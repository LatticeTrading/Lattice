//! The stochastic of the relative strength index: where the index
//! ([`super::rsi`]'s, over `index` changes between closes) is within its
//! own last `length` readings, from 0 to 100, as [`super::stoch`] has the
//! close within the bars, with the same two averages.

use super::{donchian, rsi, series::Line, stoch};

/// Its lines over `closes`: %K, then %D.
pub(super) fn lines(
    closes: &[f64],
    index: usize,
    length: usize,
    smooth: usize,
    signal: usize,
) -> Vec<Line> {
    let (index, length) = (index.max(1), length.max(1));
    let readings = rsi::readings(closes, index);
    let reading = |at: usize| readings[at];
    let extremes = donchian::reached(readings.len(), length, reading, reading);
    let newest = readings.iter().skip(length - 1).copied();
    stoch::of(index + length - 1, newest, &extremes, smooth, signal)
}
