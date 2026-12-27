//! Open interest: the contracts open on the market, one side of them, in
//! coins or in what they are worth, as a line, or how much came and went in
//! each bar as columns about nothing.
//!
//! An exchange may say only one of the two: the other is worked out with the
//! close of the bar it is shown at, and the row says so. A bar in which no
//! new figure came has no change, rather than one of nothing.

use super::{
    Over, history,
    series::{Columns, Line, Output},
    volume,
};
use crate::{
    data::ferris::{HistoryPoint, Metric},
    format::signed_percent,
};

/// What it is counted in, and what of it is drawn.
pub(super) const UNITS: [&str; 2] = ["Coins", "Value"];
pub(super) const SHOWS: [&str; 2] = ["Level", "Change"];
/// The level its change is read against: none.
pub(super) const LINES: [f64; 1] = [0.0];
/// What the row says where the unit shown is worked out.
const WORKED_OUT: &str = "at this bar's price";

/// What it is over `over`'s bars in the choice `unit` of [`UNITS`], its
/// change or its level, or why it is nothing.
pub(super) fn over(over: &Over, unit: f64, change: bool) -> Output {
    let value = unit >= 1.0;
    history::over(over, Metric::OpenInterest, |past| {
        let standing = history::standing(over, past);
        let said = |point: &HistoryPoint| point.values[usize::from(value)];
        let levels = history::levels(over, past, &standing, |point, bar| {
            let [amount, worth, ..] = point.values;
            match (said(point), value) {
                (said, _) if said.is_finite() => said,
                (_, true) => amount * bar.close,
                (_, false) => worth / bar.close,
            }
        });
        let known = |point: &HistoryPoint| point.values[usize::from(!value)].is_finite();
        let worked_out = past
            .points
            .iter()
            .any(|point| !said(point).is_finite() && known(point));
        let pairs = levels.windows(2).zip(standing.windows(2));
        let moves = pairs.map(|(level, point)| {
            if point[0] == point[1] {
                f64::NAN
            } else {
                level[1] - level[0]
            }
        });
        let moves = Line::from(1, moves.collect());
        let output = if change {
            Output {
                columns: Some(Columns::signed(moves)),
                ..Output::default()
            }
        } else {
            Output {
                lines: vec![Line::from(0, levels)],
                moves: Some(moves),
                ..Output::default()
            }
        };
        (output, if worked_out { WORKED_OUT } else { "" })
    })
}

/// A change as it is written: signed.
pub(super) fn text(change: f64) -> String {
    let figure = volume::text(change);
    if change > 0.0 {
        format!("+{figure}")
    } else {
        figure
    }
}

/// A level as the row says it, with how much of it came or went (`moved`)
/// since the bar before, in percent.
pub(super) fn said(level: f64, moved: Option<f64>) -> String {
    let before = moved.map(|moved| moved / (level - moved));
    let part = before.filter(|part| part.is_finite());
    let part = part.map_or_else(|| "--".to_owned(), signed_percent);
    format!("{}  {part}", volume::text(level))
}
