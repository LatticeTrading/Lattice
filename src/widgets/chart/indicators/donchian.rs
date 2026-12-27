//! Donchian Channels: the highest high and the lowest low of the last
//! `length` bars (the range a breakout leaves), and the price midway
//! between them (the basis), which is drawn fainter. Their first values
//! are at bar `length - 1`.

use std::collections::VecDeque;

use super::series::Line;
use crate::data::ferris::Candle;

/// The highest high and the lowest low of each `length` of `bars` (oldest
/// first) in a row: a pair a bar from bar `length - 1` on, none while they
/// are fewer. What the Ichimoku Cloud's lines ([`super::ichimoku`]) are
/// midway between too.
pub(super) fn extremes(bars: &[Candle], length: usize) -> Vec<(f64, f64)> {
    reached(bars.len(), length, |at| bars[at].high, |at| bars[at].low)
}

/// The highest of `high` and the lowest of `low` over each `length` in a
/// row of `count` values, by their numbers, as [`extremes`] has them.
pub(super) fn reached(
    count: usize,
    length: usize,
    high: impl Fn(usize) -> f64,
    low: impl Fn(usize) -> f64,
) -> Vec<(f64, f64)> {
    let length = length.max(1);
    let first = length - 1;
    let mut extremes = Vec::with_capacity((count + 1).saturating_sub(length));
    // The values that may yet be the highest and the lowest of the last
    // `length`, oldest first: each is higher (lower) than every one after
    // it, so the first is the highest (lowest) of them.
    let mut highs: VecDeque<usize> = VecDeque::new();
    let mut lows: VecDeque<usize> = VecDeque::new();
    for at in 0..count {
        while highs.back().is_some_and(|held| high(*held) <= high(at)) {
            highs.pop_back();
        }
        while lows.back().is_some_and(|held| low(*held) >= low(at)) {
            lows.pop_back();
        }
        highs.push_back(at);
        lows.push_back(at);
        let Some(oldest) = at.checked_sub(first) else {
            continue;
        };
        while highs.front().is_some_and(|held| *held < oldest) {
            highs.pop_front();
        }
        while lows.front().is_some_and(|held| *held < oldest) {
            lows.pop_front();
        }
        // Each holds this bar at least.
        extremes.push((high(highs[0]), low(lows[0])));
    }
    extremes
}

/// Its lines over `bars` (oldest first): the basis, then the upper and the
/// lower band.
pub(super) fn lines(bars: &[Candle], length: usize) -> Vec<Line> {
    let first = length.max(1) - 1;
    let extremes = extremes(bars, length);
    let basis = extremes.iter().map(|(high, low)| (high + low) / 2.0);
    let basis = basis.collect();
    let upper = extremes.iter().map(|(high, _)| *high).collect();
    let lower = extremes.iter().map(|(_, low)| *low).collect();
    vec![
        Line::from(first, basis).quiet(),
        Line::from(first, upper),
        Line::from(first, lower),
    ]
}
