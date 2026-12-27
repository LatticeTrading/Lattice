//! What the Data Chart draws of its lines ([`Chart`]), worked out of their
//! points alone.
//!
//! - One slot a period of the leading line's step: a day, or an hour where
//!   that line has hours. The leading line is the first there is something to
//!   draw of; the chart begins where it does, or as far back from its last
//!   point as the range reaches.
//! - A line's value in a slot is its newest by the slot's end, so a weekly
//!   figure holds until the next one. It has none before its first point nor
//!   after its last ([`sampled`]).
//! - Averaged over days ([`averaged`]), a line begins once it has as many.
//! - A line is read on the right with the leading one where both are in one
//!   unit (and, for prices, of one coin), else on the left. Lines on the left
//!   share a scale while they are in one unit and about as large, else each
//!   has its own ([`Chart::left_scales`]).
//!   At least one line stays on the right: the first there is the plot's own,
//!   the others are drawn over it.
//! - As change, each line is how far it moved since its first value on the
//!   chart, and all are read on the right. One that is or was below nothing,
//!   or began at nothing, has no such share and is not drawn.

use std::{ops::Range as Bars, rc::Rc};

use super::settings::{Scale, Side, Smooth};
use crate::{
    data::ferris::{
        Candle,
        series::{SeriesPoint, SeriesStep, SeriesUnit},
    },
    widgets::common::{
        figures::Sign,
        plot::{self, Figures, Mode, Prices, Range, Scene, Style},
        units,
    },
};

const DAY_MS: f64 = 86_400_000.0;
/// The periods after which a line's last point is old.
const OLD: f64 = 2.0;
/// How many times as tall one line on the left may be as another it shares a
/// scale with: a day's revenue beside every stablecoin would be flat.
const ALIKE: f64 = 10.0;

/// Why a line is not drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Trouble {
    /// It is on its way.
    Loading,
    /// There is none, and why in a few words.
    None(String),
    /// It could not be loaded, which is said over the plot.
    Failed,
}

/// One line as it came.
#[derive(Clone, Debug)]
pub(super) struct Input {
    /// What the settings call it.
    pub id: String,
    pub name: String,
    pub unit: SeriesUnit,
    pub step: SeriesStep,
    /// The coin it is of; a price's is its market's base.
    pub coin: Option<String>,
    pub baseline: Option<f64>,
    /// The side it was moved to.
    pub axis: Option<Side>,
    pub smooth: Smooth,
    /// Oldest first, averaged already.
    pub points: Rc<Vec<SeriesPoint>>,
    pub trouble: Option<Trouble>,
}

impl Input {
    /// One with nothing to draw, for `trouble`.
    pub fn missing(id: &str, name: String, trouble: Trouble) -> Self {
        Self {
            id: id.to_owned(),
            name,
            unit: SeriesUnit::Other,
            step: SeriesStep::Day,
            coin: None,
            baseline: None,
            axis: None,
            smooth: Smooth::Raw,
            points: Rc::default(),
            trouble: Some(trouble),
        }
    }

    /// Whether its values and `other`'s are read on one scale.
    fn shares(&self, other: &Self) -> bool {
        self.unit == other.unit
            && match self.unit {
                SeriesUnit::Other => false,
                SeriesUnit::Price => match (&self.coin, &other.coin) {
                    (Some(a), Some(b)) => is_coin(a, b) || is_coin(b, a),
                    _ => false,
                },
                _ => true,
            }
    }
}

/// Whether a market of `base` is one of `coin` itself: `xyz-mstr` is
/// `mstr`'s, `kpepe` is a thousand `pepe`.
fn is_coin(base: &str, coin: &str) -> bool {
    let alone = base.rsplit(['-', ':']).next().unwrap_or(base);
    base == coin || alone == coin
}

/// `points` averaged over the days `smooth` says: each the mean of those of
/// the days that end with it, once there are as many days.
pub(super) fn averaged(points: &[SeriesPoint], smooth: Smooth) -> Vec<SeriesPoint> {
    let Some(days) = smooth.days() else {
        return points.to_vec();
    };
    let Some(first) = points.first() else {
        return Vec::new();
    };
    let window = days * DAY_MS;
    // Points at the starts of days: the seventh day's completes a week.
    let whole = first.time_ms + window - DAY_MS;
    let (mut from, mut sum) = (0, 0.0);
    let mut mean = Vec::with_capacity(points.len());
    for (at, point) in points.iter().enumerate() {
        sum += point.value;
        while points[from].time_ms <= point.time_ms - window {
            sum -= points[from].value;
            from += 1;
        }
        if point.time_ms >= whole {
            mean.push(SeriesPoint {
                time_ms: point.time_ms,
                value: sum / (at + 1 - from) as f64,
            });
        }
    }
    mean
}

