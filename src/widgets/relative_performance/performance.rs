//! The Relative Performance's arithmetic, on closes alone: which candles a
//! range is made of ([`timeframe_for`], [`window`]), the start the markets
//! share ([`common_start`]), each market's change since it
//! ([`normalised`]), where the lines' labels go so none covers another
//! ([`spread`]), and which color of a palette a market keeps
//! ([`palette_slots`]).

use std::collections::BTreeSet;

use crate::data::ferris::{Candle, Timeframe};

/// The most points a range gives a line: what bounds each market's part of
/// the plot, whatever the range. A candle feed's first history is longer
/// than this at every interval
/// ([`Timeframe::lookback`]), so a range is whole after it.
pub(super) const MAX_POINTS: f64 = 300.0;

/// The candles a range of `span` seconds is made of: the finest interval
/// that gives a line at most [`MAX_POINTS`] points (a day in 5m bars, a
/// week in 1h, a month in 4h, three months in 1d), and the coarsest when
/// none does.
pub(super) fn timeframe_for(span: f64) -> Timeframe {
    Timeframe::ALL
        .into_iter()
        .find(|timeframe| span / timeframe.seconds() <= MAX_POINTS)
        .unwrap_or(Timeframe::W1)
}

/// The times a range of `span` seconds ending `now` reaches from and to
/// (Unix seconds), in bars `step` seconds long: from the open of the bar
/// the range begins in, so the start does not move within a bar.
pub(super) fn window(now: f64, span: f64, step: f64) -> (f64, f64) {
    let from = now - span;
    if step > 0.0 {
        ((from / step).floor() * step, now)
    } else {
        (from, now)
    }
}

/// One bar's close: when the bar opened, in whole Unix seconds, and the
/// price it closed at.
pub(super) type Close = (i64, f64);

/// The closes of `candles` (oldest first, one a time) that opened from
/// `from` to `until`. A bar without a price above zero is left out: nothing
/// is a share of it.
pub(super) fn closes(candles: &[Candle], from: f64, until: f64) -> Vec<Close> {
    let first = candles.partition_point(|bar| bar.time < from);
    candles[first..]
        .iter()
        .take_while(|bar| bar.time <= until)
        .filter(|bar| bar.close.is_finite() && bar.close > 0.0)
        .map(|bar| (bar.time as i64, bar.close))
        .collect()
}

/// Where the bar that opened at `time` is among `closes`.
fn position(closes: &[Close], time: i64) -> Option<usize> {
    closes.binary_search_by_key(&time, |(at, _)| *at).ok()
}

/// The start the markets share: the first time at which every market that
/// has closes has one. A market with none (still loading, or without
/// candles) holds no other up. None while no market has closes, or while
/// those that have share no time.
pub(super) fn common_start(series: &[Vec<Close>]) -> Option<i64> {
    let mut loaded = series.iter().filter(|closes| !closes.is_empty());
    let first = loaded.next()?;
    let rest: Vec<&Vec<Close>> = loaded.collect();
    first
        .iter()
        .map(|(time, _)| *time)
        .find(|time| rest.iter().all(|closes| position(closes, *time).is_some()))
}

/// The markets' lines on the times they share.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Aligned {
    /// The start every line is measured from; none while there is none.
    pub start: Option<i64>,
    /// Every time from the start on at which any market has a close,
    /// oldest first.
    pub times: Vec<i64>,
    /// A line per market, in the order given: its change at each of
    /// `times` as a fraction (0.05 is 5% up), none where it has no close.
    pub lines: Vec<Vec<Option<f64>>>,
}

/// Each market's change since the start they share ([`common_start`]): its
/// close over its close at the start, less one. A market with no closes
/// has a line of no points; with no shared start there are no times.
pub(super) fn normalised(series: &[Vec<Close>]) -> Aligned {
    let Some(start) = common_start(series) else {
        return Aligned {
            start: None,
            times: Vec::new(),
            lines: vec![Vec::new(); series.len()],
        };
    };
    let times: Vec<i64> = series
        .iter()
        .flatten()
        .map(|(time, _)| *time)
        .filter(|time| *time >= start)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let lines = series
        .iter()
        .map(|closes| {
            let base = position(closes, start).map(|at| closes[at].1);
            times
                .iter()
                .map(|time| {
                    let close = closes[position(closes, *time)?].1;
                    Some(close / base? - 1.0)
                })
                .collect()
        })
        .collect();
    Aligned {
        start: Some(start),
        times,
        lines,
    }
}

