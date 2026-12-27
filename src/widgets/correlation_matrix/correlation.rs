//! The Correlation Matrix's maths: a market's log returns from its bars,
//! and how two markets' returns move together.
//!
//! - A bar's return is the natural logarithm of its close over the close of
//!   the bar one step before it ([`returns`]). A bar whose previous bar is
//!   missing has none (a return over a gap would span two bars' time, and
//!   be compared with another market's return over one), and neither has a
//!   bar with a close that is no price.
//! - Two markets are compared on the bars both have a return for
//!   ([`matched`]): the returns are matched by their bars' open times,
//!   and a bar either market lacks is left out for that pair alone.
//! - The figure is Pearson's coefficient of the matched returns, or why
//!   there is none ([`crate::widgets::common::correlation`]).
//!
//! Nothing here knows the feeds or the clock: the session hands in bars, a
//! step and a window.

use std::{cmp::Ordering, ops::RangeInclusive};

use crate::{
    data::ferris::Candle,
    widgets::common::correlation::{Comovement, correlation},
};

/// One bar's log return.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Return {
    /// When its bar opened, in whole Unix seconds.
    pub time: i64,
    pub value: f64,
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
pub(super) fn matched(a: &[Return], b: &[Return]) -> Comovement {
    let mut pairs = Vec::with_capacity(a.len().min(b.len()));
    let (mut left, mut right) = (0, 0);
    while left < a.len() && right < b.len() {
        match a[left].time.cmp(&b[right].time) {
            Ordering::Less => left += 1,
            Ordering::Greater => right += 1,
            Ordering::Equal => {
                pairs.push((a[left].value, b[right].value));
                left += 1;
                right += 1;
            }
        }
    }
    correlation(&pairs)
}

/// Every market of `series` against every other: `series.len()` rows of as
/// many figures, row by row. A market against itself is 1 where it has a
/// figure at all.
pub(super) fn matrix(series: &[Vec<Return>]) -> Vec<Comovement> {
    let size = series.len();
    let mut cells = vec![Comovement::TooFew { samples: 0 }; size * size];
    for row in 0..size {
        for column in row..size {
            let cell = match matched(&series[row], &series[column]) {
                // Exactly 1, whatever the last bit of the arithmetic says.
                Comovement::Value { samples, .. } if row == column => Comovement::Value {
                    value: 1.0,
                    samples,
                },
                cell => cell,
            };
            cells[row * size + column] = cell;
            cells[column * size + row] = cell;
        }
    }
    cells
}
