//! Where a [`Figure`] goes on a plot of some size ([`Frame`]), and which of
//! its items is nearest the pointer ([`Hit`]). Points are from the top left
//! of the plot's area.

use std::borrow::Cow;

use super::{
    axis::{Axis, Span, extent, joined},
    figure::{Figure, Layer, heights},
};
use crate::widgets::common::width_of;

/// How near a dot's edge the pointer has to be to read it.
const NEAR: f64 = 14.0;
/// The room a name across takes: about this many are looked for, and those
/// that would touch are left out, [`APART`] points between two.
const ACROSS: f64 = 80.0;
const APART: f64 = 8.0;
/// The same for names up the plot, one a line.
const UP: f64 = 60.0;
/// The size of the names along the bottom and beside dots.
pub(super) const SMALL: f64 = 10.0;
/// The height of a line of them.
pub(super) const LINE: f64 = 14.0;
/// How far a corner's name is from the plot's edges.
const INSET: f64 = 8.0;
/// How far a dot's name is from its edge.
const BESIDE: f64 = 4.0;
/// The closest a plot is zoomed: this much of all there is.
const CLOSEST: f64 = 0.02;

/// What the pointer reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    /// The item nearest it, while it is near one.
    Nearest,
    /// Whatever is at the place across nearest it, however far up: a
    /// curve's.
    Across,
}

/// An item of a figure under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hit {
    /// Which of [`Figure::layers`] it is in, and which item of it it is.
    pub layer: usize,
    pub item: usize,
    /// Its values.
    pub x: f64,
    pub y: f64,
    /// Where it is on the plot, and how far it reaches about that.
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) radius: f64,
}

/// A place an axis names.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tick {
    pub at: f64,
    /// Where its text starts across, for one along the bottom.
    pub start: f64,
    pub text: String,
}

/// A corner's name, where it is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Corner {
    pub text: &'static str,
    pub left: f64,
    pub middle: f64,
    pub width: f64,
}

/// A dot's name, where it is written.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Name {
    pub layer: usize,
    pub item: usize,
    pub left: f64,
    pub middle: f64,
    pub width: f64,
}

/// A figure's places on a plot.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Frame {
    pub width: f64,
    pub height: f64,
    /// Nothing of the figure has a place: there is nothing to draw.
    pub empty: bool,
    /// What shows across and up, in the scales' units.
    pub across: Span,
    pub up: Span,
    /// What shows across at rest, and all there is to zoom out to.
    rest: Span,
    most: Span,
    pub zoomed: bool,
    /// Every item that shows, for the pointer.
    pub spots: Vec<Hit>,
    pub ticks_across: Vec<Tick>,
    pub ticks_up: Vec<Tick>,
}

impl Frame {
    /// `figure` on an area of `size`, showing the values across of `zoom`
    /// rather than its axis' own when given.
    pub fn of(figure: &Figure, (width, height): (f64, f64), zoom: Option<(f64, f64)>) -> Self {
        let empty = Self {
            width,
            height,
            empty: true,
            ..Self::default()
        };
        let values = figure.values();
        let marks = figure.markers.iter().map(|marker| marker.x);
        let xs = || values.iter().map(|(x, _)| *x);
        let drawn = extent(xs().filter_map(|x| figure.across.on(x)));
        let rest = figure.across.span(xs().chain(marks), false);
        let (Some(drawn), Some(rest)) = (drawn, rest) else {
            return empty;
        };
        let most = joined(rest, drawn);
        let across = zoom
            .and_then(|(from, to)| Some((figure.across.on(from)?, figure.across.on(to)?)))
            .map(|asked| within(asked, most))
            .filter(|asked| *asked != rest);
        let zoomed = across.is_some();
        let across = across.unwrap_or(rest);
        // The values up fit what shows, all of them where nothing does.
        let shows = |x: f64| {
            let unit = figure.across.on(x);
            unit.is_some_and(|unit| (across.0..=across.1).contains(&unit))
        };
        let shown = values.iter().filter(|(x, _)| shows(*x)).map(|(_, y)| *y);
        let bars = figure.has_bars();
        let up = figure
            .up
            .span(shown, bars)
            .or_else(|| figure.up.span(values.iter().map(|(_, y)| *y), bars));
        let Some(up) = up else {
            return empty;
        };
        let mut frame = Self {
            empty: false,
            across,
            up,
            rest,
            most,
            zoomed,
            ..empty
        };
        frame.spots = frame.spots_of(figure);
        frame.empty = frame.spots.is_empty() && !zoomed;
        if !frame.empty {
            frame.ticks_across = frame.along(&figure.across);
            frame.ticks_up = frame.upward(&figure.up);
        }
        frame
    }

    /// Where `x` is across the plot, on it or not.
    pub fn left(&self, axis: &Axis, x: f64) -> Option<f64> {
        let (from, to) = self.across;
        Some((axis.on(x)? - from) / (to - from) * self.width)
    }

