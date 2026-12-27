//! Funding: what the rate settled last would be over a year, in percent, so
//! that a market paying every hour and one paying every eight compare. A
//! settlement holds until the next; on bars longer than the time between
//! two, a bar has the mean of those in it.

use super::{
    Over, history,
    series::{Line, Output},
};
use crate::data::ferris::{HistoryPoint, Metric};

/// The level it is read against: nobody pays.
pub(super) const LINES: [f64; 1] = [0.0];
/// The longest time between two settlements that is usual, in seconds, for
/// one whose is not known.
const USUAL: f64 = 28_800.0;

/// How long after the settlement `at` of `points` the next one is, in
/// seconds: as it says itself, else as far as it is from its neighbor.
fn pays_every(points: &[HistoryPoint], at: usize) -> f64 {
    let said = points[at].values[1] / 1_000.0;
    if said > 0.0 {
        return said;
    }
    let around = &points[at.saturating_sub(1)..(at + 2).min(points.len())];
    around
        .get(1)
        .map_or(USUAL, |next| next.time - around[0].time)
}

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over) -> Output {
    history::over(over, Metric::Funding, |past| {
        let points = &past.points;
        let held = history::held(over, points, |at| 2.0 * pays_every(points, at));
        let bars = over.bars.iter().zip(held);
        let values = bars.map(|(bar, last)| {
            let Some(last) = last else {
                return f64::NAN;
            };
            let first = points[..=last].partition_point(|point| point.time < bar.time);
            // The one before the bar holds where none was settled in it.
            let settled = points[first.min(last)..=last].iter();
            let rates = settled.map(|point| point.values[2]);
            let (sum, count) = rates
                .filter(|rate| rate.is_finite())
                .fold((0.0, 0.0), |(sum, count), rate| (sum + rate, count + 1.0));
            sum / count
        });
        let line = Line::from(0, values.collect()).named("1Y");
        (line.into(), "")
    })
}
