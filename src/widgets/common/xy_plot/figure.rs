//! What a plot over something other than time draws, as its widget states it
//! ([`Figure`]): two axes, and layers of values on them. A color is a role
//! of the theme, so a figure is the same in every theme.

use super::axis::Axis;
use crate::theme::Role;

/// A plot's axes and what is on them.
#[derive(Clone, Debug)]
pub(crate) struct Figure {
    pub across: Axis,
    pub up: Axis,
    /// Drawn in order, later ones over earlier ones.
    pub layers: Vec<Layer>,
    /// Upright lines over all of them.
    pub markers: Vec<Marker>,
    /// What each corner is called, clockwise from the top left one.
    pub corners: Option<[&'static str; 4]>,
    /// Whether a line is drawn at each place its axes name.
    pub grid: bool,
}

/// One layer of a figure. A value is none where there is none to show: it
/// is never drawn as zero.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Layer {
    Band(Band),
    Bars(Bars),
    /// Bars on each other, the first ones on zero and each on the ones before
    /// it: values one way from zero, at the same places across in the same
    /// order. The pointer reads a place once, at the height of all of them.
    Stack(Vec<Bars>),
    Line(Line),
    Dots(Vec<Dot>),
}

/// The room between a low and a high value, filled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Band {
    /// The low and the high value at each place across, in order across. A
    /// place with none ends the band, which starts again after it.
    pub points: Vec<(f64, Option<(f64, f64)>)>,
    pub ink: Role,
}

/// Bars from zero: up to a value above it, down to one below.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bars {
    pub points: Vec<(f64, Option<f64>)>,
    pub ink: Role,
}

/// A line through its values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    /// In order across.
    pub points: Vec<(f64, Option<f64>)>,
    pub ink: Role,
    /// In points.
    pub width: f32,
    pub dashed: bool,
    pub gaps: Gaps,
}

/// What a line does where it has no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gaps {
    /// It ends, and starts again at its next value.
    Left,
    /// It runs straight on to its next value.
    Joined,
}

/// A dot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dot {
    pub x: f64,
    pub y: f64,
    /// In points.
    pub radius: f64,
    pub ink: Role,
    /// What is written beside it, kept off the other names.
    pub name: Option<String>,
    /// Where it came from, oldest first, without the dot itself: drawn to it
    /// as a line that grows fainter back.
    pub tail: Vec<(f64, f64)>,
}

/// An upright line across the whole plot, with a label at its top.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Marker {
    pub x: f64,
    pub label: String,
    pub ink: Role,
}

/// How high the bars of `stack` are together at each place; none where none
/// of them has a value.
pub(super) fn heights(stack: &[Bars]) -> Vec<(f64, Option<f64>)> {
    let places = stack.first().map_or(&[][..], |first| &first.points);
    let height = |(at, (x, _)): (usize, &(f64, Option<f64>))| {
        let values = stack.iter().filter_map(|bars| bars.points.get(at)?.1);
        (*x, values.reduce(|sum, value| sum + value))
    };
    places.iter().enumerate().map(height).collect()
}

impl Figure {
    /// Every value drawn: where it is across and up.
    pub(super) fn values(&self) -> Vec<(f64, f64)> {
        let some = |(x, y): &(f64, Option<f64>)| Some((*x, (*y)?));
        let mut values = Vec::new();
        for layer in &self.layers {
            match layer {
                Layer::Band(band) => {
                    for (x, ends) in &band.points {
                        if let Some((low, high)) = ends {
                            values.extend([(*x, *low), (*x, *high)]);
                        }
                    }
                }
                Layer::Bars(bars) => values.extend(bars.points.iter().filter_map(some)),
                Layer::Stack(stack) => values.extend(heights(stack).iter().filter_map(some)),
                Layer::Line(line) => values.extend(line.points.iter().filter_map(some)),
                Layer::Dots(dots) => {
                    for dot in dots {
                        values.push((dot.x, dot.y));
                        values.extend(&dot.tail);
                    }
                }
            }
        }
        values
    }

    /// Whether it draws bars, which stand on zero.
    pub(super) fn has_bars(&self) -> bool {
        let mut layers = self.layers.iter();
        layers.any(|layer| matches!(layer, Layer::Bars(_) | Layer::Stack(_)))
    }
}
