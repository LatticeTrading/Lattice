//! The series a widget plots of one value over time: the stretch of a
//! history it plots ([`Range`]), how its line is drawn about a baseline
//! ([`Style`]), the bars a plot draws of its points ([`bars_of`]) and how
//! far they moved ([`moved`]).

use super::Mode;
use crate::{data::ferris::Candle, widgets::common::choice::Choice};

/// The stretch of a history plotted, counted back from its latest point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Range {
    Month,
    Quarter,
    Year,
    All,
}

impl Range {
    /// The one plotted until told otherwise.
    pub const DEFAULT: Self = Self::Year;

    /// The days it reaches back; `None` for all of the history.
    pub fn days(self) -> Option<f64> {
        match self {
            Self::Month => Some(30.0),
            Self::Quarter => Some(90.0),
            Self::Year => Some(365.0),
            Self::All => None,
        }
    }
}

impl Choice for Range {
    const ALL: &'static [Self] = &[Self::Month, Self::Quarter, Self::Year, Self::All];

    fn id(self) -> &'static str {
        match self {
            Self::Month => "30d",
            Self::Quarter => "90d",
            Self::Year => "1y",
            Self::All => "all",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Month => "30D",
            Self::Quarter => "90D",
            Self::Year => "1Y",
            Self::All => "All",
        }
    }
}

/// How a series' line is drawn about its baseline, which is its widget's
/// to say (what the series began at, no profit, the middle of a scale).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// A line, green above its baseline and red below it.
    Line,
    /// That line with the area between it and the baseline filled.
    Area,
}

impl Style {
    /// The one drawn until told otherwise.
    pub const DEFAULT: Self = Self::Line;

    /// How the plot draws it.
    pub fn mode(self) -> Mode {
        match self {
            Self::Line => Mode::Signed,
            Self::Area => Mode::SignedArea,
        }
    }
}

impl Choice for Style {
    const ALL: &'static [Self] = &[Self::Line, Self::Area];

    fn id(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Area => "area",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Area => "Area",
        }
    }
}

/// The series a plot draws of `points` (a time in Unix milliseconds and a
/// value, oldest first): a bar of one value a point, whole seconds apart
/// at least (of two in one second the later stays).
pub(crate) fn bars_of(points: impl IntoIterator<Item = (f64, f64)>) -> Vec<Candle> {
    let points = points.into_iter();
    let mut bars: Vec<Candle> = Vec::with_capacity(points.size_hint().0);
    for (time_ms, value) in points {
        if !time_ms.is_finite() || !value.is_finite() {
            continue;
        }
        let bar = Candle {
            time: (time_ms / 1000.0).floor(),
            open: value,
            high: value,
            low: value,
            close: value,
            volume: None,
        };
        match bars.last_mut() {
            Some(last) if last.time >= bar.time => {
                *last = Candle {
                    time: last.time,
                    ..bar
                };
            }
            _ => bars.push(bar),
        }
    }
    bars
}

/// How far `bars` moved from their first to their last, as a fraction;
/// nothing for fewer than two, or for a series that began at nothing.
pub(crate) fn moved(bars: &[Candle]) -> Option<f64> {
    match (bars.first(), bars.last()) {
        (Some(first), Some(last)) if bars.len() > 1 && first.close > 0.0 => {
            Some((last.close - first.close) / first.close)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_is_a_signed_line_with_its_area_filled_or_not() {
        assert_eq!(Style::Line.mode(), Mode::Signed);
        assert_eq!(Style::Area.mode(), Mode::SignedArea);
    }

    #[test]
    fn a_series_is_a_bar_a_point_and_reads_how_far_it_moved() {
        let bars = bars_of([
            (1_000.0, 10.0),
            (1_400.0, 11.0),
            (2_000.0, f64::NAN),
            (3_500.0, 15.0),
        ]);
        // Whole seconds; of two in one second the later stays.
        let read: Vec<(f64, f64)> = bars.iter().map(|bar| (bar.time, bar.close)).collect();
        assert_eq!(read, [(1.0, 11.0), (3.0, 15.0)]);
        assert!(
            bars.iter()
                .all(|bar| bar.open == bar.close && bar.high == bar.low)
        );
        assert_eq!(moved(&bars), Some((15.0 - 11.0) / 11.0));
        assert_eq!(moved(&bars[..1]), None);
        assert_eq!(moved(&bars_of([(0.0, 0.0), (1_000.0, 5.0)])), None);
        assert_eq!(moved(&[]), None);
    }
}
