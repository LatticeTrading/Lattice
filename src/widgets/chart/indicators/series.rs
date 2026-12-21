//! An indicator's lines over a series ([`Line`]), and those of every
//! indicator of a chart ([`Computed`]): what the chart's session computes
//! from its bars when one of them or an indicator changes, which the
//! layer draws, the legend reads and the plot's fitted prices make room
//! for. An indicator that is read from the plot's buckets instead has
//! columns ([`Columns`]) and no line.
//!
//! A line may be displaced in time ([`Line::shifted`]): its values are
//! then at other bars than the ones they were computed from, and past the
//! newest bar where it is displaced ahead, in the empty slots the plot
//! has right of it. A kind may ask for the area between two of its lines
//! to be filled ([`Fill`]), and say something about its lines beside
//! their values ([`Note`]: why it has none, where it starts).

use super::{Indicator, Placement};
use crate::data::ferris::Candle;

/// One line of an indicator over a series: a value a bar from bar `first`
/// on. The bars before it have none: too few came before them to compute
/// one from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    first: usize,
    values: Vec<f64>,
    /// Drawn fainter than the indicator's main line: a band about it.
    quiet: bool,
    /// The bars it starts over at, oldest first: each the first of a
    /// period whose values owe nothing to the one before, so the line is
    /// not joined to it from the bar before.
    restarts: Vec<usize>,
    /// Whether it is under the bars (a rising trend) from its first value,
    /// where it is a trend's line: it changes sides at each of `restarts`,
    /// and is drawn in the rising bars' color under them and the falling
    /// ones' over them. None for a line in its indicator's color.
    rising: Option<bool>,
    /// How many colors after its indicator's, in the order new indicators
    /// take them, it is drawn in: 0 for the indicator's own.
    color_after: usize,
}

/// The area between two lines of an indicator, which the layer fills
/// under them: by their numbers among the indicator's lines. It is in the
/// rising bars' color, faint, where `above` is over `below`, and in the
/// falling ones' where it is under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fill {
    pub above: usize,
    pub below: usize,
}

/// What an indicator says about its lines over a series, beside their
/// values in the legend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Note {
    /// Why it draws as it does, or not at all.
    Says(&'static str),
    /// The time (Unix seconds, a bar's) its line starts from.
    From(f64),
}

impl Line {
    /// The line of `values`, the first of them bar `first`'s.
    pub fn from(first: usize, values: Vec<f64>) -> Self {
        Self {
            first,
            values,
            quiet: false,
            restarts: Vec::new(),
            rising: None,
            color_after: 0,
        }
    }

    /// It displaced `by` bars in time: ahead of the bars its values were
    /// computed from (past the newest one too) or, under zero, back from
    /// them, where the values that would be before the first bar go.
    pub fn shifted(mut self, by: isize) -> Self {
        let first = self.first as isize + by;
        let cut = first.min(0).unsigned_abs().min(self.values.len());
        self.values.drain(..cut);
        self.first = first.max(0) as usize;
        let restarts = self.restarts.iter();
        self.restarts = restarts
            .filter_map(|bar| usize::try_from(*bar as isize + by).ok())
            .collect();
        self
    }

    /// It in the rising bars' color (`rising`) or the falling ones' from
    /// end to end, as a trend's line that never changes sides is.
    pub fn sided(mut self, rising: bool) -> Self {
        self.rising = Some(rising);
        self
    }

    /// It in the color `steps` after its indicator's, in the order new
    /// indicators take them: what tells an indicator's main lines apart.
    pub fn colored_after(mut self, steps: usize) -> Self {
        self.color_after = steps;
        self
    }

    /// How many colors after its indicator's it is drawn in.
    pub fn color_after(&self) -> usize {
        self.color_after
    }

    /// It starting over at each of the bars `at`, oldest first.
    pub fn restarting(mut self, at: Vec<usize>) -> Self {
        self.restarts = at;
        self
    }

    /// Whether it starts over after bar `from`, at bar `to` or before it:
    /// the two are not joined then.
    pub fn restarts(&self, from: usize, to: usize) -> bool {
        let next = self.restarts.partition_point(|bar| *bar <= from);
        self.restarts.get(next).is_some_and(|bar| *bar <= to)
    }

