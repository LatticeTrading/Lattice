//! The parabolic stop and reverse (Wilder's): a stop that follows the
//! bars, under them while they rise and over them while they fall, a dot a
//! bar.
//!
//! Each bar it goes a part of the way (the factor) to the furthest price
//! since the trend began, but never past the lows (rising) or the highs
//! (falling) of the last two bars. The factor is `start` on a trend's
//! first bar and a `step` more with each new extreme, to `most`. A bar
//! that reaches the stop turns the trend: the stop goes to the old one's
//! extreme, and the factor starts over.
//!
//! It starts at the second bar, rising if that closed over the first and
//! falling otherwise, from the first bar's low or high, as TradingView's
//! `ta.sar` does.

use super::series::Line;
use crate::data::ferris::Candle;

/// Its line over `bars` (oldest first).
pub(super) fn line(bars: &[Candle], start: f64, step: f64, most: f64) -> Line {
    let mut values = Vec::with_capacity(bars.len().saturating_sub(1));
    let start = start.min(most);
    // The trend's side, its furthest price, its factor and the stop: on
    // the second bar as if the first had been its first.
    let [before, second, ..] = bars else {
        return Line::from(1, values);
    };
    let mut rising = second.close > before.close;
    let (mut furthest, mut stop) = if rising {
        (second.high, before.low)
    } else {
        (second.low, before.high)
    };
    let mut factor = start;
    for (at, bar) in bars.iter().enumerate().skip(1) {
        stop += factor * (furthest - stop);
        let turned = if rising {
            stop > bar.low
        } else {
            stop < bar.high
        };
        if turned {
            rising = !rising;
            (stop, furthest) = if rising {
                (furthest.min(bar.low), bar.high)
            } else {
                (furthest.max(bar.high), bar.low)
            };
            factor = start;
        } else if at > 1 {
            let further = if rising {
                bar.high > furthest
            } else {
                bar.low < furthest
            };
            if further {
                furthest = if rising { bar.high } else { bar.low };
                factor = (factor + step).min(most);
            }
        }
        // Never past the two bars before.
        let last = &bars[at.saturating_sub(2)..at];
        stop = last.iter().fold(stop, |stop, bar| {
            if rising {
                stop.min(bar.low)
            } else {
                stop.max(bar.high)
            }
        });
        values.push(stop);
    }
    Line::from(1, values).dotted()
}
