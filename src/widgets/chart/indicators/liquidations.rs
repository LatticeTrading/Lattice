//! Liquidations: what the exchange closed by force in each bar, in the
//! quote asset: shorts, which are bought back, as a column up, and longs,
//! which are sold, as one down. An exchange that does not say which side it
//! was has one column of both.

use super::{
    Over, history,
    series::{Columns, Line, Note, Output},
    volume,
};
use crate::data::ferris::{HistoryInterval, Metric};

/// What its row says on a tick chart.
const ON_TICKS: &str = "No liquidations on a tick chart";
/// The level its columns stand on.
pub(super) const LINES: [f64; 1] = [0.0];

/// The bar of `over`'s that has what was closed in the `step` seconds from
/// `time` on: the one they begin in, or for more than a bar the one that
/// holds their end, once it is there. So each is in one bar.
fn bar_of(over: &Over, time: f64, step: f64) -> Option<usize> {
    let bars = over.bars;
    let long = over.step.is_some_and(|bar| step > bar);
    let end = time + step;
    let at = if long {
        bars.partition_point(|bar| bar.time < end)
    } else {
        bars.partition_point(|bar| bar.time <= time)
    };
    let at = at.checked_sub(1)?;
    let closes = history::end(over, at);
    let holds = if long {
        // A quiet time may have no bar where they end: the last before it.
        bars[at].time >= time && (end <= closes || at + 1 < bars.len())
    } else {
        time < closes
    };
    holds.then_some(at)
}

/// Its columns over `over`'s bars, or why there are none.
pub(super) fn over(over: &Over) -> Output {
    if over.ticks {
        return Note::Says(ON_TICKS).into();
    }
    history::over(over, Metric::Liquidations, |past| {
        let step = past.interval.map_or(0.0, HistoryInterval::seconds);
        // Longs, shorts, and both.
        let mut sums = [const { Vec::new() }; 3];
        for sums in &mut sums {
            sums.resize(over.bars.len(), f64::NAN);
        }
        for point in &past.points {
            let Some(at) = bar_of(over, point.time, step) else {
                continue;
            };
            for (sums, value) in sums.iter_mut().zip(point.values) {
                if value.is_finite() {
                    sums[at] = if sums[at].is_nan() {
                        value
                    } else {
                        sums[at] + value
                    };
                }
            }
        }
        let sided = |values: &[f64; 4]| values[0].is_finite() || values[1].is_finite();
        let sided = past.points.iter().any(|point| sided(&point.values));
        let [longs, shorts, both] = sums;
        let columns = if sided {
            let down = longs.into_iter().map(|closed| -closed);
            Columns::opposed(
                Line::from(0, shorts).named("Shorts"),
                Line::from(0, down.collect()).named("Longs"),
            )
        } else {
            Columns::muted(Line::from(0, both))
        };
        let output = Output {
            columns: Some(columns),
            ..Output::default()
        };
        (output, "")
    })
}

/// An amount closed as it is written, whichever side of nothing it is on.
pub(super) fn text(closed: f64) -> String {
    if closed == 0.0 {
        "0".to_owned()
    } else {
        volume::text(closed.abs())
    }
}