    /// It as a trend's line: under the bars from its first value
    /// (`rising`) or over them, and changing sides at each of the bars
    /// `flips`, oldest first, where it starts over.
    pub fn trending(mut self, rising: bool, flips: Vec<usize>) -> Self {
        self.rising = Some(rising);
        self.restarts = flips;
        self
    }

    /// Whether it is drawn in the bars' colors, as a trend's line is.
    pub fn is_trend(&self) -> bool {
        self.rising.is_some()
    }

    /// Whether it is under the bars at bar `bar` (a rising trend) or over
    /// them, where it is a trend's line; none for another.
    pub fn rising_at(&self, bar: usize) -> Option<bool> {
        let flips = self.restarts.partition_point(|flip| *flip <= bar);
        Some(self.rising? ^ (flips % 2 == 1))
    }

    /// It drawn fainter.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    pub fn is_quiet(&self) -> bool {
        self.quiet
    }

    /// The bar past the last it has a value at: 0 for one without any.
    pub fn end(&self) -> usize {
        if self.values.is_empty() {
            0
        } else {
            self.first + self.values.len()
        }
    }

    /// Its value at bar `bar`; none before its first value, past its last
    /// and where it is no number.
    pub fn at(&self, bar: usize) -> Option<f64> {
        let value = *self.values.get(bar.checked_sub(self.first)?)?;
        value.is_finite().then_some(value)
    }

    /// The lowest and highest it goes over bars `from..to`; none where it
    /// has no value.
    pub fn reach(&self, from: usize, to: usize) -> Option<(f64, f64)> {
        let from = from.saturating_sub(self.first);
        let to = to.saturating_sub(self.first).min(self.values.len());
        let values = self.values.get(from..to)?.iter();
        let reach = values
            .filter(|value| value.is_finite())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
        (reach.0 <= reach.1).then_some(reach)
    }
}

/// What an indicator draws of each bucket of the plot, where it draws a
/// column a bucket and no line: a value of the bucket as the plot merged
/// its bars (what traded in it).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Columns {
    /// The bucket's value; none where it has none.
    pub of: fn(&Candle) -> Option<f64>,
    /// What its row says where no bucket of the plot has a value.
    pub missing: &'static str,
    /// What its row says on a tick chart, where it has nothing to show of
    /// single trades; none for one that shows them as it does bars.
    pub on_ticks: Option<&'static str>,
}

impl Columns {
    /// Whether it has something to show of a series that is a tick
    /// chart's (`ticks`) or not.
    pub fn shows(&self, ticks: bool) -> bool {
        !(ticks && self.on_ticks.is_some())
    }
}

/// A chart's indicators over its series: each as it was computed with its
/// lines (none for a hidden one), in the settings' order, what each says
/// about them, how many bars the series had, and whether they are ticks.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Computed {
    bars: usize,
    ticks: bool,
    /// For each, whether any bar of the series has a value for its
    /// columns; so for one that has none.
    valued: Vec<bool>,
    all: Vec<(Indicator, Vec<Line>)>,
    /// What each says about its lines, in the same order.
    notes: Vec<Option<Note>>,
}

impl Computed {
    /// `indicators` over `bars` (oldest first).
    pub fn of(indicators: &[Indicator], bars: &[Candle]) -> Self {
        Self {
            bars: bars.len(),
            ticks: false,
            valued: indicators
                .iter()
                .map(|indicator| {
                    let columns = indicator.kind().columns();
                    columns.is_none_or(|columns| bars.iter().any(|bar| (columns.of)(bar).is_some()))
                })
                .collect(),
            all: indicators
                .iter()
                .map(|indicator| (indicator.clone(), indicator.lines(bars)))
                .collect(),
            notes: indicators
                .iter()
                .map(|indicator| indicator.note(bars))
                .collect(),
        }
    }

    /// They over a tick chart's points, each a trade and not a bar.
    #[must_use]
    pub fn of_ticks(mut self) -> Self {
        self.ticks = true;
        self
    }

