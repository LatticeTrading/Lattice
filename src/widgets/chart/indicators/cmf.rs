//! The Chaikin money flow: of what traded in the last `length` bars, how
//! much was in bars that closed near their high, less how much in ones
//! that closed near their low, from -1 to 1. A bar counts its volume by
//! where its close is between its low (-1) and its high (1); one that
//! never left one price counts nothing of it.
//!
//! Its first value is at bar `length - 1`; there is none where nothing
//! traded, or a bar has no volume from its venue. A tick is one price, so
//! a tick chart has none.

use super::{
    Over,
    series::{Line, Note, Output},
    volume, window,
};

/// The level it is read against.
pub(super) const LINES: [f64; 1] = [0.0];

/// What its row says on a tick chart.
const ON_TICKS: &str = "No range to measure in on a tick chart";

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over, length: usize) -> Output {
    let length = length.max(1);
    if over.ticks {
        return Note::Says(ON_TICKS).into();
    }
    if let Some(note) = volume::missing(over) {
        return note.into();
    }
    let flows = over.bars.iter().map(|bar| {
        let span = bar.high - bar.low;
        let within = if span > 0.0 {
            ((bar.close - bar.low) - (bar.high - bar.close)) / span
        } else {
            0.0
        };
        within * volume::weight(bar)
    });
    let flows = window::sums(&flows.collect::<Vec<_>>(), length);
    let traded = window::sums(&volume::weights(over.bars), length);
    let values = flows
        .iter()
        .zip(&traded)
        .map(|(flow, traded)| flow / traded);
    Line::from(length - 1, values.collect()).into()
}
