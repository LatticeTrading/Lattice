//! The anchored volume-weighted average price: what a unit traded cost on
//! average since a moment the user chose (its anchor: a time, Unix seconds
//! as a bar's), where [`super::vwap`]'s starts over with each day, week or
//! month. It is that module's average ([`vwap::averaged`]) over the bars
//! from the anchor's on, of one period.
//!
//! The anchor is a time and not a bar, so it holds on another market and
//! at another interval. The line starts ([`Start`]) at the bar the anchor
//! is in: the last that opened by then, while the anchor is within how
//! long the series' bars last (the shortest time between two of them: a
//! candle's length, next to nothing for ticks, and nothing without two
//! apart), and otherwise the first bar after it. So at a longer interval
//! it takes in the whole candle the anchor falls in, and what its row of
//! the legend says is the time it starts from ([`Note::From`]).
//!
//! It draws nothing, and its row says why ([`Note::Says`]), while it has
//! no anchor yet, while the anchor is before the oldest bar loaded (the
//! average from a later bar would be another number: it shows once the
//! history reaches back to it), while it is after the newest bar, and
//! where nothing traded since: on a market whose venue does not say what
//! traded.

use super::{
    series::{Line, Note},
    vwap,
};
use crate::data::ferris::Candle;

/// What its row says where it has no line.
const NO_ANCHOR: &str = "No anchor: pick a bar from its settings";
const BEFORE: &str = "Anchor is before the loaded history";
const AFTER: &str = "Anchor is after the newest bar";
const NO_VOLUME: &str = "This market reports no volume";
const NO_TRADES: &str = "Nothing traded since the anchor";

/// Where an anchor is among a series' bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    /// The bar the line starts at.
    At(usize),
    /// Before the oldest bar.
    Before,
    /// After the newest bar ended.
    After,
}

/// Where `anchor` is among `bars` (oldest first); none without a bar.
fn start(bars: &[Candle], anchor: f64) -> Option<Start> {
    let first = bars.first()?;
    if anchor < first.time {
        return Some(Start::Before);
    }
    // How long a bar lasts: the shortest time between two of them, and no
    // time where none are apart (one bar, or prints all at one time).
    let gaps = bars.windows(2).map(|pair| pair[1].time - pair[0].time);
    let lasts = gaps
        .filter(|gap| *gap > 0.0)
        .reduce(f64::min)
        .unwrap_or(0.0);
    // The first bar of its time, where one opened then (prints may share
    // a time), else the last that opened before.
    let opened = bars.partition_point(|bar| bar.time < anchor);
    let at = match bars.get(opened) {
        Some(bar) if bar.time == anchor => return Some(Start::At(opened)),
        _ => opened - 1,
    };
    if anchor < bars[at].time + lasts {
        Some(Start::At(at))
    } else if opened < bars.len() {
        Some(Start::At(opened))
    } else {
        Some(Start::After)
    }
}

/// Its line over `bars` (oldest first) from `anchor`; none where it has
/// nowhere to start.
pub(super) fn lines(bars: &[Candle], anchor: Option<f64>) -> Vec<Line> {
    match anchor.and_then(|anchor| start(bars, anchor)) {
        Some(Start::At(bar)) => {
            vec![vwap::averaged(&bars[bar..], |_| 0).shifted(bar as isize)]
        }
        _ => Vec::new(),
    }
}

/// What it says about its line over `bars` from `anchor`: the time it
/// starts from, or why it has none; nothing without a bar.
pub(super) fn note(bars: &[Candle], anchor: Option<f64>) -> Option<Note> {
    let Some(anchor) = anchor else {
        return Some(Note::Says(NO_ANCHOR));
    };
    let bar = match start(bars, anchor)? {
        Start::At(bar) => bar,
        Start::Before => return Some(Note::Says(BEFORE)),
        Start::After => return Some(Note::Says(AFTER)),
    };
    let since = &bars[bar..];
    let traded = |volume: &f64| volume.is_finite() && *volume > 0.0;
    Some(if since.iter().all(|bar| bar.volume.is_none()) {
        Note::Says(NO_VOLUME)
    } else if !since
        .iter()
        .any(|bar| bar.volume.as_ref().is_some_and(traded))
    {
        Note::Says(NO_TRADES)
    } else {
        Note::From(since[0].time)
    })
}
