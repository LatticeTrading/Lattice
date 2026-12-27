//! The weighted moving average: the mean of the last `length` closes in
//! which each weighs one more than the one before it, the oldest one (as a
//! Hull average is made of: [`hull::weighted`]). Its first value is at bar
//! `length - 1`.

use super::{hull, series::Line};

/// Its line over `closes`.
pub(super) fn line(closes: &[f64], length: usize) -> Line {
    Line::from(length.max(1) - 1, hull::weighted(closes, length))
}