    /// Where `y` is down the plot, on it or not.
    pub fn top(&self, axis: &Axis, y: f64) -> Option<f64> {
        let (from, to) = self.up;
        Some((to - axis.on(y)?) / (to - from) * self.height)
    }

    /// Where a dot at `x` and `y` is: on the edge when it is beyond an
    /// axis' end, and nowhere when the plot was zoomed past it.
    pub fn dot(&self, figure: &Figure, x: f64, y: f64) -> Option<(f64, f64)> {
        let left = self.left(&figure.across, x)?;
        let top = self.top(&figure.up, y)?;
        let shows = !self.zoomed || self.holds(left);
        shows.then(|| (left.clamp(0.0, self.width), top.clamp(0.0, self.height)))
    }

    /// Whether `left` points across is on the plot.
    pub fn holds(&self, left: f64) -> bool {
        (-1e-6..=self.width + 1e-6).contains(&left)
    }

    fn spots_of(&self, figure: &Figure) -> Vec<Hit> {
        let mut spots = Vec::new();
        for (layer, held) in figure.layers.iter().enumerate() {
            let mut spot = |item, x, y, radius, place: Option<(f64, f64)>| {
                if let Some((left, top)) = place {
                    spots.push(Hit {
                        layer,
                        item,
                        x,
                        y,
                        left,
                        top,
                        radius,
                    });
                }
            };
            let points = match held {
                // What is between two values is no item of its own.
                Layer::Band(_) => continue,
                Layer::Dots(dots) => {
                    for (item, dot) in dots.iter().enumerate() {
                        let place = self.dot(figure, dot.x, dot.y);
                        spot(item, dot.x, dot.y, dot.radius, place);
                    }
                    continue;
                }
                Layer::Bars(bars) => Cow::Borrowed(&bars.points),
                Layer::Stack(stack) => Cow::Owned(heights(stack)),
                Layer::Line(line) => Cow::Borrowed(&line.points),
            };
            for (item, (x, y)) in points.iter().enumerate() {
                if let Some(y) = y {
                    let left = self.left(&figure.across, *x);
                    let left = left.filter(|left| self.holds(*left));
                    spot(item, *x, *y, 0.0, left.zip(self.top(&figure.up, *y)));
                }
            }
        }
        spots
    }

    /// What `aim` reads with the pointer at `at`.
    pub fn hit(&self, (x, y): (f64, f64), aim: Aim) -> Option<Hit> {
        let rank = |spot: &Hit| {
            let (dx, dy) = ((spot.left - x).abs(), (spot.top - y).abs());
            match aim {
                // Inside several dots, the one whose middle is nearest.
                Aim::Nearest => ((dx.hypot(dy) - spot.radius).max(0.0), dx.hypot(dy)),
                Aim::Across => (dx, dy),
            }
        };
        let ranked = self.spots.iter().map(|spot| (rank(spot), spot));
        let nearest = ranked.min_by(|((a, b), _), ((c, d), _)| a.total_cmp(c).then(b.total_cmp(d)));
        nearest
            .filter(|((away, _), _)| aim == Aim::Across || *away <= NEAR)
            .map(|(_, spot)| *spot)
    }

    /// The places named along the bottom: each centered under its place,
    /// kept on the plot, and left out where it would touch the one before.
    fn along(&self, axis: &Axis) -> Vec<Tick> {
        let (from, to) = self.across;
        let most = (self.width / ACROSS).floor().max(1.0) as usize;
        let mut ticks: Vec<Tick> = Vec::new();
        for (unit, text) in axis.ticks(self.across, most) {
            let at = (unit - from) / (to - from) * self.width;
            let width = width_of(&text, SMALL);
            let start = (at - width / 2.0).min(self.width - width).max(0.0);
            let free = ticks.last().is_none_or(|before| {
                start >= before.start + width_of(&before.text, SMALL) + APART
                    // Two places written alike would name one of them wrong.
                    && text != before.text
            });
            if free {
                ticks.push(Tick { at, start, text });
            }
        }
        ticks
    }

    /// The places named up the plot, from its bottom.
    fn upward(&self, axis: &Axis) -> Vec<Tick> {
        let (from, to) = self.up;
        let most = (self.height / UP).floor().max(1.0) as usize;
        let mut ticks: Vec<Tick> = Vec::new();
        for (unit, text) in axis.ticks(self.up, most) {
            let at = (to - unit) / (to - from) * self.height;
            let free = ticks
                .last()
                .is_none_or(|before| before.at - at >= LINE && text != before.text);
            if free {
                ticks.push(Tick {
                    at,
                    start: 0.0,
                    text,
                });
            }
        }
        ticks
    }

