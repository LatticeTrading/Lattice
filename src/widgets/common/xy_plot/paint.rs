//! A [`Figure`] painted on its plot ([`paint`]): the grid and the axes'
//! names round it, its layers in order, its markers, and the dots' names
//! over them all.

use std::f32::consts::TAU;

use nsh_core::{
    canvas::{CanvasTextAlign, LineJoin},
    prelude::*,
};

use super::{
    BOTTOM, RIGHT,
    figure::{Band, Bars, Dot, Figure, Gaps, Layer, Line},
    frame::{Frame, LINE, SMALL},
};
use crate::{
    theme::{self, Role},
    widgets::common::{FONT, Pen, SMALL_FONT, books::overlay_pen, plot, width_of},
};

/// What a role is drawn in now.
pub(super) type Ink<'a> = &'a dyn Fn(Role) -> Hsla;

/// How much of the room between two bars one takes, and the most of it.
const BAR: f64 = 0.7;
const BAR_WIDEST: f64 = 24.0;
/// How opaque a tail is where it begins and where it reaches its dot, how
/// wide it is, and its points' size.
const FAINT: f32 = 0.15;
const CLEAR: f32 = 0.7;
/// What is left of the other tails while the pointer is on a dot with one.
const QUIET: f32 = 0.25;
const TAIL: f32 = 1.5;
const KNOT: f64 = 1.5;
/// How far the corners' names and a marker's label are from what they are
/// at.
const INSET: f64 = 8.0;
const BESIDE: f64 = 4.0;
/// What is under text on the plot, so it reads over what is drawn there.
const GROUND: Role = theme::BACKGROUND.opacity(0.75);

/// `figure` as `frame` places it, `top` points down its view and `left`
/// points from its left. Of the dots' tails, that of `lit` (its layer and
/// item) is brought forward.
pub(super) fn paint(
    figure: &Figure,
    frame: &Frame,
    lit: Option<(usize, usize)>,
    (left, top): (f64, f64),
    ink: Ink,
) -> Painter {
    let mut pen = overlay_pen();
    if frame.empty {
        return pen.0;
    }
    pen.with(|painter| painter.translate(left as f32, top as f32));
    rules(&mut pen, figure, frame, ink);
    axes(&mut pen, figure, frame, top, ink);
    corners(&mut pen, figure, frame, ink);
    pen.save();
    pen.clip(0.0, 0.0, frame.width, frame.height);
    for (at, layer) in figure.layers.iter().enumerate() {
        match layer {
            Layer::Band(held) => band(&mut pen, figure, frame, held, ink),
            Layer::Bars(held) => bars(&mut pen, figure, frame, std::slice::from_ref(held), ink),
            Layer::Stack(held) => bars(&mut pen, figure, frame, held, ink),
            Layer::Line(held) => line(&mut pen, figure, frame, held, ink),
            // Over the plot's edge: one that is beyond an axis' end sits
            // there whole.
            Layer::Dots(held) => {
                pen.restore();
                for (item, held) in held.iter().enumerate() {
                    let quiet = lit.is_some_and(|lit| lit != (at, item));
                    let clear = if quiet { QUIET } else { 1.0 };
                    tail(&mut pen, figure, frame, held, clear, ink);
                }
                // Over every tail.
                dots(&mut pen, figure, frame, held, ink);
                pen.save();
                pen.clip(0.0, 0.0, frame.width, frame.height);
            }
        }
    }
    pen.restore();
    markers(&mut pen, figure, frame, ink);
    names(&mut pen, figure, frame, ink);
    pen.0
}

/// The middle of the pixel a line one point thick at `at` is on.
fn crisp(at: f64, length: f64) -> f64 {
    at.floor().clamp(0.0, (length - 1.0).max(0.0)) + 0.5
}

/// The grid, and a stronger line where each axis is at zero.
fn rules(pen: &mut Pen, figure: &Figure, frame: &Frame, ink: Ink) {
    let (width, height) = (frame.width, frame.height);
    let across = |pen: &mut Pen, at: f64| {
        let at = crisp(at, height);
        pen.line(0.0, at, width, at);
    };
    let upright = |pen: &mut Pen, at: f64| {
        let at = crisp(at, width);
        pen.line(at, 0.0, at, height);
    };
    if figure.grid {
        pen.stroke(ink(plot::GRID));
        for tick in &frame.ticks_across {
            upright(pen, tick.at);
        }
        for tick in &frame.ticks_up {
            across(pen, tick.at);
        }
    }
    pen.stroke(ink(theme::BORDER));
    pen.line(0.0, height + 0.5, width, height + 0.5);
    let inside = |at: f64, length: f64| at > 0.0 && at < length;
    if let Some(at) = frame.top(&figure.up, 0.0)
        && inside(at, height)
    {
        across(pen, at);
    }
    // A named place's number is no zero.
    let numbered = !matches!(figure.across.scale, super::Scale::Names(_));
    if let Some(at) = frame.left(&figure.across, 0.0)
        && numbered
        && inside(at, width)
    {
        upright(pen, at);
    }
}

