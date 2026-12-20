//! Keltner Channels: the closes' exponential moving average over `length`
//! bars (the basis, [`super::ema`]'s), and a band above and one below it,
//! `ranges` average true ranges away (Wilder's average over
//! `range_length` bars, [`super::supertrend`]'s), as TradingView's with
//! its defaults. The basis' first value is at bar `length - 1`; the bands'
//! are at the first bar that has both a basis and a range.

use super::{ema, series::Line, supertrend};
use crate::data::ferris::Candle;

/// Its lines over `bars` (oldest first): the basis, then the upper and the
/// lower band, which are drawn fainter.
pub(super) fn lines(bars: &[Candle], length: usize, range_length: usize, ranges: f64) -> Vec<Line> {
    let (length, range_length) = (length.max(1), range_length.max(1));
    let closes: Vec<f64> = bars.iter().map(|bar| bar.close).collect();
    let basis = ema::averaged(&closes, length);
    let range = supertrend::ranges(bars, range_length);
    // The first bar with both, and each band's reach from the basis there.
    let first = length.max(range_length) - 1;
    let band = |sign: f64| -> Vec<f64> {
        (first..bars.len())
            .map(|bar| basis[bar + 1 - length] + sign * ranges * range[bar + 1 - range_length])
            .collect()
    };
    let (upper, lower) = (band(1.0), band(-1.0));
    vec![
        Line::from(length - 1, basis),
        Line::from(first, upper).quiet(),
        Line::from(first, lower).quiet(),
    ]
}
