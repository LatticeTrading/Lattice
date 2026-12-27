//! The Rotation's arithmetic, on closes alone: how strong each market is
//! against a benchmark by its own average, and whether it is getting
//! stronger.
//!
//! With `n` bars in the range ([`Reach::bars`]) and a market's ratio its
//! close over the benchmark's at the same bar:
//!
//! - its strength at a bar is that bar's ratio over the mean of the last `n`
//!   ratios, less one: 0.02 is a ratio 2% over its average;
//! - its change there is its strength less its strength `k` bars before
//!   ([`Reach::back`], a quarter of the range).
//!
//! The benchmark's own ratio never moves, so it is at zero in both. Bars one
//! of the two has no close at are passed over: the ratios are those of the
//! bars both have.

use super::performance::Close;
use crate::data::ferris::Timeframe;

/// The points of a tail, its dot included, at most.
pub(super) const TAIL: usize = 12;

/// The bars a range of `days` days is counted in: an hour up to three days,
/// four up to twenty-one, a day up to half a year, a week above.
pub(super) fn timeframe_for(days: u16) -> Timeframe {
    match days {
        ..=3 => Timeframe::H1,
        4..=21 => Timeframe::H4,
        22..=180 => Timeframe::D1,
        _ => Timeframe::W1,
    }
}

/// How far a rotation looks back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Reach {
    /// The bars in the range: what an average is made of, and how far a tail
    /// goes back.
    pub bars: usize,
    /// The bars a change is over.
    pub back: usize,
}

impl Reach {
    /// A range of `span` seconds in bars `step` seconds long.
    pub fn of(span: f64, step: f64) -> Self {
        let bars = ((span / step).round() as usize).max(1);
        Self {
            bars,
            back: (bars / 4).max(1),
        }
    }

    /// The bars a market needs for a whole tail: the oldest change on it is
    /// from an average that ends [`Self::back`] bars before the range.
    pub fn needed(self) -> usize {
        2 * self.bars + self.back
    }
}

/// A market's closes over the benchmark's at the bars both have, oldest
/// first.
fn ratios(market: &[Close], benchmark: &[Close]) -> Vec<f64> {
    let mut others = benchmark.iter().peekable();
    market
        .iter()
        .filter_map(|(time, close)| {
            while others.next_if(|(other, _)| other < time).is_some() {}
            let (_, base) = others.next_if(|(other, _)| other == time)?;
            Some(close / base)
        })
        .collect()
}

/// Where `market` went against `benchmark` over the range, oldest first and
/// ending where it is now: its strength and its change at [`TAIL`] bars at
/// most, evenly apart. None while the two share fewer bars than it takes.
pub(super) fn tail(market: &[Close], benchmark: &[Close], reach: Reach) -> Option<Vec<(f64, f64)>> {
    let Reach { bars, back } = reach;
    let ratios = ratios(market, benchmark);
    let ratios = &ratios[ratios.len().checked_sub(reach.needed())?..];
    // A strength for each bar that ends a whole average.
    let strengths: Vec<f64> = ratios
        .windows(bars)
        .map(|average| {
            let mean = average.iter().sum::<f64>() / bars as f64;
            average[bars - 1] / mean - 1.0
        })
        .collect();
    let steps = (TAIL - 1).min(bars);
    let point = |step: usize| {
        // From the range's start to now.
        let at = back + (step * bars + steps / 2) / steps;
        let strength = strengths[at];
        (strength, strength - strengths[at - back])
    };
    Some((0..=steps).map(point).collect())
}

/// Which corner of the plot a market is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Corner {
    /// Weak, and getting stronger.
    Improving,
    /// Strong, and getting stronger.
    Leading,
    /// Strong, and getting weaker.
    Weakening,
    /// Weak, and getting weaker.
    Lagging,
}

impl Corner {
    /// Every one, clockwise from the plot's top left.
    pub const ALL: [Self; 4] = [
        Self::Improving,
        Self::Leading,
        Self::Weakening,
        Self::Lagging,
    ];

    /// The one a market of this strength and change is in. One that moves
    /// with the benchmark is as strong as it, though a quotient's last digit
    /// may be under it.
    pub fn of((strength, change): (f64, f64)) -> Self {
        const EVEN: f64 = 1e-9;
        match (strength >= -EVEN, change >= -EVEN) {
            (true, true) => Self::Leading,
            (true, false) => Self::Weakening,
            (false, false) => Self::Lagging,
            (false, true) => Self::Improving,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Improving => "Improving",
            Self::Leading => "Leading",
            Self::Weakening => "Weakening",
            Self::Lagging => "Lagging",
        }
    }
}
