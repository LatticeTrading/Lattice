//! The Correlation Matrix's maths: a market's log returns from its bars,
//! and how two markets' returns move together.
//!
//! - A bar's return is the natural logarithm of its close over the close of
//!   the bar one step before it ([`returns`]). A bar whose previous bar is
//!   missing has none (a return over a gap would span two bars' time, and
//!   be compared with another market's return over one), and neither has a
//!   bar with a close that is no price.
//! - Two markets are compared on the bars both have a return for
//!   ([`correlation`]): the returns are matched by their bars' open times,
//!   and a bar either market lacks is left out for that pair alone.
//! - The figure is Pearson's coefficient of the matched returns. With fewer
//!   than [`MIN_SAMPLES`] of them it says so instead of giving a number
//!   that a handful of bars made ([`Correlation::TooFew`]), and likewise
//!   when one market did not move at all, which leaves the coefficient
//!   undefined ([`Correlation::Flat`]).
//!
//! Nothing here knows the feeds or the clock: the session hands in bars, a
//! step and a window.

use std::{cmp::Ordering, ops::RangeInclusive};

use crate::data::ferris::Candle;

/// The fewest matched returns a correlation is given for.
pub(super) const MIN_SAMPLES: usize = 20;

/// One bar's log return.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Return {
    /// When its bar opened, in whole Unix seconds.
    pub time: i64,
    pub value: f64,
}

/// How two markets' returns move together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Correlation {
    /// Pearson's coefficient of `samples` matched returns, from -1 to 1.
    Value { r: f64, samples: usize },
    /// Too few returns matched to say.
    TooFew { samples: usize },
    /// One of the two did not move over the matched bars.
    Flat { samples: usize },
}

impl Correlation {
    /// The coefficient, when there is one.
    pub fn value(self) -> Option<f64> {
        match self {
            Self::Value { r, .. } => Some(r),
            Self::TooFew { .. } | Self::Flat { .. } => None,
        }
    }

    /// How many returns were matched.
    #[cfg(test)]
    pub fn samples(self) -> usize {
        match self {
            Self::Value { samples, .. } | Self::TooFew { samples } | Self::Flat { samples } => {
                samples
            }
        }
    }
}

/// When `bar` opened, in whole seconds.
fn opened(bar: &Candle) -> i64 {
    bar.time.round() as i64
}

/// When the newest of `bars` (oldest first) that has closed by `now` (Unix
/// seconds) opened: the bar still forming is left out, since its close is
/// not one yet.
pub(super) fn newest_closed(bars: &[Candle], step: i64, now: f64) -> Option<i64> {
    bars.iter()
        .rev()
        .map(opened)
        .find(|time| (time + step) as f64 <= now)
}

/// The log returns of the `bars` (oldest first, one per open time) that
/// opened within `window`, each against the bar `step` seconds before it.
pub(super) fn returns(bars: &[Candle], step: i64, window: RangeInclusive<i64>) -> Vec<Return> {
    let (from, to) = (*window.start(), *window.end());
    // The first return's previous bar opened a step before the window.
    let start = bars.partition_point(|bar| opened(bar) < from - step);
    bars[start..]
        .windows(2)
        .take_while(|pair| opened(&pair[1]) <= to)
        .filter_map(|pair| {
            let (previous, bar) = (&pair[0], &pair[1]);
            let time = opened(bar);
            if time < from || time - opened(previous) != step {
                return None;
            }
            let value = (bar.close / previous.close).ln();
            (previous.close > 0.0 && bar.close > 0.0 && value.is_finite())
                .then_some(Return { time, value })
        })
        .collect()
}

/// How the returns `a` and `b` (each oldest first) move together, over the
/// bars both have one for.
pub(super) fn correlation(a: &[Return], b: &[Return]) -> Correlation {
    let mut matched = Vec::with_capacity(a.len().min(b.len()));
    let (mut left, mut right) = (0, 0);
    while left < a.len() && right < b.len() {
        match a[left].time.cmp(&b[right].time) {
            Ordering::Less => left += 1,
            Ordering::Greater => right += 1,
            Ordering::Equal => {
                matched.push((a[left].value, b[right].value));
                left += 1;
                right += 1;
            }
        }
    }
    let samples = matched.len();
    if samples < MIN_SAMPLES {
        return Correlation::TooFew { samples };
    }
    let count = samples as f64;
    let mean_a = matched.iter().map(|(a, _)| a).sum::<f64>() / count;
    let mean_b = matched.iter().map(|(_, b)| b).sum::<f64>() / count;
    let (mut spread_a, mut spread_b, mut together) = (0.0, 0.0, 0.0);
    for (a, b) in &matched {
        let (a, b) = (a - mean_a, b - mean_b);
        spread_a += a * a;
        spread_b += b * b;
        together += a * b;
    }
    let scale = (spread_a * spread_b).sqrt();
    if scale <= 0.0 || !scale.is_finite() {
        return Correlation::Flat { samples };
    }
    Correlation::Value {
        r: (together / scale).clamp(-1.0, 1.0),
        samples,
    }
}

/// Every market of `series` against every other: `series.len()` rows of as
/// many figures, row by row. A market against itself is 1 where it has a
/// figure at all.
pub(super) fn matrix(series: &[Vec<Return>]) -> Vec<Correlation> {
    let size = series.len();
    let mut cells = vec![Correlation::TooFew { samples: 0 }; size * size];
    for row in 0..size {
        for column in row..size {
            let cell = match correlation(&series[row], &series[column]) {
                // Exactly 1, whatever the last bit of the arithmetic says.
                Correlation::Value { samples, .. } if row == column => {
                    Correlation::Value { r: 1.0, samples }
                }
                cell => cell,
            };
            cells[row * size + column] = cell;
            cells[column * size + row] = cell;
        }
    }
    cells
}

/// A coefficient as the matrix writes it: two decimals, and no sign on a
/// zero.
pub(super) fn figure(r: f64) -> String {
    let text = format!("{r:.2}");
    if text == "-0.00" {
        "0.00".to_owned()
    } else {
        text
    }
}
