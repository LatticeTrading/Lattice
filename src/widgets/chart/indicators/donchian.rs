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
    let length = length.max(1);
    let first = length - 1;
    let mut extremes = Vec::with_capacity((bars.len() + 1).saturating_sub(length));
    // The bars that may yet be the highest and the lowest of the last
    // `length`, oldest first: each is higher (lower) than every one after
    // it, so the first is the highest (lowest) of them.
    let mut highs: VecDeque<usize> = VecDeque::new();
    let mut lows: VecDeque<usize> = VecDeque::new();
    for (at, bar) in bars.iter().enumerate() {
        while highs
            .back()
            .is_some_and(|held| bars[*held].high <= bar.high)
        {
            highs.pop_back();
        }
        while lows.back().is_some_and(|held| bars[*held].low >= bar.low) {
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
        extremes.push((bars[highs[0]].high, bars[lows[0]].low));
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
