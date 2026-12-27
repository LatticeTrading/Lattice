//! A line a widget draws over a plot beside the plot's own: a value for
//! each of the series' bars, where there is one, joined on a canvas over the
//! plot's area ([`polyline`], [`stroke`]), in the plot's values or on a scale
//! of its own, what the plot makes room for so it shows ([`extent`]), and what
//! several lines are told apart by ([`PALETTE`]).

use std::ops::Range;

use nsh_core::{canvas::LineJoin, prelude::*};

use super::{Prices, Scene};
use crate::{
    theme::{self, Role},
    widgets::common::Pen,
};

/// How far off the plot (in plot heights) a value is drawn at most, as
/// the plot's own prices are: nothing is asked of the canvas beyond it.
const FAR: f64 = 64.0;
/// How opaque the quieter half of the palette is.
const QUIET: f32 = 0.55;

/// The colors of lines that have none of their own: roles of the theme, none
/// of them a link color's, so a line in one of these is never taken for a
/// linked one.
pub(crate) const PALETTE: [Role; 10] = [
    theme::ACCENT,
    theme::TEXT,
    theme::WARNING,
    theme::TEXT_MUTED,
    theme::POSITIVE,
    theme::NEGATIVE,
    theme::ACCENT.opacity(QUIET),
    theme::WARNING.opacity(QUIET),
    theme::POSITIVE.opacity(QUIET),
    theme::NEGATIVE.opacity(QUIET),
];

/// A line's newest value among its bars from `from` up to (not with)
/// `to`.
pub(crate) fn value_in(line: &[Option<f64>], from: usize, to: usize) -> Option<f64> {
    let to = to.min(line.len());
    line.get(from..to)?.iter().rev().find_map(|value| *value)
}

/// `low` and `high`, as far apart as the values of `line` at `bars` need:
/// the [`Room`](super::Room) of a plot with that line over it.
pub(crate) fn extent(
    line: &[Option<f64>],
    bars: Range<usize>,
    (low, high): (f64, f64),
) -> (f64, f64) {
    let to = bars.end.min(line.len());
    line.get(bars.start.min(to)..to)
        .into_iter()
        .flatten()
        .flatten()
        .fold((low, high), |(low, high), value| {
            (low.min(*value), high.max(*value))
        })
}

/// Where a line on the scale `on` goes on the plot showing `scene` (the
/// plot's own is [`Scene::prices`]): a point over the middle
/// of each bucket it has a value in (the newest of the bucket's bars), in
/// points from the plot's top left, oldest first. Buckets it has no value
/// in are passed over, so the line runs straight on to its next point.
pub(crate) fn polyline(scene: &Scene, on: Prices, values: &[Option<f64>]) -> Vec<(f32, f32)> {
    let height = f64::from(scene.height);
    let (top, bottom) = (-FAR * height, (FAR + 1.0) * height);
    (scene.first_bucket..scene.first_bucket + scene.buckets.len())
        .filter_map(|at| {
            let (x, bar) = scene.bucket_end(at)?;
            let value = value_in(values, at * scene.bucket, bar + 1)?;
            Some((
                x as f32,
                (on.fraction(value) * height).clamp(top, bottom) as f32,
            ))
        })
        .collect()
}

/// Draws the line of `values` with `pen` on the plot showing `scene`, on the
/// scale `on`, `width` points wide in `ink`.
pub(crate) fn stroke(
    pen: &mut Pen,
    scene: &Scene,
    on: Prices,
    values: &[Option<f64>],
    ink: Hsla,
    width: f32,
) {
    let points = polyline(scene, on, values);
    let Some(((x, y), rest)) = points.split_first() else {
        return;
    };
    pen.with(|painter| {
        let start = painter
            .stroke_color(ink)
            .line_width(width)
            .line_join(LineJoin::Round)
            .begin_path()
            .move_to(*x, *y);
        rest.iter()
            .fold(start, |painter, (x, y)| painter.line_to(*x, *y))
            .stroke()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_has_a_newest_value_and_an_extent_among_some_bars() {
        let line = [None, Some(0.1), None, Some(0.3), None];
        assert_eq!(value_in(&line, 2, 3), None);
        assert_eq!(value_in(&line, 2, 4), Some(0.3));
        assert_eq!(value_in(&line, 0, 99), Some(0.3));
        assert_eq!(value_in(&line, 9, 12), None);

        // Only the bars that show count, past the newest or not.
        assert_eq!(extent(&line, 0..3, (0.0, 0.05)), (0.0, 0.1));
        assert_eq!(extent(&line, 3..99, (0.4, 0.5)), (0.3, 0.5));
        assert_eq!(extent(&line, 7..99, (0.4, 0.5)), (0.4, 0.5));
        assert_eq!(extent(&[], 0..4, (0.4, 0.5)), (0.4, 0.5));
    }
}
