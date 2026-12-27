//! An indicator's lines over a series ([`Line`]), and those of every
//! indicator of a chart ([`Computed`]): what the chart's session computes
//! from its bars ([`Over`]) when one of them or an indicator changes, which
//! the layer draws, the legend reads and the plot's fitted prices make room
//! for. An indicator may have columns beside its lines, or instead of them
//! ([`Columns`]): a value a bar too, and a rule for what the column of a
//! bucket of several bars is ([`Merge`]).
//!
//! A line may be displaced in time ([`Line::shifted`]): its values are
//! then at other bars than the ones they were computed from, and past the
//! newest bar where it is displaced ahead, in the empty slots the plot
//! has right of it. A kind may ask for the area between two of its lines
//! to be filled ([`Fill`]), and say something about its lines beside
//! their values ([`Note`]: why it shows nothing, where it starts).

use std::{ops::Range, rc::Rc};

use super::{Cone, Implied, Indicator, Interest, Placement, both};
use crate::data::ferris::{Candle, Metric, Past, oi_profile::Profile};

/// What indicators are computed over: a chart's bars, and what else is
/// known of them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Over<'a> {
    /// Oldest first.
    pub bars: &'a [Candle],
    /// How long a bar lasts, in seconds; none for ticks, which come when
    /// they come.
    pub step: Option<f64>,
    /// The bars are a tick chart's points: each a trade, not a bar.
    pub ticks: bool,
    /// The bars are made of two markets' (their ratio, their spread), so
    /// nothing one market says of itself is theirs.
    pub pair: bool,
    /// What indicators read that the bars do not say.
    pub outside: &'a Outside,
}

/// What indicators read that is not in the chart's bars: what a kind fed by
/// another source needs is a member here, which the chart's session fills.
#[derive(Debug, Default)]
pub(crate) struct Outside {
    /// The past of each metric an indicator shows
    /// ([`Indicator::metric`](super::Indicator::metric)).
    pub pasts: Vec<(Metric, Past)>,
    /// What options say of the coin charted; none while no indicator reads
    /// it.
    pub implied: Option<Implied>,
    /// The market's open interest by price; none while no indicator shows
    /// it.
    pub interest: Option<Interest>,
    /// The time now (Unix seconds); none while the newest bar is not the
    /// market's now.
    pub now: Option<f64>,
}

impl Outside {
    /// The past of `metric`; none before the session asked for it.
    pub fn past(&self, metric: Metric) -> Option<&Past> {
        let mut pasts = self.pasts.iter();
        pasts.find_map(|(of, past)| (*of == metric).then_some(past))
    }
}

/// What an indicator is over a series.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Output {
    pub lines: Vec<Line>,
    /// Its columns, which are drawn under its lines.
    pub columns: Option<Columns>,
    /// The range ahead of the bars, for the one kind that has it.
    pub cone: Option<Cone>,
    /// The open interest at each price, for the one kind that has it.
    pub profile: Option<Rc<Profile>>,
    /// How far its level moved in each bar, where its row says so: not
    /// drawn.
    pub moves: Option<Line>,
    /// What it says about them.
    pub note: Option<Note>,
    /// How many bars before the oldest it needs to show what the newest
    /// has: the chart asks for them.
    pub wants: usize,
}

impl From<Vec<Line>> for Output {
    fn from(lines: Vec<Line>) -> Self {
        Self {
            lines,
            ..Self::default()
        }
    }
}

impl From<Line> for Output {
    fn from(line: Line) -> Self {
        vec![line].into()
    }
}

/// Nothing but what it says: why it shows nothing.
impl From<Note> for Output {
    fn from(note: Note) -> Self {
        Self {
            note: Some(note),
            ..Self::default()
        }
    }
}

/// An indicator's columns over a series, from nothing up or down to each
/// one's value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Columns {
    values: Line,
    /// A second column a bar, down from nothing where the first goes up.
    against: Option<Line>,
    merge: Merge,
    paint: Paint,
}

/// What color a column is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paint {
    /// Its bucket's rise or fall.
    Bar,
    /// The side of nothing it is on.
    Side,
    /// Neither: it is of no side.
    Muted,
}

/// What the column of a bucket of several bars is, where the plot is
/// zoomed out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Merge {
    /// The newest bar's value: a level, which a line there has too.
    Last,
    /// What the bars' values add up to: amounts.
    Sum,
}

impl Columns {
    /// Columns of levels (`values`), each in the color of the side of
    /// nothing it is on.
    pub fn last(values: Line) -> Self {
        Self {
            values,
            against: None,
            merge: Merge::Last,
            paint: Paint::Side,
        }
    }

    /// Columns of what traded in each bar (`values`), which add up, each in
    /// the color of its bucket's rise or fall.
    pub fn summed(values: Line) -> Self {
        Self {
            values,
            against: None,
            merge: Merge::Sum,
            paint: Paint::Bar,
        }
    }