    /// Whether the series is a tick chart's.
    pub fn ticks(&self) -> bool {
        self.ticks
    }

    /// Whether any bar of the series has a value for the columns of the
    /// settings' indicator `at`.
    pub fn valued(&self, at: usize) -> bool {
        self.valued.get(at).copied().unwrap_or(true)
    }

    /// Whether the chart has no indicator.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Whether none of them has a line or columns to draw: there is none,
    /// or each is hidden.
    pub fn is_blank(&self) -> bool {
        self.all.iter().all(|(indicator, lines)| {
            lines.is_empty() && (indicator.hidden() || indicator.kind().columns().is_none())
        })
    }

    /// How many bars the series they were computed over had.
    pub fn bars(&self) -> usize {
        self.bars
    }

    /// Each indicator with its lines, in the settings' order.
    pub fn each(&self) -> impl Iterator<Item = (&Indicator, &[Line])> {
        self.all
            .iter()
            .map(|(indicator, lines)| (indicator, lines.as_slice()))
    }

    /// The lines of the settings' indicator `at`, which is `indicator`
    /// there; none until it is computed as it is now (the settings change
    /// a frame before it is).
    pub fn lines_of(&self, at: usize, indicator: &Indicator) -> Option<&[Line]> {
        let (computed, lines) = self.all.get(at)?;
        (computed == indicator).then_some(lines.as_slice())
    }

    /// What the settings' indicator `at`, which is `indicator` there, says
    /// about its lines; nothing until it is computed as it is now.
    pub fn note_of(&self, at: usize, indicator: &Indicator) -> Option<Note> {
        let (computed, _) = self.all.get(at)?;
        (computed == indicator).then(|| *self.notes.get(at)?)?
    }

    /// The bar past the last any of their lines has a value at: past the
    /// series' newest where one is displaced ahead of it.
    pub fn end(&self) -> usize {
        let lines = self.all.iter().flat_map(|(_, lines)| lines);
        lines.map(Line::end).max().unwrap_or(0)
    }

    /// The lowest and highest price the plot's fitted range makes room
    /// for beside `bars` (the series they were computed over, as the plot
    /// draws them, which is what it fits) where it shows slots `from..to`:
    /// what their lines reach over the bars there and, where the plot
    /// shows the empty slots past the newest bar, what the lines displaced
    /// ahead reach in those, no further than half the span of what shows
    /// over the bars either side of it. So a cloud ahead of the bars shows
    /// where it is near them, and never takes more than half the plot
    /// from them.
    pub fn room(&self, bars: &[Candle], from: usize, to: usize) -> Option<(f64, f64)> {
        let over = self.reach(from, to.min(bars.len()));
        let ahead = (to > bars.len())
            .then(|| self.reach(from.max(bars.len()), to))
            .flatten();
        let Some((lowest, highest)) = ahead else {
            return over;
        };
        let shown = bars.get(from.min(bars.len())..).unwrap_or_default().iter();
        let shown = shown.fold(over, |reach, bar| {
            let (low, high) = reach.unwrap_or((bar.low, bar.high));
            Some((low.min(bar.low), high.max(bar.high)))
        });
        let Some((low, high)) = shown else {
            return ahead;
        };
        let most = (high - low) / 2.0;
        Some((
            low.min(lowest.max(low - most)),
            high.max(highest.min(high + most)),
        ))
    }

    /// The lowest and highest any of their lines on the bars' prices goes
    /// over bars `from..to` (what the plot's fitted prices make room for);
    /// none where none has a value. One in a pane, or on a scale of its
    /// own, is not on them.
    pub fn reach(&self, from: usize, to: usize) -> Option<(f64, f64)> {
        let priced = self.all.iter().filter(|(indicator, _)| {
            indicator.kind().priced() && indicator.placement() == Placement::Over
        });
        let lines = priced.flat_map(|(_, lines)| lines);
        lines
            .filter_map(|line| line.reach(from, to))
            .reduce(|(low, high), (lowest, highest)| (low.min(lowest), high.max(highest)))
    }
}
