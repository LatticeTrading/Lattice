//! The on-balance volume: what traded in every bar that closed over the
//! one before, less what traded in every bar that closed under it, added
//! up from the oldest bar loaded. So its height says nothing (it is
//! another once older bars are there), only how it goes, and its row says
//! where it starts. A bar with no volume from its venue has no value.

use super::{
    Over,
    series::{Line, Note, Output},
    volume,
};

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over) -> Output {
    if let Some(note) = volume::missing(over) {
        return note.into();
    }
    let mut sum = 0.0;
    let mut before = None;
    let values = over.bars.iter().map(|bar| {
        let volume = volume::of(bar);
        let closed = before.replace(bar.close).unwrap_or(bar.close);
        let traded = volume.unwrap_or(0.0);
        if bar.close > closed {
            sum += traded;
        } else if bar.close < closed {
            sum -= traded;
        }
        volume.map_or(f64::NAN, |_| sum)
    });
    Output {
        lines: vec![Line::from(0, values.collect())],
        note: over.bars.first().map(|bar| Note::From(bar.time)),
        ..Output::default()
    }
}
