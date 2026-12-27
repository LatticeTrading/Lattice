//! What is taken over each run of bars in a row that several kinds share:
//! the sum of the values in it, and their mean.
//!
//! A value that is no number (a bar whose venue sent no volume, a bar on
//! which a ratio has nothing under it) makes every run it is in none, and
//! no other: nothing missing is counted as nothing.

/// The sum of each `length` of `values` in a row: one a value from the
/// `length`th on, none while they are fewer.
///
/// Each run is the end of one block of `length` values and the start of
/// the next, so it is added up and never taken away from: a run after a
/// large value has nothing of it left, and one of zeros is exactly zero.
pub(super) fn sums(values: &[f64], length: usize) -> Vec<f64> {
    let length = length.max(1);
    let Some(last) = values.len().checked_sub(length) else {
        return Vec::new();
    };
    let mut sums = Vec::with_capacity(last + 1);
    // What a block sums to from each of its values on.
    let mut rest = vec![0.0; length];
    for block in (0..=last).step_by(length) {
        let mut sum = 0.0;
        for (rest, value) in rest.iter_mut().zip(&values[block..block + length]).rev() {
            sum += value;
            *rest = sum;
        }
        let mut next = 0.0;
        for (at, rest) in rest.iter().enumerate() {
            sums.push(rest + next);
            let Some(value) = values.get(block + length + at) else {
                break;
            };
            next += value;
        }
    }
    sums
}

/// The mean of each `length` of `values` in a row, as [`sums`] has them.
pub(super) fn means(values: &[f64], length: usize) -> Vec<f64> {
    let mut means = sums(values, length);
    for mean in &mut means {
        *mean /= length.max(1) as f64;
    }
    means
}
