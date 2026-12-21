//! The series a widget plots of one value over time: the stretch of a
//! history it plots ([`Range`]), how its line is drawn about a baseline
//! ([`Style`]), the bars a plot draws of its points ([`bars_of`]), how far
//! they moved ([`moved`]), and when the plot starts over on the whole of
//! them ([`Refit`]).

use std::cell::RefCell;

use super::{Mode, Plot, Viewport};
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

/// When a plot starts over on the whole of its series: another series
/// (`K` names it) does; the same one grown is followed until the user
/// looks elsewhere.
pub(crate) struct Refit<K>(RefCell<Option<(K, usize, u64)>>);

impl<K> Default for Refit<K> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<K: PartialEq> Refit<K> {
    /// Fits `plot` to the `points` of `series` when it should start over.
    pub fn fit(&self, plot: &Plot, series: K, points: usize) {
        let refit = match &*self.0.borrow() {
            None => true,
            Some((last, had, moves)) => {
                *last != series || (*had != points && *moves == plot.moves())
            }
        };
        if refit {
            *self.0.borrow_mut() = Some((series, points, plot.moves()));
            plot.viewport.set(Viewport::showing(points.max(2) as f64));
        }
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::element::{Runtime, create_root};

    use super::*;

    #[test]
    fn a_plot_follows_its_series_as_it_grows_until_the_user_moves_it() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let (root, ()) = create_root(|| {
            let plot = Plot::new(Mode::Line, 100.0);
            let refit = Refit::default();
            let looks = || plot.viewport.get_untracked();
            refit.fit(&plot, "tvl", 10);
            assert_eq!(looks(), Viewport::showing(10.0));
            // Grown, and never moved: the plot follows it.
            refit.fit(&plot, "tvl", 12);
            assert_eq!(looks(), Viewport::showing(12.0));
            // Moved by the user: the plot stays where they left it as the
            // series grows.
            plot.move_view(|view, _| Viewport {
                visible: 5.0,
                ..view
            });
            let left = looks();
            refit.fit(&plot, "tvl", 14);
            assert_eq!(looks(), left);
            // Another series starts over on the whole of it, and is
            // followed again.
            refit.fit(&plot, "fees", 14);
            assert_eq!(looks(), Viewport::showing(14.0));
            refit.fit(&plot, "fees", 15);
            assert_eq!(looks(), Viewport::showing(15.0));
            // A series of one point or none still has a plot to show.
            refit.fit(&plot, "none", 0);
            assert_eq!(looks(), Viewport::showing(2.0));
        });
        root.dispose();
    }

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
