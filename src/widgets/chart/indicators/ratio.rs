//! The long/short ratio: how many of an exchange's accounts on the market
//! are long, or how much of what they hold is, in percent. Its row also says
//! how many are long for each that is short.

use super::{
    Over, fixed, history,
    series::{Line, Output},
};
use crate::data::ferris::Metric;

/// Whose it is.
pub(super) const OF: [&str; 3] = ["All accounts", "Top accounts", "Top positions"];
/// The level it is read against: as many long as short.
pub(super) const LINES: [f64; 1] = [50.0];

/// The metric of the choice `of` of [`OF`].
pub(super) fn metric(of: f64) -> Metric {
    match of as usize {
        0 => Metric::LongShortAccounts,
        1 => Metric::LongShortTopAccounts,
        _ => Metric::LongShortTopPositions,
    }
}

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over, of: f64) -> Output {
    history::over(over, metric(of), |past| {
        let standing = history::standing(over, past);
        let values = history::levels(over, past, &standing, |point, _| point.values[0]);
        (Line::from(0, values).into(), "")
    })
}

/// A share as it is written on the axis.
pub(super) fn text(long: f64) -> String {
    format!("{}%", fixed(long, 1))
}

/// A share as the row says it, with how many are long for each short one.
pub(super) fn said(long: f64) -> String {
    let ratio = long / (100.0 - long);
    if ratio.is_finite() {
        format!("{}  {}", text(long), fixed(ratio, 2))
    } else {
        text(long)
    }
}