    /// Columns of what came or went in each bar (`values`), which add up,
    /// each in the color of the side of nothing it is on.
    pub fn signed(values: Line) -> Self {
        Self {
            paint: Paint::Side,
            ..Self::summed(values)
        }
    }

    /// Two columns a bar of what adds up: `up` from nothing up and `down`,
    /// whose values are under it, down, each in its side's color.
    pub fn opposed(up: Line, down: Line) -> Self {
        Self {
            against: Some(down),
            ..Self::signed(up)
        }
    }

    /// Columns of what adds up and has no side.
    pub fn muted(values: Line) -> Self {
        Self {
            paint: Paint::Muted,
            ..Self::summed(values)
        }
    }

    /// The column of the bucket of `bars`, the first of the two where it
    /// has two; none where they have no value.
    #[cfg(test)]
    pub fn of(&self, bars: Range<usize>) -> Option<f64> {
        self.merged(&self.values, bars)
    }

    fn merged(&self, values: &Line, mut bars: Range<usize>) -> Option<f64> {
        match self.merge {
            Merge::Last => values.at(bars.next_back()?),
            Merge::Sum => bars
                .filter_map(|bar| values.at(bar))
                .reduce(|sum, more| sum + more),
        }
    }

    /// Each column of the bucket of `bars` with what the legend calls it,
    /// where it says more than its value; no value where the bars have none.
    pub fn each(
        &self,
        bars: Range<usize>,
    ) -> impl Iterator<Item = (Option<&'static str>, Option<f64>)> {
        let all = std::iter::once(&self.values).chain(&self.against);
        all.map(move |values| (values.name(), self.merged(values, bars.clone())))
    }

    /// Whether a column of `bucket`, which has `value`, is in the rising
    /// bars' color or the falling ones'; none for no value with no side,
    /// and for one of no side.
    pub fn rises(&self, value: Option<f64>, bucket: &Candle) -> Option<bool> {
        match self.paint {
            Paint::Bar => Some(bucket.close >= bucket.open),
            // Nothing on the side under nothing is still of that side.
            Paint::Side => value.map(f64::is_sign_positive),
            Paint::Muted => None,
        }
    }

