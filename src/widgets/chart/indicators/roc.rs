//! The rate of change: how far the close is from the one `length` bars
//! before, in percent of that one. Its first value is at bar `length`.

use super::series::Line;

/// The level it is read against: no change.
pub(super) const LINES: [f64; 1] = [0.0];

/// Its line over `closes`; none after a close of nothing.
pub(super) fn line(closes: &[f64], length: usize) -> Line {
    let length = length.max(1);
    let pairs = closes.iter().zip(closes.iter().skip(length));
    let values = pairs.map(|(before, close)| 100.0 * (close / before - 1.0));
    Line::from(length, values.collect())
}
