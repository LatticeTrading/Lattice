//! What an account returned, in percent, and how it went against BTC: the
//! Account Performance's arithmetic, on samples and prices alone.
//!
//! - An account's value moves with every deposit and withdrawal, so its
//!   return is made of its profit and loss ([`Returned`]): from each sample
//!   to the next, what it made over the most that was at work, one step
//!   after the other compounded. An account that doubles by a deposit
//!   returned nothing.
//! - What was at work is what it was worth at the first of the two samples
//!   and what was put in between them, as if at once: nobody tells when. A
//!   gain on a deposit is then never a share of the little there was before
//!   it, nor a loss more than there was to lose. What was taken out changes
//!   nothing.
//! - A step that begins with under [`FUNDED`] in the account has no return:
//!   money that came and went between two samples is seen only by what it
//!   lost or made, which says nothing of how much there was. The comparison
//!   begins at the first sample that has that much.
//! - BTC is read at each sample at the last candle that had closed by then
//!   ([`prices_at`]), and its return counted from the first of them.
//! - Beta and correlation are of the steps both have a return for
//!   ([`Against`]).

use std::rc::Rc;

use crate::{
    data::{
        ferris::{Candle, Timeframe},
        portfolio::{Period, Window},
    },
    widgets::common::{
        correlation::{Comovement, beta, correlation},
        plot,
    },
};

/// The least an account is worth, in dollars, for what it makes from then on
/// to be a share of it.
pub(super) const FUNDED: f64 = 100.0;

/// The candles BTC is read from over `period`: as fine as an exchange's
/// samples of it are close.
pub(super) fn candles_of(period: Period) -> Timeframe {
    match period {
        Period::Day => Timeframe::M5,
        Period::Week | Period::Month => Timeframe::H1,
        Period::AllTime => Timeframe::D1,
    }
}

/// Whether `window` says what the account was worth, wherever it says what
/// it made: without, there is nothing to measure a return by (TxFlow).
pub(super) fn is_valued(window: &Window) -> bool {
    window.pnl.is_empty() || !window.value.is_empty()
}

/// What an account returned over a window.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Returned {
    /// Its return since the first sample, as a fraction, a bar a sample.
    pub bars: Rc<Vec<Candle>>,
    /// Its return from the sample before to each of `bars`; none for the
    /// first, nor for a step that began with under [`FUNDED`].
    steps: Vec<Option<f64>>,
}

impl Returned {
    /// What the account of `window` returned; nothing while it never had
    /// [`FUNDED`].
    pub fn of(window: &Window) -> Self {
        let bars_of = |points: &[crate::data::portfolio::Point]| {
            plot::bars_of(points.iter().map(|point| (point.time_ms, point.value)))
        };
        let (values, mut bars) = (bars_of(&window.value), bars_of(&window.pnl));
        // What it was worth at a sample: its latest value by then.
        let worth = |time: f64| {
            let by = values.partition_point(|bar| bar.time <= time);
            by.checked_sub(1).map(|at| values[at].close)
        };
        let funded = |bar: &Candle| worth(bar.time).is_some_and(|value| value >= FUNDED);
        let begins = bars.iter().position(funded).unwrap_or(bars.len());
        bars.drain(..begins);
        let steps: Vec<Option<f64>> = (0..bars.len())
            .map(|at| {
                let (from, to) = (&bars[at.checked_sub(1)?], &bars[at]);
                step(worth(from.time)?, to.close - from.close, worth(to.time)?)
            })
            .collect();
        let mut grown = 1.0;
        for (bar, step) in bars.iter_mut().zip(&steps) {
            grown *= 1.0 + step.unwrap_or(0.0);
            let since = grown - 1.0;
            *bar = Candle {
                open: since,
                high: since,
                low: since,
                close: since,
                ..*bar
            };
        }
        Self {
            bars: Rc::new(bars),
            steps,
        }
    }

    /// Its return over the whole window.
    pub fn total(&self) -> Option<f64> {
        self.bars.last().map(|bar| bar.close)
    }
}

/// The return of a step in which an account worth `before` made `made` and
/// was worth `after`; none when it began with under [`FUNDED`].
fn step(before: f64, made: f64, after: f64) -> Option<f64> {
    let deposited = (after - before - made).max(0.0);
    let at_work = before + deposited;
    // An account that ends in debt lost everything, not more.
    (before >= FUNDED).then(|| (made / at_work).max(-1.0))
}

/// What BTC cost at each of `times` (Unix seconds, oldest first): the close
/// of the last of `bars`, each `step` seconds long, that had closed by then.
/// None before the first, and where the bar that should be there is missing.
pub(super) fn prices_at(
    bars: &[Candle],
    step: f64,
    times: impl Iterator<Item = f64>,
) -> Vec<Option<f64>> {
    times
        .map(|time| {
            let closed = bars.partition_point(|bar| bar.time + step <= time);
            let bar = &bars[closed.checked_sub(1)?];
            (time - (bar.time + step) < 2.0 * step && bar.close > 0.0).then_some(bar.close)
        })
        .collect()
}

/// How an account's return went against BTC's.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Against {
    /// BTC's return since the first sample, as a fraction, at each.
    pub line: Rc<Vec<Option<f64>>>,
    pub beta: Comovement,
    pub correlation: Comovement,
}

impl Against {
    /// `returned` against BTC at `prices`, one for each of its bars; none
    /// without BTC's price at the first of them, which it is counted from.
    pub fn of(returned: &Returned, prices: &[Option<f64>]) -> Option<Self> {
        let first = prices.first().copied().flatten()?;
        let steps: Vec<(f64, f64)> = returned
            .steps
            .iter()
            .zip(prices)
            .skip(1)
            .zip(prices)
            .filter_map(|((step, now), before)| Some(((*step)?, (*now)? / (*before)? - 1.0)))
            .collect();
        Some(Self {
            line: Rc::new(
                prices
                    .iter()
                    .map(|price| price.map(|price| price / first - 1.0))
                    .collect(),
            ),
            beta: beta(&steps),
            correlation: correlation(&steps),
        })
    }

    /// BTC's return over the whole window.
    pub fn total(&self) -> Option<f64> {
        self.line.last().copied().flatten()
    }
}