/// A line's newest value from its bar `bar` back; none while it has none
/// by then.
pub(super) fn value_by(line: &[Option<f64>], bar: usize) -> Option<f64> {
    let upto = line.len().min(bar.saturating_add(1));
    value_in(line, 0, upto)
}

/// A line's newest value among its bars from `from` up to (not with)
/// `to`.
pub(super) fn value_in(line: &[Option<f64>], from: usize, to: usize) -> Option<f64> {
    let to = to.min(line.len());
    line.get(from..to)?.iter().rev().find_map(|value| *value)
}

/// The bars the plot is framed by: one a time of `aligned`, resting on the
/// start's level (it opens and closes at 0), as low and as high as the
/// lines go there, so the plot's own fit makes room for every line.
pub(super) fn frame(aligned: &Aligned) -> Vec<Candle> {
    aligned
        .times
        .iter()
        .enumerate()
        .map(|(at, time)| {
            let values = aligned
                .lines
                .iter()
                .filter_map(|line| line.get(at).copied().flatten());
            let (low, high) = values.fold((0.0_f64, 0.0_f64), |(low, high), value| {
                (low.min(value), high.max(value))
            });
            Candle {
                time: *time as f64,
                open: 0.0,
                high,
                low,
                close: 0.0,
                volume: None,
            }
        })
        .collect()
}

/// Where labels `height` points tall go down a plot from `top` to
/// `bottom`, each given where its middle is `wanted`: their middles, in
/// `wanted`'s order.
///
/// - A label alone is where it is wanted, held inside the plot.
/// - Labels that would cover each other are stacked `height` apart about
///   the middle of where they are wanted, in the order they are wanted
///   down the plot, so no label passes another.
/// - With more labels than the plot has room for, the stack starts at the
///   top and runs past the bottom rather than overlap.
pub(super) fn spread(wanted: &[f64], height: f64, top: f64, bottom: f64) -> Vec<f64> {
    let first = top + height / 2.0;
    let last = (bottom - height / 2.0).max(first);
    let held = |at: usize| {
        if wanted[at].is_finite() {
            wanted[at].clamp(first, last)
        } else {
            first
        }
    };
    // Down the plot as they are wanted, off it or not: two held at the same
    // edge keep the order of their lines.
    let rank = |at: usize| {
        if wanted[at].is_finite() {
            wanted[at]
        } else {
            f64::NEG_INFINITY
        }
    };
    let mut order: Vec<usize> = (0..wanted.len()).collect();
    order.sort_by(|a, b| rank(*a).total_cmp(&rank(*b)));

    // Stacks of labels that touch: how many each holds, and the sum of
    // where they are wanted.
    let start = |(count, sum): (usize, f64)| {
        let reach = (count - 1) as f64 * height;
        (sum / count as f64 - reach / 2.0).clamp(first, (last - reach).max(first))
    };
    let mut stacks: Vec<(usize, f64)> = Vec::new();
    for at in &order {
        let mut stack = (1, held(*at));
        // A stack that reaches the one before it joins it, which may then
        // reach the one before that.
        while let Some(before) = stacks.last().copied() {
            if start(before) + before.0 as f64 * height <= start(stack) + 1e-9 {
                break;
            }
            stack = (before.0 + stack.0, before.1 + stack.1);
            stacks.pop();
        }
        stacks.push(stack);
    }

    let mut placed = vec![0.0; wanted.len()];
    let mut order = order.into_iter();
    for stack in stacks {
        let from = start(stack);
        for (step, at) in order.by_ref().take(stack.0).enumerate() {
            placed[at] = from + step as f64 * height;
        }
    }
    placed
}

/// A number that stays `text`'s (FNV-1a): what a market keeps its palette
/// color by, across runs and builds.
pub(super) fn seed(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The palette slot of each market, given its [`seed`], out of `slots`: the
/// slot its seed names, or the next one free when an earlier market has
/// it. A market keeps its slot whatever comes after it in the list, and no
/// two share one until there are more markets than slots.
pub(super) fn palette_slots(seeds: &[u64], slots: usize) -> Vec<usize> {
    if slots == 0 {
        return vec![0; seeds.len()];
    }
    let mut taken = vec![false; slots];
    seeds
        .iter()
        .map(|seed| {
            let wanted = (seed % slots as u64) as usize;
            let slot = (0..slots)
                .map(|step| (wanted + step) % slots)
                .find(|slot| !taken[*slot])
                .unwrap_or(wanted);
            taken[slot] = true;
            slot
        })
        .collect()
}
