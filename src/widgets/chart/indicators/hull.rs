//! The Hull moving average: a weighted moving average that keeps up with
//! the closes. A weighted average over `n` bars weighs the newest `n`
//! times the oldest, each bar one more than the bar before it. Hull's
//! takes twice the weighted average over `n / 2` bars (a whole number, 1
//! at least) less the one over `n`, which overshoots the closes by about
//! as much as the longer one lags them, and smooths that with a weighted
//! average over the square root of `n`, rounded down as Alan Hull defined
//! it (and TA-Lib and TradingView's `ta.hma` take it). Its first value is
//! at bar `n - 1` and as many more as that last average needs:
//! `n + floor(sqrt(n)) - 2`.

use super::series::Line;

/// The weighted average of each `length` of `values` in a row: one a value
/// from the `length`th on, none while they are fewer.
pub(super) fn weighted(values: &[f64], length: usize) -> Vec<f64> {
    let length = length.max(1);
    let mut weighted = Vec::with_capacity((values.len() + 1).saturating_sub(length));
    // The weights' sum: 1 to `length`.
    let weights = (length * (length + 1)) as f64 / 2.0;
    // The last `length` values' sum and their weighted one, taken about
    // the first value so a long run of large prices keeps its precision.
    let about = values.first().copied().unwrap_or(0.0);
    let (mut sum, mut weighed) = (0.0_f64, 0.0_f64);
    for (at, value) in values.iter().enumerate() {
        let value = value - about;
        if at < length {
            weighed += (at + 1) as f64 * value;
            sum += value;
        } else {
            // Every value kept weighs one less, the oldest nothing.
            weighed += length as f64 * value - sum;
            sum += value - (values[at - length] - about);
        }
        if at + 1 >= length {
            weighted.push(about + weighed / weights);
        }
    }
    weighted
}

/// Its line over `closes`.
pub(super) fn line(closes: &[f64], length: usize) -> Line {
    let length = length.max(1);
    let half = (length / 2).max(1);
    let root = (length as f64).sqrt() as usize;
    let (short, long) = (weighted(closes, half), weighted(closes, length));
    // The shorter average started `length - half` bars before the longer.
    let ahead: Vec<f64> = long
        .iter()
        .enumerate()
        .map(|(at, long)| 2.0 * short[at + length - half] - long)
        .collect();
    Line::from(length + root - 2, weighted(&ahead, root))
}
