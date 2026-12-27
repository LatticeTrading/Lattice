//! The average true range: how far a bar goes on average, the gap from
//! the close before it included, as Supertrend is computed from it
//! ([`supertrend::ranges`]: Wilder's average). Its first value is at bar
//! `length - 1`.

use super::{series::Line, supertrend};
use crate::data::ferris::Candle;

/// Its line over `bars` (oldest first).
pub(super) fn line(bars: &[Candle], length: usize) -> Line {
    Line::from(length.max(1) - 1, supertrend::ranges(bars, length))
}