    /// Where the corners' names go, in the figure's order.
    pub fn corners(&self, figure: &Figure) -> Vec<Corner> {
        let places = [(false, false), (true, false), (true, true), (false, true)];
        let names = figure.corners.iter().flatten().zip(places);
        names
            .map(|(text, (right, low))| {
                let width = width_of(text, SMALL);
                let within = INSET + LINE / 2.0;
                Corner {
                    text,
                    left: if right {
                        self.width - INSET - width
                    } else {
                        INSET
                    },
                    middle: if low { self.height - within } else { within },
                    width,
                }
            })
            .collect()
    }

    /// Where each dot's name goes: beside it, else where it touches neither
    /// another name, a corner's among them, nor another named dot.
    pub fn names(&self, figure: &Figure) -> Vec<Name> {
        let named: Vec<(&Hit, f64)> = self
            .spots
            .iter()
            .filter_map(|spot| {
                let Layer::Dots(dots) = &figure.layers[spot.layer] else {
                    return None;
                };
                let name = dots[spot.item].name.as_ref()?;
                Some((spot, width_of(name, SMALL)))
            })
            .collect();
        let corners = self.corners(figure);
        let mut names: Vec<Name> = Vec::new();
        for (spot, width) in &named {
            let (spot, width) = (*spot, *width);
            let right = spot.left + spot.radius + BESIDE;
            let left = spot.left - spot.radius - BESIDE - width;
            let over = spot.radius + LINE / 2.0 + 1.0;
            let middle = spot.left - width / 2.0;
            let places = [(right, 0.0), (left, 0.0), (middle, -over), (middle, over)]
                .into_iter()
                .chain((1..=4).flat_map(|line| {
                    let line = f64::from(line) * LINE;
                    [(right, -line), (right, line), (left, -line), (left, line)]
                }))
                .map(|(from, down)| (from, spot.top + down));
            let free = |(from, middle): &(f64, f64)| {
                let (from, middle) = (*from, *middle);
                let on = from >= 0.0
                    && from + width <= self.width
                    && middle >= LINE / 2.0
                    && middle <= self.height - LINE / 2.0;
                let touches = |left: f64, top: f64, right: f64, bottom: f64| {
                    from < right
                        && from + width > left
                        && middle - LINE / 2.0 < bottom
                        && middle + LINE / 2.0 > top
                };
                on && !corners.iter().any(|corner| {
                    let half = LINE / 2.0;
                    let (top, bottom) = (corner.middle - half, corner.middle + half);
                    touches(corner.left, top, corner.left + corner.width, bottom)
                }) && !names.iter().any(|name| {
                    let half = LINE / 2.0;
                    let right = name.left + name.width;
                    touches(name.left, name.middle - half, right, name.middle + half)
                }) && !named.iter().any(|(other, _)| {
                    let (x, y, r) = (other.left, other.top, other.radius);
                    *other != spot && touches(x - r, y - r, x + r, y + r)
                })
            };
            let place = places.clone().find(free);
            let (from, middle) = place.unwrap_or_else(|| {
                let from = right.min(self.width - width).max(0.0);
                let lowest = (self.height - LINE / 2.0).max(LINE / 2.0);
                (from, spot.top.clamp(LINE / 2.0, lowest))
            });
            names.push(Name {
                layer: spot.layer,
                item: spot.item,
                left: from,
                middle,
                width,
            });
        }
        names
    }

    /// The values across it shows, given the figure's axis.
    pub fn shown(&self, axis: &Axis) -> (f64, f64) {
        (axis.at(self.across.0), axis.at(self.across.1))
    }

    /// The values across to show once zoomed by `factor` about `left` points
    /// across: none at rest.
    pub fn zoomed_by(&self, axis: &Axis, factor: f64, left: f64) -> Option<(f64, f64)> {
        let (from, to) = self.across;
        let (length, most) = (to - from, self.most.1 - self.most.0);
        let next = (length * factor).clamp(most * CLOSEST, most);
        let share = (left / self.width.max(1.0)).clamp(0.0, 1.0);
        let start = from + share * (length - next);
        self.kept(axis, (start, start + next))
    }

    /// The values across to show once dragged `by` points to the right from
    /// where it showed `origin`: none at rest.
    pub fn dragged(&self, axis: &Axis, origin: Span, by: f64) -> Option<(f64, f64)> {
        let shift = by / self.width.max(1.0) * (origin.1 - origin.0);
        self.kept(axis, (origin.0 - shift, origin.1 - shift))
    }

    /// `asked` within all there is, as values; none where that is what shows
    /// at rest.
    fn kept(&self, axis: &Axis, asked: Span) -> Option<(f64, f64)> {
        let (from, to) = within(asked, self.most);
        let same = 1e-6 * (self.rest.1 - self.rest.0);
        let rests = (from - self.rest.0).abs() < same && (to - self.rest.1).abs() < same;
        (!rests).then(|| (axis.at(from), axis.at(to)))
    }
}

/// `asked` moved, and cut where it is longer, to lie within `most`.
fn within(asked: Span, most: Span) -> Span {
    let length = (asked.1 - asked.0).min(most.1 - most.0);
    let from = asked.0.clamp(most.0, most.1 - length);
    (from, from + length)
}
