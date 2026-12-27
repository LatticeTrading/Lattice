//! Pivot points: from the high, the low and the close of the last full
//! period ([`Period`]: the UTC day, week or month), the price in their
//! middle (P) and levels above it (R1 and on) and under it (S1 and on),
//! which stand until the period ends ([`Method`] is how far away).
//!
//! A period counts when the chart holds all of it: one the oldest bar
//! loaded is in the middle of has no levels to give, nor has one the chart
//! has no bar of. While the newest bar has none for that, the chart is
//! asked for the bars the last full period needs ([`Output::wants`]) where
//! they are no more than [`MOST_WANTED`], and the row says that it is not
//! loaded. Bars must be shorter than the period.
//!
//! All but P keep off the plot's fitted prices ([`Line::aside`]): they may
//! be far from the bars.

use super::{
    Over,
    series::{Line, Note, Output},
    vwap::{DAY, Period},
};

/// The most bars before the oldest that are asked for.
const MOST_WANTED: f64 = 6_000.0;

/// What its row says while the last full `period` is not loaded.
const fn unloaded(period: Period) -> &'static str {
    match period {
        Period::Day => "Last full day not loaded: scroll back",
        Period::Week => "Last full week not loaded: scroll back",
        Period::Month => "Last full month not loaded: scroll back",
    }
}
/// What its row says on a tick chart, and over bars that are too long.
const ON_TICKS: &str = "No pivots on a tick chart";
const TOO_LONG_FOR_A_DAY: &str = "Needs bars shorter than a day";
const TOO_LONG: &str = "Needs bars of a day or less";

/// What the methods are called, in the order their input lists them
/// ([`Method::of`]).
pub(super) const METHODS: [&str; 3] = ["Classic", "Fibonacci", "Camarilla"];

/// How far from the middle the levels are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Method {
    /// Through the period's own high and low.
    Classic,
    /// 0.382, 0.618 and 1 of its range from the middle.
    Fibonacci,
    /// 1.1 times a twelfth, a sixth, a quarter and a half of its range
    /// from the close.
    Camarilla,
}

/// The names of the levels over the middle and under it, nearest first.
const LEVELS: [(&str, &str); 4] = [("R1", "S1"), ("R2", "S2"), ("R3", "S3"), ("R4", "S4")];

impl Method {
    /// The method its input's `value` picks: its number among
    /// [`METHODS`].
    pub fn of(value: f64) -> Self {
        match value as usize {
            0 => Self::Classic,
            1 => Self::Fibonacci,
            _ => Self::Camarilla,
        }
    }

    /// How many levels it has either side of the middle.
    fn count(self) -> usize {
        match self {
            Self::Classic | Self::Fibonacci => 3,
            Self::Camarilla => 4,
        }
    }

    /// The middle of a period that went from `low` to `high` and closed at
    /// `close`, and the levels over it and under it, nearest first
    /// ([`Self::count`] of them).
    fn levels(self, Held { high, low, close }: Held) -> (f64, [(f64, f64); 4]) {
        let middle = (high + low + close) / 3.0;
        let range = high - low;
        let about = |price: f64, parts: [f64; 4]| {
            parts.map(|part| (price + part * range, price - part * range))
        };
        let levels = match self {
            Self::Classic => [
                (2.0 * middle - low, 2.0 * middle - high),
                (middle + range, middle - range),
                (high + 2.0 * (middle - low), low - 2.0 * (high - middle)),
                (f64::NAN, f64::NAN),
            ],
            Self::Fibonacci => about(middle, [0.382, 0.618, 1.0, f64::NAN]),
            Self::Camarilla => about(close, [1.1 / 12.0, 1.1 / 6.0, 1.1 / 4.0, 1.1 / 2.0]),
        };
        (middle, levels)
    }
}

/// What a period's bars reached so far.
#[derive(Clone, Copy)]
struct Held {
    high: f64,
    low: f64,
    close: f64,
}

/// When the period before the one `time` is in began.
fn before(time: f64, period: Period) -> f64 {
    let last = period.number(time) - 1;
    let mut day = (time / DAY).floor();
    while period.number((day - 1.0) * DAY) >= last {
        day -= 1.0;
    }
    day * DAY
}

/// Its lines over `over`'s bars (P, then the levels over and under it by
/// turns, nearest first), or why there is none.
pub(super) fn over(over: &Over, period: Period, method: Method) -> Output {
    let Some(step) = over.step.filter(|_| !over.ticks) else {
        return Note::Says(ON_TICKS).into();
    };
    match period {
        Period::Day if step >= DAY => return Note::Says(TOO_LONG_FOR_A_DAY).into(),
        _ if step > DAY => return Note::Says(TOO_LONG).into(),
        _ => {}
    }
    let (Some(oldest), Some(newest)) = (over.bars.first(), over.bars.last()) else {
        return Output::default();
    };

    let count = method.count();
    let none = (f64::NAN, [(f64::NAN, f64::NAN); 4]);
    let mut levels = none;
    let mut lines: Vec<Vec<f64>> = (0..=2 * count)
        .map(|_| Vec::with_capacity(over.bars.len()))
        .collect();
    let mut restarts = Vec::new();
    // The period the bars are in: its number, what they reached in it, and
    // whether the chart holds it from its start on.
    let mut number = period.number(oldest.time);
    let mut held: Option<Held> = None;
    let mut whole = number != period.number(oldest.time - step);
    for (at, bar) in over.bars.iter().enumerate() {
        let now = period.number(bar.time);
        if now != number {
            let last = held.take().filter(|_| whole && now == number + 1);
            levels = last.map_or(none, |last| method.levels(last));
            restarts.push(at);
            (number, whole) = (now, true);
        }
        held = Some(held.map_or(
            Held {
                high: bar.high,
                low: bar.low,
                close: bar.close,
            },
            |held| Held {
                high: held.high.max(bar.high),
                low: held.low.min(bar.low),
                close: bar.close,
            },
        ));
        lines[0].push(levels.0);
        for (at, (up, down)) in levels.1.iter().take(count).enumerate() {
            lines[1 + 2 * at].push(*up);
            lines[2 + 2 * at].push(*down);
        }
    }

    let missing = levels.0.is_nan();
    let wanted = ((oldest.time - before(newest.time, period)) / step).ceil();
    let names = LEVELS.iter().flat_map(|(up, down)| [*up, *down]);
    let names = std::iter::once("P").chain(names);
    let lines = lines.into_iter().zip(names).map(|(values, name)| {
        let line = Line::from(0, values)
            .restarting(restarts.clone())
            .named(name)
            .tagged();
        if name == "P" {
            line
        } else {
            line.quiet().aside()
        }
    });
    Output {
        lines: lines.collect(),
        note: missing.then(|| Note::Says(unloaded(period))),
        wants: if missing && (0.0..=MOST_WANTED).contains(&wanted) {
            wanted as usize
        } else {
            0
        },
        ..Output::default()
    }
}
