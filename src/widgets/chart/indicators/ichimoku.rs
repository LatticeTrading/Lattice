//! The Ichimoku Cloud (Ichimoku Kinko Hyo), five lines:
//!
//! - the conversion line: the price midway between the highest high and
//!   the lowest low of the last `conversion` bars;
//! - the base line: the same of the last `base` bars, in the color after
//!   the indicator's;
//! - leading span A: the mean of those two, displaced ahead of its bars;
//! - leading span B: the price midway between the highest high and the
//!   lowest low of the last `span` bars, displaced ahead too;
//! - the lagging span: the closes, displaced back, fainter, in the color
//!   two after the indicator's.
//!
//! The area between the two leading spans is the cloud ([`FILLS`]): filled
//! in the rising bars' color where A is over B and in the falling ones'
//! where it is under it, and the spans are drawn in those colors, A in the
//! rising ones'. So the cloud goes on past the newest bar, into the slots
//! the plot has right of it.
//!
//! `displacement` counts the bar a value is computed at, as the method
//! does and TradingView's indicator after it: at 26 the leading spans are
//! 25 bars ahead of the bars they were computed from and the lagging span
//! is 25 bars back.

use super::{
    donchian,
    series::{Fill, Line},
};
use crate::data::ferris::Candle;

/// The cloud: between the leading spans, by their numbers among
/// [`lines`].
pub(super) const FILLS: [Fill; 1] = [Fill { above: 2, below: 3 }];

/// The price midway between the highest high and the lowest low of each
/// `length` of `bars` in a row: one a bar from bar `length - 1` on.
fn middles(bars: &[Candle], length: usize) -> Vec<f64> {
    let extremes = donchian::extremes(bars, length);
    let middles = extremes.iter().map(|(high, low)| (high + low) / 2.0);
    middles.collect()
}

/// Its lines over `bars` (oldest first): the conversion line, the base
/// line, leading span A, leading span B, the lagging span.
pub(super) fn lines(
    bars: &[Candle],
    conversion: usize,
    base: usize,
    span: usize,
    displacement: usize,
) -> Vec<Line> {
    let (conversion, base, span) = (conversion.max(1), base.max(1), span.max(1));
    let ahead = displacement.max(1) as isize - 1;
    let (turns, stays) = (middles(bars, conversion), middles(bars, base));
    // The first bar with both a conversion and a base line.
    let first = conversion.max(base) - 1;
    let lead: Vec<f64> = (first..bars.len())
        .map(|bar| (turns[bar + 1 - conversion] + stays[bar + 1 - base]) / 2.0)
        .collect();
    let closes: Vec<f64> = bars.iter().map(|bar| bar.close).collect();
    vec![
        Line::from(conversion - 1, turns),
        Line::from(base - 1, stays).colored_after(1),
        Line::from(first, lead).shifted(ahead).sided(true),
        Line::from(span - 1, middles(bars, span))
            .shifted(ahead)
            .sided(false),
        Line::from(0, closes)
            .shifted(-ahead)
            .colored_after(2)
            .quiet(),
    ]
}
