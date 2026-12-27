//! The realized volatility: how much the closes moved, as the standard
//! deviation of the last `length` changes between them (their natural
//! logarithms' differences, a sample's deviation), in percent and scaled
//! from the bar's length to a year of 365 days, which markets that never
//! close trade through. Its first value is at bar `length`.
//!
//! A tick chart's points are no length of time apart, so it has none.

use super::{
    Over,
    series::{Line, Note, Output},
    window,
};

/// The seconds in a year of 365 days.
const YEAR: f64 = 365.0 * 86_400.0;
/// What its row says on a tick chart.
const ON_TICKS: &str = "No volatility on a tick chart";

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over, length: usize) -> Output {
    let Some(step) = over.step.filter(|_| !over.ticks) else {
        return Note::Says(ON_TICKS).into();
    };
    // A sample of one has no deviation.
    let length = length.max(2);
    let changes = over.bars.windows(2);
    let changes: Vec<f64> = changes
        .map(|pair| (pair[1].close / pair[0].close).ln())
        .collect();
    let squares: Vec<f64> = changes.iter().map(|change| change * change).collect();
    let (sums, squares) = (
        window::sums(&changes, length),
        window::sums(&squares, length),
    );
    let (count, year) = (length as f64, (YEAR / step).sqrt());
    let values = sums.iter().zip(&squares).map(|(sum, squares)| {
        let spread = (squares - sum * sum / count) / (count - 1.0);
        // Rounding may leave a little under nothing, and no number stays
        // none.
        let spread = if spread < 0.0 { 0.0 } else { spread };
        100.0 * spread.sqrt() * year
    });
    Line::from(length, values.collect()).into()
}