/// The value of `points` in each of `count` slots of `step` milliseconds from
/// slot `first` on: the newest by the slot's end, none outside its points.
pub(super) fn sampled(
    points: &[SeriesPoint],
    first: i64,
    count: usize,
    step: f64,
) -> Vec<Option<f64>> {
    let slot = |point: &SeriesPoint| slot_of(point.time_ms, step);
    let Some(end) = points.last().map(slot) else {
        return vec![None; count];
    };
    let mut next = points.partition_point(|point| slot(point) <= first);
    let mut held = next.checked_sub(1).map(|at| points[at].value);
    (first..first + count as i64)
        .map(|at| {
            while let Some(point) = points.get(next).filter(|point| slot(point) <= at) {
                held = Some(point.value);
                next += 1;
            }
            held.filter(|_| at <= end)
        })
        .collect()
}

fn slot_of(time_ms: f64, step: f64) -> i64 {
    (time_ms / step).floor() as i64
}

/// One line as the chart has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub id: String,
    pub name: String,
    pub unit: SeriesUnit,
    pub side: Side,
    /// The side it would be on, had it not been moved.
    pub usual: Side,
    /// Which of the scales on the left it is on; for one on the left alone.
    pub scale: usize,
    /// Its value in each slot.
    pub values: Rc<Vec<Option<f64>>>,
    /// What is drawn there: its value, or how far it moved.
    pub drawn: Rc<Vec<Option<f64>>>,
    /// Its newest value, whatever the chart shows.
    pub latest: Option<SeriesPoint>,
    /// That is older than it should be.
    pub old: bool,
    /// How far it moved on the chart.
    pub moved: Option<(String, Sign)>,
    pub trouble: Option<Trouble>,
}

impl Line {
    /// Whether the plot draws it.
    pub fn is_drawn(&self) -> bool {
        self.trouble.is_none()
    }
}

/// How the lines are to be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Look {
    pub range: Range,
    pub scale: Scale,
    pub style: Style,
}

/// The chart of some lines.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chart {
    pub lines: Vec<Line>,
    /// A bar a slot, of the plot's own line: held where that has none, so
    /// that the plot's newest value is its last.
    pub bars: Vec<Candle>,
    /// Those bars with no number where the line has none; none where it has
    /// one in each.
    pub drawn: Option<Vec<Candle>>,
    /// Which line leads, and which the plot draws itself.
    pub lead: Option<usize>,
    pub own: Option<usize>,
    pub step: SeriesStep,
    pub mode: Mode,
    pub baseline: Option<f64>,
    /// What the values on the right are.
    pub figures: Figures,
    /// How many scales there are on the left.
    pub scales: usize,
}

/// Where the points of the range `range` begin.
fn begins(points: &[SeriesPoint], range: Range) -> Option<f64> {
    let last = points.last()?.time_ms;
    let from = range
        .days()
        .map_or(f64::NEG_INFINITY, |days| last - days * DAY_MS);
    let first = points.partition_point(|point| point.time_ms < from);
    Some(points[first].time_ms)
}

/// Whether how far `values` moved can be told as a share: they began above
/// nothing and were never below it.
fn has_change(mut values: impl Iterator<Item = f64>) -> bool {
    values.next().is_some_and(|first| first > 0.0) && values.all(|value| value >= 0.0)
}

/// How far from nothing `values` go.
fn tallest(values: &[Option<f64>]) -> f64 {
    let values = values.iter().flatten();
    values.fold(0.0, |tallest, value| tallest.max(value.abs()))
}

