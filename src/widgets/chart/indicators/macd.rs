//! The moving average convergence divergence: how far the closes' faster
//! exponential average is above their slower one ([`super::ema`]'s), the
//! exponential average of that (the signal), and as columns from nothing,
//! up or down, how far the first is above the second.
//!
//! Its first value is where the longer average starts, the signal's and
//! the columns' `signal - 1` bars after it.

use super::{
    ema,
    series::{Columns, Line, Output},
};
use crate::format::price_text;

/// The level it is read against: where the two averages are level.
pub(super) const LINES: [f64; 1] = [0.0];

/// Its lines over `closes`, and its columns.
pub(super) fn over(closes: &[f64], fast: usize, slow: usize, signal: usize) -> Output {
    let (fast, slow, signal) = (fast.max(1), slow.max(1), signal.max(1));
    let first = fast.max(slow) - 1;
    let from = |length: usize| {
        let averaged = ema::averaged(closes, length);
        averaged.into_iter().skip(first + 1 - length)
    };
    let apart: Vec<f64> = from(fast)
        .zip(from(slow))
        .map(|(fast, slow)| fast - slow)
        .collect();
    let smoothed = ema::averaged(&apart, signal);
    let over = apart.iter().skip(signal - 1).zip(&smoothed);
    let over = over.map(|(apart, signal)| apart - signal).collect();
    let started = first + signal - 1;
    Output {
        lines: vec![
            Line::from(first, apart),
            Line::from(started, smoothed)
                .colored_after(1)
                .named("Signal"),
        ],
        columns: Some(Columns::last(Line::from(started, over).named("Hist"))),
        ..Output::default()
    }
}

/// A difference between two prices as it is written: as a price where it
/// is one or more, and three figures of what is smaller, which a price's
/// decimals would round away.
pub(super) fn text(value: f64) -> String {
    let size = value.abs();
    if !size.is_finite() || size >= 1.0 {
        return price_text(value);
    }
    let places = if size > 0.0 {
        (2.0 - size.log10().floor()).clamp(3.0, 10.0) as usize
    } else {
        3
    };
    format!("{value:.places$}")
}
