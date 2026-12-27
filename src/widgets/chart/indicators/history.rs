//! A market's past ([`History`]) put on a chart's bars: what the kinds that
//! show one share ([`super::funding`], [`super::interest`],
//! [`super::premium`], [`super::ratio`], [`super::margin`],
//! [`super::liquidations`]).
//!
//! A history has points of its own, some step apart, and a bar has the last
//! one from before it ends ([`held`]): several bars the same one where they
//! are shorter than its step. A point is held for two of its steps. Past
//! that nothing is known, so the bar has none and the line breaks: a past
//! with a hole is never drawn as if it had stood still, or were nothing.

use super::{
    Over,
    series::{Note, Output},
    volume::OF_TWO,
};
use crate::data::ferris::{Candle, History, HistoryInterval, HistoryPoint, Metric, Past};

/// What a row says while there is nothing of the past yet, when it did not
/// come, and when it is empty.
pub(super) const LOADING: &str = "Loading history…";
const FAILED: &str = "History did not load: trying again…";
const NOTHING: &str = "No history yet";
/// What it says of a past whose older points are on their way, of one that
/// ends too early, and of one that is not all of it.
const LOADING_OLDER: &str = "loading older…";
const STALE: &str = "not up to date";
const PARTIAL: &str = "undercounts";

/// What `make` makes of the past of `metric` over `over`'s bars, with what
/// is to be said about that past after the remark `make` gives with it (none:
/// empty), or why there is none.
pub(super) fn over(
    over: &Over,
    metric: Metric,
    make: impl FnOnce(&History) -> (Output, &'static str),
) -> Output {
    let says = |why| Note::Says(why).into();
    if over.pair {
        return says(OF_TWO);
    }
    let history = match over.outside.past(metric) {
        None | Some(Past::Loading) => return says(LOADING),
        Some(Past::Failed) => return says(FAILED),
        Some(Past::Refused(why)) => return Note::Refused(why.clone()).into(),
        Some(Past::Here(history)) => history,
    };
    if history.points.is_empty() && history.start.is_none() {
        return says(if history.loading_older {
            LOADING
        } else {
            NOTHING
        });
    }
    let (output, remark) = make(history);
    let remarks = [
        remark,
        if history.partial { PARTIAL } else { "" },
        history.note.as_deref().unwrap_or(""),
        if history.stale { STALE } else { "" },
        if history.loading_older {
            LOADING_OLDER
        } else {
            ""
        },
    ];
    let remarks = remarks.into_iter().filter(|remark| !remark.is_empty());
    Output {
        note: Some(Note::Past {
            said: remarks.collect::<Vec<_>>().join(" · "),
            from: history.start,
        }),
        ..output
    }
}

/// When bar `at` of `over`'s ends (Unix seconds): as the next one opens, or
/// a step on from its open where none does then (the newest, and one before
/// a hole). A tick's is a hair after it.
pub(super) fn end(over: &Over, at: usize) -> f64 {
    let opened = over.bars[at].time;
    let Some(step) = over.step else {
        return opened.next_up();
    };
    // Months are not all as long as their step says.
    let next = over.bars.get(at + 1).map(|next| next.time);
    next.filter(|next| next - opened < 1.5 * step)
        .unwrap_or(opened + step)
}

/// The number of the last of `points` from before each of `over`'s bars
/// ends; none for a bar before the first, and for one that ends more than
/// `lasts` seconds (of the point by its number) after its point. The newest
/// bar has not ended: it is as late as it opened.
pub(super) fn held(
    over: &Over,
    points: &[HistoryPoint],
    lasts: impl Fn(usize) -> f64,
) -> Vec<Option<usize>> {
    let mut past = 0;
    let bars = over.bars.iter().enumerate();
    let held = bars.map(|(at, bar)| {
        let end = end(over, at);
        past += points[past..].partition_point(|point| point.time < end);
        let point = past.checked_sub(1)?;
        let time = points[point].time;
        let newest = at + 1 == over.bars.len();
        let seen = if newest { bar.time } else { end };
        (time >= bar.time || seen - time <= lasts(point)).then_some(point)
    });
    held.collect()
}

/// [`held`] for levels, each point held for two of `history`'s steps.
pub(super) fn standing(over: &Over, history: &History) -> Vec<Option<usize>> {
    let step = history.interval.map_or(0.0, HistoryInterval::seconds);
    held(over, &history.points, |_| 2.0 * step)
}

/// What `value` reads of the point each bar has ([`standing`]) at that bar;
/// no number for a bar without one.
pub(super) fn levels(
    over: &Over,
    history: &History,
    standing: &[Option<usize>],
    value: impl Fn(&HistoryPoint, &Candle) -> f64,
) -> Vec<f64> {
    let bars = over.bars.iter().zip(standing);
    let levels =
        bars.map(|(bar, point)| point.map_or(f64::NAN, |at| value(&history.points[at], bar)));
    levels.collect()
}