impl Chart {
    /// The chart of `inputs`, in their order, drawn as `look` says at `now_ms`
    /// (Unix ms).
    pub fn of(inputs: &[Input], look: Look, now_ms: f64) -> Self {
        let changes = look.scale == Scale::Change;
        let has = |input: &Input| input.trouble.is_none() && !input.points.is_empty();
        let lead = inputs.iter().position(|input| {
            has(input)
                && (!changes || {
                    let from = begins(&input.points, look.range);
                    let shown = input.points.iter();
                    let shown = shown.filter(|point| Some(point.time_ms) >= from);
                    has_change(shown.map(|point| point.value))
                })
        });
        let step = match lead.map(|lead| inputs[lead].step) {
            Some(SeriesStep::Hour) => SeriesStep::Hour,
            _ => SeriesStep::Day,
        };
        let step_ms = step.seconds() * 1_000.0;
        let first = lead.and_then(|lead| begins(&inputs[lead].points, look.range));
        let first = first.map_or(0, |first| slot_of(first, step_ms));
        let ends = inputs.iter().filter(|input| has(input));
        let ends = ends.filter_map(|input| input.points.last());
        let last = ends.map(|point| slot_of(point.time_ms, step_ms)).max();
        let count = match (lead, last) {
            (Some(_), Some(last)) => (last - first + 1).max(0) as usize,
            _ => 0,
        };

        let mut lines: Vec<Line> = inputs
            .iter()
            .map(|input| {
                let values = sampled(&input.points, first, count, step_ms);
                let shown = || values.iter().flatten().copied();
                let trouble = input.trouble.clone().or_else(|| {
                    if input.points.is_empty() {
                        Some(Trouble::None(match input.smooth.days() {
                            Some(days) => format!("Fewer than {days} days of it"),
                            None => "No data".to_owned(),
                        }))
                    } else if changes && !has_change(shown()) && shown().next().is_some() {
                        Some(Trouble::None("No % change from 0 or less".to_owned()))
                    } else if lead.is_some() && shown().next().is_none() {
                        Some(Trouble::None("None in this range".to_owned()))
                    } else {
                        None
                    }
                });
                // One that may be either side of nothing.
                let about = input.baseline == Some(0.0) || shown().any(|value| value < 0.0);
                let ends = (shown().next(), values.iter().rev().flatten().next());
                let moved = match ends {
                    (Some(from), Some(to)) if shown().nth(1).is_some() => {
                        Some(units::moved(input.unit, about, from, *to))
                    }
                    _ => None,
                };
                let drawn = match shown().next() {
                    Some(from) if changes => {
                        let moved = values.iter().map(|value| Some((*value)? / from - 1.0));
                        Rc::new(moved.collect())
                    }
                    _ => Rc::default(),
                };
                let values = Rc::new(values);
                let latest = input.points.last().copied();
                Line {
                    id: input.id.clone(),
                    name: input.name.clone(),
                    unit: input.unit,
                    side: Side::Right,
                    usual: Side::Right,
                    scale: 0,
                    drawn: if changes { drawn } else { values.clone() },
                    values,
                    old: latest.is_some_and(|point| {
                        now_ms - point.time_ms > OLD * input.step.seconds() * 1_000.0
                    }),
                    latest,
                    moved,
                    trouble,
                }
            })
            .collect();

        let mut scales: Vec<usize> = Vec::new();
        if let Some(lead) = lead
            && !changes
        {
            for (at, line) in lines.iter_mut().enumerate() {
                if at != lead && !inputs[at].shares(&inputs[lead]) {
                    line.usual = Side::Left;
                }
                line.side = inputs[at].axis.unwrap_or(line.usual);
            }
            let on_right = |line: &Line| line.is_drawn() && line.side == Side::Right;
            if !lines.iter().any(on_right) {
                lines[lead].side = Side::Right;
            }
            let tall: Vec<f64> = lines.iter().map(|line| tallest(&line.values)).collect();
            for (at, line) in lines.iter_mut().enumerate() {
                if line.side == Side::Left && line.is_drawn() {
                    let same = |first: &usize| {
                        let (one, other) = (tall[at], tall[*first]);
                        inputs[at].shares(&inputs[*first])
                            && one.max(other) <= one.min(other) * ALIKE
                    };
                    line.scale = scales.iter().position(same).unwrap_or(scales.len());
                    if line.scale == scales.len() {
                        scales.push(at);
                    }
                }
            }
        }

        let own = lines
            .iter()
            .position(|line| line.is_drawn() && line.side == Side::Right)
            .filter(|_| count > 0);
        let alone = inputs.len() == 1;
        let (bars, drawn) = own.map_or_else(Default::default, |own| {
            bars_of(&lines[own].drawn, first, step.seconds())
        });
        let baseline = match (own, look.scale) {
            (Some(_), Scale::Change) => Some(0.0),
            (Some(own), Scale::Values) => inputs[own]
                .baseline
                .or_else(|| bars.first().map(|bar| bar.close)),
            _ => None,
        };
        Self {
            mode: match look.style {
                style if alone => style.mode(),
                Style::Line => Mode::Line,
                Style::Area => Mode::Area,
            },
            baseline: baseline.filter(|_| alone),
            figures: match own {
                Some(own) if !changes => Figures::Of(inputs[own].unit),
                _ => Figures::Change,
            },
            lines,
            bars,
            drawn,
            lead,
            own,
            step,
            scales: scales.len(),
        }
    }

