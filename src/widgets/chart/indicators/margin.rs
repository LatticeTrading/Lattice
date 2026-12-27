//! Margin positions: what is held long or short on margin on a spot market,
//! in its base asset. One side at a time: there may be hundreds of times as
//! much of one as of the other, which one scale cannot show.

use super::{
    Over, history,
    series::{Line, Output},
};
use crate::data::ferris::Metric;

/// The side it shows.
pub(super) const SIDES: [&str; 2] = ["Longs", "Shorts"];

/// The line of the choice `side` of [`SIDES`] over `over`'s bars, or why
/// there is none.
pub(super) fn over(over: &Over, side: f64) -> Output {
    let side = usize::from(side >= 1.0);
    history::over(over, Metric::MarginPositions, |past| {
        let standing = history::standing(over, past);
        let values = history::levels(over, past, &standing, |point, _| point.values[side]);
        (Line::from(0, values).into(), "")
    })
}
