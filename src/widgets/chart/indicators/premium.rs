//! The premium: how far the mark price is over the index, in basis points,
//! as the Basis Monitor has it now. Where an exchange's past is not of those
//! two prices, the row says of which.

use super::{
    Over, fixed, history,
    series::{Line, Output},
};
use crate::data::ferris::Metric;

/// The level it is read against: the mark is the index.
pub(super) const LINES: [f64; 1] = [0.0];

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over) -> Output {
    history::over(over, Metric::Premium, |past| {
        let standing = history::standing(over, past);
        let values = history::levels(over, past, &standing, |point, _| point.values[0] * 100.0);
        let measured = match past.method.as_deref() {
            Some("impact") => "impact price, hourly",
            Some("markOverSpot") => "mark over spot",
            _ => "",
        };
        (Line::from(0, values).into(), measured)
    })
}

/// A premium as it is written: signed, as the Basis Monitor's.
pub(super) fn text(value: f64) -> String {
    let figure = fixed(value, 2);
    if value > 0.0 && figure != "0.00" {
        format!("+{figure} bps")
    } else {
        format!("{figure} bps")
    }
}