    /// Whether they are of no side.
    pub fn is_muted(&self) -> bool {
        self.paint == Paint::Muted
    }
}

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
    /// What tells it from the indicator's other lines (`Signal`, `R1`).
    name: Option<&'static str>,
    /// Its name is written at the plot's right edge, where it is there.
    tagged: bool,
    /// The plot's fitted prices make no room for it: it may be far from
    /// the bars.
    aside: bool,
    /// Drawn as a dot a value, not joined.
    dotted: bool,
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
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Note {
    /// Why it draws as it does, or not at all.
    Says(&'static str),
    /// The same in the words of who has none of it to give.
    Refused(Rc<str>),
    /// The time (Unix seconds, a bar's) its line starts from.
    From(f64),
    /// What is to be known of a market's past beside its values, if
    /// anything (how it was measured, that older points are on their way),
    /// and when it begins, which is said where that is on the plot.
    Past { said: String, from: Option<f64> },
    /// The stretch of time (Unix seconds) what it shows adds up over, which
    /// is up to now where it has no end, and what else is to be known of it,
    /// if anything.
    Over {
        from: f64,
        to: Option<f64>,
        said: String,
    },
}

impl Note {
    /// Whether it is why there is nothing to see.
    pub fn is_instead(&self) -> bool {
        matches!(self, Self::Says(_) | Self::Refused(_))
    }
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
            name: None,
            tagged: false,
            aside: false,
            dotted: false,
        }
    }

    /// It called `name` in the legend, before its value.
    pub fn named(mut self, name: &'static str) -> Self {
        self.name = Some(name);
        self
    }

    pub fn name(&self) -> Option<&'static str> {
        self.name
    }

    /// It with its name at the plot's right edge too.
    pub fn tagged(mut self) -> Self {
        self.tagged = true;
        self
    }

    /// Its name, where the plot writes it.
    pub fn tag(&self) -> Option<&'static str> {
        self.name.filter(|_| self.tagged)
    }

    /// It left out of the plot's fitted prices.
    pub fn aside(mut self) -> Self {
        self.aside = true;
        self
    }

    /// It drawn as dots.
    pub fn dotted(mut self) -> Self {
        self.dotted = true;
        self
    }

    pub fn is_dotted(&self) -> bool {
        self.dotted
    }

    /// It displaced `by` bars in time: ahead of the bars its values were
    /// computed from (past the newest one too) or, under zero, back from
    /// them, where the values that would be before the first bar go. Only
    /// a line that never starts over is displaced: its restarts are not.
    pub fn shifted(mut self, by: isize) -> Self {
        let first = self.first as isize + by;
        let cut = first.min(0).unsigned_abs().min(self.values.len());
        self.values.drain(..cut);
        self.first = first.max(0) as usize;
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

    /// Whether it is a trend's line that changes sides, so is drawn in
    /// both the bars' colors.
    pub fn changes_sides(&self) -> bool {
        self.rising.is_some() && !self.restarts.is_empty()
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

/// A chart's indicators over its series: each as it was computed, with
/// what it is there (nothing for a hidden one), in the settings' order,
/// and how many bars the series had.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Computed {
    bars: usize,
    all: Vec<(Indicator, Output)>,
}

impl Computed {
    /// `indicators` over `over`'s bars.
    pub fn of(indicators: &[Indicator], over: &Over) -> Self {
        let all = indicators
            .iter()
            .map(|indicator| (indicator.clone(), indicator.over(over)));
        Self {
            bars: over.bars.len(),
            all: all.collect(),
        }
    }

    /// Whether the chart has no indicator.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Whether none of them has a line or columns to draw: there is none,
    /// or each is hidden.
    pub fn is_blank(&self) -> bool {
        self.all
            .iter()
            .all(|(_, output)| output.lines.is_empty() && output.columns.is_none())
    }

    /// How many bars the series they were computed over had.
    pub fn bars(&self) -> usize {
        self.bars
    }

    /// How many bars before the oldest they need, at the most.
    pub fn wants(&self) -> usize {
        let wants = self.all.iter().map(|(_, output)| output.wants);
        wants.max().unwrap_or(0)
    }

    /// Each indicator with what it is, in the settings' order.
    pub fn each(&self) -> impl Iterator<Item = (&Indicator, &Output)> {
        self.all
            .iter()
            .map(|(indicator, output)| (indicator, output))
    }

    /// What the settings' indicator `at`, which is `indicator` there, is;
    /// none until it is computed as it is now (the settings change a frame
    /// before it is).
    pub fn output_of(&self, at: usize, indicator: &Indicator) -> Option<&Output> {
        let (computed, output) = self.all.get(at)?;
        (computed == indicator).then_some(output)
    }

    /// What the settings' indicator `at`, which is `indicator` there, says
    /// about its lines; nothing until it is computed as it is now.
    pub fn note_of(&self, at: usize, indicator: &Indicator) -> Option<Note> {
        self.output_of(at, indicator)?.note.clone()
    }

    /// The bar past the last any of their lines has a value at: past the
    /// series' newest where one is displaced ahead of it.
    pub fn end(&self) -> usize {
        let lines = self.all.iter().flat_map(|(_, output)| &output.lines);
        lines.map(Line::end).max().unwrap_or(0)
    }

    /// The lowest and highest price the plot's fitted range makes room
    /// for where it shows slots `from..to` of the `bars` bars they were
    /// computed over, the bars there going from `shown`'s low to its high
    /// as the plot draws them (which is what it fits): what their lines
    /// reach over the bars there and, where the plot shows the empty slots
    /// past the newest bar, what the lines displaced ahead and a range
    /// ahead of the bars ([`Cone`]) reach in those,
    /// no further than half the span of what shows over the bars either
    /// side of it. So a cloud ahead of the bars shows where it is near
    /// them, and never takes more than half the plot from them.
    pub fn room(
        &self,
        bars: usize,
        from: usize,
        to: usize,
        shown: (f64, f64),
    ) -> Option<(f64, f64)> {
        let over = self.reach(from, to.min(bars));
        let ahead = (to > bars).then(|| {
            let cones = self.each().filter_map(|(_, output)| output.cone.as_ref());
            let cones = cones.filter_map(|cone| cone.reach(from, to));
            both(self.reach(from.max(bars), to).into_iter().chain(cones))
        });
        let ahead = ahead.flatten();
        let Some((lowest, highest)) = ahead else {
            return over;
        };
        let (low, high) = over.map_or(shown, |(low, high)| (low.min(shown.0), high.max(shown.1)));
        let most = (high - low) / 2.0;
        Some((
            low.min(lowest.max(low - most)),
            high.max(highest.min(high + most)),
        ))
    }

    /// The lowest and highest any of their lines on the bars' prices goes
    /// over bars `from..to` (what the plot's fitted prices make room for);
    /// none where none has a value. One in a pane, or on a scale of its
    /// own, is not on them, and one that is aside makes none.
    pub fn reach(&self, from: usize, to: usize) -> Option<(f64, f64)> {
        let priced = self.all.iter().filter(|(indicator, _)| {
            indicator.kind().priced() && indicator.placement() == Placement::Over
        });
        let lines = priced.flat_map(|(_, output)| &output.lines);
        lines
            .filter(|line| !line.aside)
            .filter_map(|line| line.reach(from, to))
            .reduce(|(low, high), (lowest, highest)| (low.min(lowest), high.max(highest)))
    }
}