/// What the axes name, right of the plot and under it, and what they
/// measure where they end.
fn axes(pen: &mut Pen, figure: &Figure, frame: &Frame, top: f64, ink: Ink) {
    let beside = frame.width + 6.0;
    let room = f64::from(RIGHT) - 8.0;
    pen.align(CanvasTextAlign::Left);
    pen.fill(ink(theme::TEXT_MUTED));
    pen.font(FONT);
    for tick in &frame.ticks_up {
        pen.text_within(&tick.text, beside, tick.at, room);
    }
    pen.font(SMALL_FONT);
    let under = frame.height + f64::from(BOTTOM) - 11.0;
    for tick in &frame.ticks_across {
        pen.text(&tick.text, tick.start, under);
    }
    pen.fill(ink(theme::TEXT_FAINT));
    pen.text_within(figure.up.name, beside, -(top / 2.0).min(LINE), room);
    pen.text_within(figure.across.name, beside, under, room);
}

fn corners(pen: &mut Pen, figure: &Figure, frame: &Frame, ink: Ink) {
    let Some([top_left, top_right, bottom_right, bottom_left]) = figure.corners else {
        return;
    };
    let (right, bottom) = (frame.width - INSET, frame.height - INSET - LINE / 2.0);
    let top = INSET + LINE / 2.0;
    pen.font(SMALL_FONT);
    pen.fill(ink(theme::TEXT_FAINT));
    pen.align(CanvasTextAlign::Left);
    pen.text(top_left, INSET, top);
    pen.text(bottom_left, INSET, bottom);
    pen.align(CanvasTextAlign::Right);
    pen.text(top_right, right, top);
    pen.text(bottom_right, right, bottom);
    pen.align(CanvasTextAlign::Left);
}

fn band(pen: &mut Pen, figure: &Figure, frame: &Frame, band: &Band, ink: Ink) {
    pen.fill(ink(band.ink));
    let place = |(x, ends): &(f64, Option<(f64, f64)>)| {
        let (low, high) = (*ends)?;
        Some((
            frame.left(&figure.across, *x)?,
            frame.top(&figure.up, low)?,
            frame.top(&figure.up, high)?,
        ))
    };
    let places: Vec<_> = band.points.iter().map(place).collect();
    for run in places.split(Option::is_none) {
        let highs = run.iter().flatten().map(|(x, _, high)| (*x, *high));
        let lows = run.iter().flatten().rev().map(|(x, low, _)| (*x, *low));
        pen.area(&highs.chain(lows).collect::<Vec<_>>());
    }
}

/// The bars of `stack`, each on the ones before it.
fn bars(pen: &mut Pen, figure: &Figure, frame: &Frame, stack: &[Bars], ink: Ink) {
    let Some(first) = stack.first() else {
        return;
    };
    // As wide as the nearest two of all places leave room for, those
    // without a value too.
    let mut lefts: Vec<f64> = first
        .points
        .iter()
        .filter_map(|(x, _)| frame.left(&figure.across, *x))
        .collect();
    lefts.sort_by(f64::total_cmp);
    let apart = lefts
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|apart| *apart > 0.0)
        .fold(f64::INFINITY, f64::min);
    let width = (apart * BAR).clamp(1.0, BAR_WIDEST);
    let top = |value: f64| frame.top(&figure.up, value).unwrap_or(frame.height);
    // How high the ones drawn so far stand at each place.
    let mut under = vec![0.0; first.points.len()];
    for bars in stack {
        pen.fill(ink(bars.ink));
        for ((x, value), under) in bars.points.iter().zip(&mut under) {
            let (Some(value), Some(left)) = (value, frame.left(&figure.across, *x)) else {
                continue;
            };
            let (from, to) = (top(*under), top(*under + value));
            pen.rect(left - width / 2.0, to.min(from), width, (from - to).abs());
            *under += value;
        }
    }
}

/// `points` joined.
fn trace(pen: &mut Pen, points: &[(f64, f64)]) {
    let Some(((x, y), rest)) = points.split_first() else {
        return;
    };
    pen.with(|painter| {
        let start = painter
            .line_join(LineJoin::Round)
            .begin_path()
            .move_to(*x as f32, *y as f32);
        rest.iter()
            .fold(start, |painter, (x, y)| {
                painter.line_to(*x as f32, *y as f32)
            })
            .stroke()
    });
}

fn disc(pen: &mut Pen, (x, y): (f64, f64), radius: f64) {
    pen.with(|painter| {
        painter
            .begin_path()
            .arc(
                x as f32,
                y as f32,
                radius as f32,
                Radians(0.0),
                Radians(TAU),
            )
            .fill()
    });
}