    /// The lines drawn over the plot's own: those on `side`.
    fn over(&self, side: Side) -> impl Iterator<Item = &Line> {
        let lines = self.lines.iter().enumerate();
        lines
            .filter(move |(at, line)| line.is_drawn() && line.side == side && Some(*at) != self.own)
            .map(|(_, line)| line)
    }

    /// `fitted`, the lowest and highest of the plot's own line on `bars`, as
    /// far apart as the others on the right need.
    pub fn room(&self, bars: Bars<usize>, fitted: (f64, f64)) -> (f64, f64) {
        self.over(Side::Right).fold(fitted, |fitted, line| {
            plot::extent(&line.drawn, bars.clone(), fitted)
        })
    }

    /// The scales on the left of the plot showing `scene`, each fitting what
    /// its lines have there.
    pub fn left_scales(&self, scene: &Scene) -> Vec<Prices> {
        let (from, to) = scene.bars_shown().unwrap_or_default();
        (0..self.scales)
            .map(|scale| {
                let lines = self.over(Side::Left).filter(|line| line.scale == scale);
                let (low, high) = lines.fold((f64::INFINITY, f64::NEG_INFINITY), |held, line| {
                    plot::extent(&line.drawn, from..to, held)
                });
                if low <= high {
                    Prices::fitting(low, high)
                } else {
                    Prices::fitting(0.0, 0.0)
                }
            })
            .collect()
    }

    /// The scale line `at` is drawn on, of the plot's own and those on the
    /// left; none for the one the plot draws, and one that is not drawn.
    pub fn scale_of(&self, at: usize, own: Prices, left: &[Prices]) -> Option<Prices> {
        let line = self.lines.get(at).filter(|line| line.is_drawn())?;
        if self.own == Some(at) {
            return None;
        }
        match line.side {
            Side::Right => Some(own),
            Side::Left => left.get(line.scale).copied(),
        }
    }

    /// The value of line `at` under the pointer `x` points from the left edge
    /// of the plot showing `scene`, else its newest.
    pub fn read(&self, at: usize, scene: &Scene, x: Option<f32>) -> Option<f64> {
        let line = self.lines.get(at)?;
        match x.and_then(|x| scene.bar_near(x)) {
            Some(bar) => plot::value_in(&line.values, bar / scene.bucket * scene.bucket, bar + 1),
            None => line.latest.map(|point| point.value),
        }
    }
}

/// The bars the plot draws `values` of, from slot `first` of `step` seconds
/// on, and those same bars with no number where there is no value, if there is
/// none anywhere.
fn bars_of(values: &[Option<f64>], first: i64, step: f64) -> (Vec<Candle>, Option<Vec<Candle>>) {
    let bar = |at: usize, value: f64| Candle {
        time: (first + at as i64) as f64 * step,
        open: value,
        high: value,
        low: value,
        close: value,
        volume: None,
    };
    let mut held = values.iter().flatten().next().copied().unwrap_or(f64::NAN);
    let bars = values.iter().enumerate().map(|(at, value)| {
        held = value.unwrap_or(held);
        bar(at, held)
    });
    let bars = bars.collect();
    let gaps = values.iter().any(Option::is_none);
    let drawn = gaps.then(|| {
        let values = values.iter().enumerate();
        values
            .map(|(at, value)| bar(at, value.unwrap_or(f64::NAN)))
            .collect()
    });
    (bars, drawn)
}
