//! The money flow index: of what was paid in the last `length` bars whose
//! typical price (the mean of the high, the low and the close) moved, how
//! much was in those where it rose, from 0 (none) to 100 (all of it). What
//! was paid in a bar is its typical price times its volume.
//!
//! Its first value is at bar `length`. Where the price never moved, or a
//! bar has no volume from its venue, there is none.

use super::{
    Over,
    series::{Line, Output},
    volume, vwap, window,
};

/// The lowest and the highest it reads, and the levels marked between.
pub(super) const RANGE: (f64, f64) = (0.0, 100.0);
pub(super) const GUIDES: [f64; 2] = [80.0, 20.0];

/// Its line over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over, length: usize) -> Output {
    let length = length.max(1);
    if let Some(note) = volume::missing(over) {
        return note.into();
    }
    // What was paid in each bar after the first whose price moved `way`.
    let paid = |way: fn(f64, f64) -> bool| -> Vec<f64> {
        let pairs = over.bars.windows(2);
        let paid = pairs.map(|pair| {
            let (before, price) = (vwap::typical(&pair[0]), vwap::typical(&pair[1]));
            let volume = volume::weight(&pair[1]);
            // A bar without volume is no number whichever way it went.
            if way(price, before) {
                price * volume
            } else {
                volume * 0.0
            }
        });
        window::sums(&paid.collect::<Vec<_>>(), length)
    };
    let (rose, fell) = (
        paid(|price, before| price > before),
        paid(|price, before| price < before),
    );
    let values = rose.iter().zip(&fell);
    let values = values.map(|(rose, fell)| 100.0 * rose / (rose + fell));
    Line::from(length, values.collect()).into()
}
