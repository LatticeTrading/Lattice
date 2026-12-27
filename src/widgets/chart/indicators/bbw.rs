//! The Bollinger bandwidth: how far apart the Bollinger Bands
//! ([`super::bands`]) are, in percent of their basis. Its first value is
//! at bar `length - 1`.

use super::{bands, series::Line};

/// Its line over `closes`; none where the basis is nothing.
pub(super) fn line(closes: &[f64], length: usize, deviations: f64) -> Line {
    let first = length.max(1) - 1;
    let bands = bands::lines(closes, length, deviations);
    let at = |line: usize, bar: usize| bands[line].at(bar).unwrap_or(f64::NAN);
    let values = (first..closes.len()).map(|bar| 100.0 * (at(1, bar) - at(2, bar)) / at(0, bar));
    Line::from(first, values.collect())
}
