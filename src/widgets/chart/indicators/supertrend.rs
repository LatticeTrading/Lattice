//! Supertrend: a line that trails the bars `factor` average true ranges
//! from their middle, under them while they rise and over them while they
//! fall (as TradingView's `ta.supertrend`).
//!
//! A bar's true range is the most of its high less its low and of how far
//! either is from the close before; the average is Wilder's over `length`
//! bars, the plain mean of the first `length` and then a `length`th of the
//! way to each bar's. About a bar's middle (the mean of its high and its
//! low) are two bands, `factor` averages away: the lower one only ever
//! rises while the closes stay over it, the upper one only ever falls
//! while they stay under it. The line is the lower band until a bar closes
//! under it, then the upper one until a bar closes over that, and so on:
//! where it changes sides the trend turned, and the line starts over
//! ([`Line::trending`]). Its first value is at bar `length - 1`, over the
//! bars.

use super::series::Line;
use crate::data::ferris::Candle;

/// The bands kept from the bar before, and the side the line was on.
struct Held {
    upper: f64,
    lower: f64,
    rising: bool,
}

/// The average true range of `bars` (oldest first) over `length`, as the
/// module says it: one a bar from bar `length - 1` on, none while they
/// are fewer. Keltner Channels ([`super::keltner`]) are that far from
/// their basis too.
pub(super) fn ranges(bars: &[Candle], length: usize) -> Vec<f64> {
    smoothed((0..bars.len()).map(|at| true_range(bars, at)), length)
}

/// The true range of bar `at` of `bars` (oldest first).
pub(super) fn true_range(bars: &[Candle], at: usize) -> f64 {
    let bar = &bars[at];
    let closed = at.checked_sub(1).map(|before| bars[before].close);
    let reach = closed.map_or(0.0, |closed| {
        (bar.high - closed).abs().max((bar.low - closed).abs())
    });
    (bar.high - bar.low).max(reach)
}

/// Wilder's average of `values` over `length`: the plain mean of the first
/// `length`, then a `length`th of the way to each; one a value from the
/// `length`th on, none while they are fewer. The directional index
/// ([`super::adx`]) smooths what it is made of so.
pub(super) fn smoothed(values: impl ExactSizeIterator<Item = f64>, length: usize) -> Vec<f64> {
    let length = length.max(1);
    let mut smoothed = Vec::with_capacity((values.len() + 1).saturating_sub(length));
    // The average so far.
    let mut average = 0.0_f64;
    for (at, value) in values.enumerate() {
        average += if at < length {
            value / length as f64
        } else {
            (value - average) / length as f64
        };
        if at + 1 >= length {
            smoothed.push(average);
        }
    }
    smoothed
}

/// Its line over `bars` (oldest first).
pub(super) fn line(bars: &[Candle], length: usize, factor: f64) -> Line {
    let length = length.max(1);
    let first = length - 1;
    let ranges = ranges(bars, length);
    let mut values = Vec::with_capacity(ranges.len());
    let mut flips = Vec::new();
    let mut held: Option<Held> = None;
    for (at, bar) in bars.iter().enumerate().skip(first) {
        let closed = at.checked_sub(1).map(|before| bars[before].close);
        let range = ranges[at - first];
        let middle = (bar.high + bar.low) / 2.0;
        let (mut upper, mut lower) = (middle + factor * range, middle - factor * range);
        let rising = match (&held, closed) {
            (Some(held), Some(closed)) => {
                // A band keeps to the bars' side of where it was, until a
                // close crosses it.
                if upper >= held.upper && closed <= held.upper {
                    upper = held.upper;
                }
                if lower <= held.lower && closed >= held.lower {
                    lower = held.lower;
                }
                if held.rising {
                    bar.close >= lower
                } else {
                    bar.close > upper
                }
            }
            _ => false,
        };
        if held.as_ref().is_some_and(|held| held.rising != rising) {
            flips.push(at);
        }
        values.push(if rising { lower } else { upper });
        held = Some(Held {
            upper,
            lower,
            rising,
        });
    }
    Line::from(first, values).trending(false, flips)
}
