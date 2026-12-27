//! The volume-weighted moving average: the mean of the last `length`
//! closes, each weighing what traded in its bar. Its first value is at bar
//! `length - 1`; there is none where nothing traded, or a bar has no
//! volume from its venue.

use super::{
    Over,
    series::{Line, Output},
    volume, window,
};

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over, length: usize) -> Output {
    let length = length.max(1);
    if let Some(note) = volume::missing(over) {
        return note.into();
    }
    let paid = over.bars.iter().map(|bar| bar.close * volume::weight(bar));
    let paid = window::sums(&paid.collect::<Vec<_>>(), length);
    let traded = window::sums(&volume::weights(over.bars), length);
    let values = paid.iter().zip(&traded).map(|(paid, traded)| paid / traded);
    Line::from(length - 1, values.collect()).into()
}