fn line(pen: &mut Pen, figure: &Figure, frame: &Frame, line: &Line, ink: Ink) {
    let color = ink(line.ink);
    pen.save();
    pen.fill(color);
    pen.with(|painter| {
        let painter = painter.stroke_color(color).line_width(line.width);
        if line.dashed {
            painter.line_dash(&[px(4.0), px(3.0)])
        } else {
            painter
        }
    });
    for run in runs(figure, frame, line) {
        match run[..] {
            // A value between two gaps is no line.
            [alone] => disc(pen, alone, f64::from(line.width)),
            _ => trace(pen, &run),
        }
    }
    pen.restore();
}

/// The stretches `line` is drawn in, each through one or more places.
pub(super) fn runs(figure: &Figure, frame: &Frame, line: &Line) -> Vec<Vec<(f64, f64)>> {
    let place = |(x, y): &(f64, Option<f64>)| {
        Some((
            frame.left(&figure.across, *x)?,
            frame.top(&figure.up, (*y)?)?,
        ))
    };
    let places: Vec<_> = line.points.iter().map(place).collect();
    let runs: Vec<Vec<(f64, f64)>> = match line.gaps {
        Gaps::Joined => vec![places.into_iter().flatten().collect()],
        Gaps::Left => places
            .split(Option::is_none)
            .map(|run| run.iter().flatten().copied().collect())
            .collect(),
    };
    runs.into_iter().filter(|run| !run.is_empty()).collect()
}

fn dots(pen: &mut Pen, figure: &Figure, frame: &Frame, dots: &[Dot], ink: Ink) {
    for dot in dots {
        if let Some(at) = frame.dot(figure, dot.x, dot.y) {
            pen.fill(ink(dot.ink));
            disc(pen, at, dot.radius);
        }
    }
}

/// The tail behind `dot`, `clear` as opaque as one is alone.
fn tail(pen: &mut Pen, figure: &Figure, frame: &Frame, dot: &Dot, clear: f32, ink: Ink) {
    let Some(at) = frame
        .dot(figure, dot.x, dot.y)
        .filter(|_| !dot.tail.is_empty())
    else {
        return;
    };
    let places: Vec<(f64, f64)> = dot
        .tail
        .iter()
        .filter_map(|(x, y)| frame.dot(figure, *x, *y))
        .chain([at])
        .collect();
    let steps = (places.len() - 1).max(1) as f32;
    for (step, pair) in places.windows(2).enumerate() {
        let share = FAINT + (CLEAR - FAINT) * step as f32 / steps;
        let color = ink(dot.ink.opacity(share * clear));
        pen.fill(color);
        pen.with(|painter| painter.stroke_color(color).line_width(TAIL));
        trace(pen, pair);
        disc(pen, pair[0], KNOT);
    }
}

/// `text` at (`left`, `middle`) in `color`, on a ground it reads on.
fn written(pen: &mut Pen, text: &str, (left, middle): (f64, f64), color: Hsla, ink: Ink) {
    pen.fill(ink(GROUND));
    let width = width_of(text, SMALL);
    pen.rect(left - 2.0, middle - LINE / 2.0, width + 4.0, LINE);
    pen.fill(color);
    pen.text(text, left, middle);
}

/// The markers' lines, each with its label at the top: right of it, or left
/// where there is no room, and a line further down where another is.
fn markers(pen: &mut Pen, figure: &Figure, frame: &Frame, ink: Ink) {
    pen.font(SMALL_FONT);
    pen.align(CanvasTextAlign::Left);
    let mut taken: Vec<(f64, f64, f64)> = Vec::new();
    for marker in &figure.markers {
        let left = frame.left(&figure.across, marker.x);
        let Some(left) = left.filter(|left| frame.holds(*left)) else {
            continue;
        };
        let color = ink(marker.ink);
        let at = crisp(left, frame.width);
        pen.save();
        pen.stroke(color);
        pen.with(|painter| painter.line_dash(&[px(4.0), px(3.0)]));
        pen.line(at, 0.0, at, frame.height);
        pen.restore();

        let width = width_of(&marker.label, SMALL);
        let start = if at + BESIDE + width <= frame.width {
            at + BESIDE
        } else {
            (at - BESIDE - width).max(0.0)
        };
        let mut middle = LINE / 2.0;
        while taken.iter().any(|(from, to, line)| {
            *line == middle && start < to + BESIDE && start + width + BESIDE > *from
        }) {
            middle += LINE;
        }
        taken.push((start, start + width, middle));
        written(pen, &marker.label, (start, middle), color, ink);
    }
}

fn names(pen: &mut Pen, figure: &Figure, frame: &Frame, ink: Ink) {
    pen.font(SMALL_FONT);
    pen.align(CanvasTextAlign::Left);
    for name in frame.names(figure) {
        let Layer::Dots(dots) = &figure.layers[name.layer] else {
            continue;
        };
        let dot = &dots[name.item];
        if let Some(text) = &dot.name {
            let at = (name.left, name.middle);
            written(pen, text, at, ink(dot.ink), ink);
        }
    }
}
