//! The relative strength index (Wilder's): how much of the closes' recent
//! movement was upward, from 0 (all of it down) to 100 (all of it up),
//! with 70 and 30 marked as the levels a market is called overbought above
//! and oversold below.
//!
//! Its first value is at bar `length`: the mean rise over the mean rise
//! and fall of the first `length` changes between closes. Each one after
//! smooths both means as Wilder did, the bar's change weighing one part in
//! `length`. Bars that only rose read 100, ones that did not move 50.

use super::{fixed, series::Line};

/// The lowest and the highest it reads, and the levels marked between.
pub(super) const RANGE: (f64, f64) = (0.0, 100.0);
pub(super) const GUIDES: [f64; 2] = [70.0, 30.0];

/// The index of mean rises `up` and mean falls `down`.
fn index(up: f64, down: f64) -> f64 {
    match up + down {
        moved if moved > 0.0 => 100.0 * up / moved,
        _ => 50.0,
    }
}

/// Its readings over `closes`: one a bar from bar `length` on, none while
/// they are fewer. The stochastic of the index ([`super::stochrsi`]) is
/// taken over them too.
pub(super) fn readings(closes: &[f64], length: usize) -> Vec<f64> {
    let length = length.max(1);
    if closes.len() <= length {
        return Vec::new();
    }
    let changes: Vec<f64> = closes.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let span = length as f64;
    let (first, rest) = changes.split_at(length);
    let mut up = first.iter().map(|change| change.max(0.0)).sum::<f64>() / span;
    let mut down = first.iter().map(|change| (-change).max(0.0)).sum::<f64>() / span;
    let mut values = Vec::with_capacity(rest.len() + 1);
    values.push(index(up, down));
    for change in rest {
        up = (up * (span - 1.0) + change.max(0.0)) / span;
        down = (down * (span - 1.0) + (-change).max(0.0)) / span;
        values.push(index(up, down));
    }
    values
}

/// Its line over `closes`.
pub(super) fn line(closes: &[f64], length: usize) -> Line {
    Line::from(length.max(1), readings(closes, length))
}

/// A reading as it is written.
pub(super) fn text(value: f64) -> String {
    fixed(value, 2)
}
