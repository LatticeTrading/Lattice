//! The commodity channel index: how far a bar's typical price (the mean of
//! its high, its low and its close) is from the mean of the last `length`,
//! in 0.015ths of how far those are from it on average, so that most
//! readings are between -100 and 100. Its first value is at bar
//! `length - 1`; bars that never left one price have none.

use super::{series::Line, vwap, window};
use crate::data::ferris::Candle;

/// The levels most readings are between.
pub(super) const LINES: [f64; 2] = [100.0, -100.0];

/// How much of the mean deviation one of its points is.
const POINT: f64 = 0.015;
/// The least part of the mean a deviation is of: under it the prices
/// differ by the rounding of their mean alone.
const LEAST: f64 = 1e-12;

/// Its line over `bars` (oldest first).
pub(super) fn line(bars: &[Candle], length: usize) -> Line {
    let length = length.max(1);
    let typical: Vec<f64> = bars.iter().map(vwap::typical).collect();
    let means = window::means(&typical, length);
    let runs = typical.windows(length).zip(means);
    let values = runs.map(|(run, mean)| {
        let apart = run.iter().map(|price| (price - mean).abs()).sum::<f64>();
        let deviation = apart / length as f64;
        if deviation > mean.abs() * LEAST {
            (run[length - 1] - mean) / (POINT * deviation)
        } else {
            f64::NAN
        }
    });
    Line::from(length - 1, values.collect())
}
