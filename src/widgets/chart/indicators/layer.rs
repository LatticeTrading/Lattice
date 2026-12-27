//! The indicators' layer: canvases over the plot's area and its panes,
//! under the chart's drawings and the crosshair, side by side on the bars,
//! each a piece of them ([`Stretch`]) on which every indicator that shows
//! is painted ([`paint`]) where it is drawn (the area on the
//! bars' prices, the strip along its bottom, or its pane: `grounds`): each
//! of its lines through its value at every bucket of the scene, over the
//! bucket's middle, as the plot draws a line's points, in its indicator's
//! color or, for a trend's line, in the bars' (the rising ones' under
//! them, the falling ones' over them), or as a dot at each
//! ([`Line::dotted`]); its columns ([`Columns`]), one a bucket from nothing
//! up or down, in the bars' colors.
//! In a pane, its kind's levels are dashed lines across it ([`levels`]),
//! under them all. The names of lines that have theirs on the plot
//! ([`Line::tagged`]) are at its right edge ([`tags`]).
//! A line of an indicator of several may be in a color after its
//! indicator's ([`Line::color_after`]). A line displaced ahead of its bars
//! goes on past the newest one, over the middles of the empty slots the
//! plot has right of it. Under an indicator's lines are the
//! areas its kind has filled ([`Fill`]): between two of its lines,
//! wherever both have a value, in the rising bars' color, faint, where the
//! first is over the second and in the falling ones' where it is under
//! it, changing where they cross: one shape from a crossing to the next.
//!
//! A pan moves the canvases with the bars ([`plot::on_bars`]) and paints
//! only a piece that comes in. A zoom, a scale that changes ([`Laid`]: the
//! prices', or one that fits the values that show), a bar or an indicator
//! that changes paints them again, and a piece whose painting
//! comes out as it was is not drawn again: a trade that moves the newest
//! bar draws the piece that bar is on, and those its lines reach displaced
//! in time. Nothing is painted while no indicator shows.

use std::{ops::Range, rc::Rc};

use nsh_core::{
    canvas::{Drawing, LineJoin},
    prelude::*,
};

use super::{COLORS, Columns, Computed, Fill, Line, Placement, bars_in, grounds};
use crate::{
    link::LinkColor,
    theme,
    widgets::{
        chart::session::ChartSession,
        common::{
            Pen,
            plot::{self, Pane, Prices, Scene, Stretch},
        },
    },
};

/// How wide a line is, in points.
const WIDTH: f32 = 1.25;
/// How opaque a quiet line is (a band about the main one).
const QUIET: f32 = 0.55;
/// How opaque a filled area is: the bars read through it.
const FILLED: f32 = 0.12;
/// How far off the plot (in plot heights) a value is drawn at most, as
/// the plot's own prices are: nothing is asked of the canvas beyond it.
const FAR: f64 = 64.0;
/// How opaque a column is: the bars show through one over them.
const COLUMN: f32 = 0.5;
/// How much of its bucket's width a column takes.
const COLUMN_WIDTH: f64 = 0.7;
/// How wide a dot is, in points: this much of its bucket, within the two.
const DOT_WIDTH: f64 = 0.4;
const DOT: (f64, f64) = (2.0, 3.0);
/// A line's name at the plot's edge: its text's size, its height, and how
/// far it is from the edge.
const TAG_SIZE: f32 = 10.0;
const TAG: f32 = 12.0;
const TAG_INSET: f32 = 4.0;

/// The colors lines are painted in: each link color's
/// ([`LinkColor::index`]), as it is and as a quiet line has it, and the
/// two a trend's line has, under the bars and over them; the two a filled
/// area has, where its first line is over its second and under it; those
/// a column of a bar that rose and one that fell have; and a level's.
pub(crate) struct Ink {
    pub plain: [Hsla; 5],
    pub quiet: [Hsla; 5],
    pub rising: Hsla,
    pub falling: Hsla,
    pub rose: Hsla,
    pub fell: Hsla,
    pub guide: Hsla,
    pub filled_rising: Hsla,
    pub filled_falling: Hsla,
}

impl Ink {
    /// The colors in the theme now (tracked: what reads them runs again
    /// when the theme changes).
    pub fn themed() -> Self {
        Self {
            plain: LinkColor::ALL.map(|link| color(link.role().get())),
            quiet: LinkColor::ALL.map(|link| color(link.role().opacity(QUIET).get())),
            rising: color(theme::BID.get()),
            falling: color(theme::ASK.get()),
            rose: color(theme::BID.opacity(COLUMN).get()),
            fell: color(theme::ASK.opacity(COLUMN).get()),
            guide: color(theme::TEXT_FAINT.get()),
            filled_rising: color(theme::BID.opacity(FILLED).get()),
            filled_falling: color(theme::ASK.opacity(FILLED).get()),
        }
    }

    fn of(&self, link: LinkColor, quiet: bool) -> Hsla {
        let colors = if quiet { &self.quiet } else { &self.plain };
        colors[link.index()]
    }
}

/// The color `steps` after `color` in the order new indicators take them
/// ([`COLORS`]), round to the first after the last.
fn after(color: LinkColor, steps: usize) -> LinkColor {
    let at = COLORS.iter().position(|known| *known == color);
    COLORS[(at.unwrap_or(0) + steps) % COLORS.len()]
}

/// The buckets a line may be drawn at on `piece` of `scene`'s bars, where
/// the last bar any has a value at is the one before `end`: those that hold
/// a bar, and past the newest those of the empty slots a line displaced
/// ahead reaches.
fn buckets(scene: &Scene, piece: &Stretch, end: usize) -> Range<usize> {
    let on = scene.buckets_on(piece);
    let last = end.max(scene.bars).div_ceil(scene.bucket);
    on.start.min(last)..on.end.min(last)
}

/// The shapes that fill the area between `above` and `below` on `piece` of
/// `scene`'s bars through `buckets`, on `ground`, wherever both have a
/// value: those where `above` is over `below`, then those where it is under
/// it. Each is the area from where the two cross (or start) to where they
/// next do (or end): its corners along `above`, then back along `below`.
fn filled(
    (scene, piece): (&Scene, &Stretch),
    buckets: Range<usize>,
    above: &Line,
    below: &Line,
    ground: &Pane,
    (top, bottom): (f64, f64),
) -> [Vec<Vec<(f64, f64)>>; 2] {
    let mut shapes = [Vec::new(), Vec::new()];
    // The shape so far: whether `above` is under `below` in it (none
    // while the two are level), and its corners along each.
    let mut under: Option<bool> = None;
    let mut along: Vec<(f64, f64)> = Vec::new();
    let mut back: Vec<(f64, f64)> = Vec::new();
    let mut close = |under: &mut Option<bool>, along: &mut Vec<_>, back: &mut Vec<_>| {
        let side = usize::from(under.take() == Some(true));
        let mut corners: Vec<(f64, f64)> = std::mem::take(along);
        corners.extend(back.drain(..).rev());
        if corners.len() > 2 {
            shapes[side].push(corners);
        }
    };
    // Where the two were at the bucket before: its x, and how far down the
    // plot each is.
    let mut before: Option<(f64, f64, f64)> = None;
    for at in buckets {
        let (x, bar) = scene.end_on(piece, at);
        let down = |value: f64| Some(ground.y_of(value)?.clamp(top, bottom));
        let both = || Some((down(above.at(bar)?)?, down(below.at(bar)?)?));
        let here = both().map(|(a, b)| (x, a, b));
        let Some((x, a, b)) = here else {
            close(&mut under, &mut along, &mut back);
            before = None;
            continue;
        };
        // Down the plot is under.
        let now = (a != b).then_some(a > b);
        if let (Some((x0, a0, b0)), Some(side), Some(now)) = (before, under, now)
            && side != now
        {
            // They crossed since the bucket before: the shape ends there,
            // and the next starts.
            let part = (b0 - a0) / ((b0 - a0) - (b - a));
            let cross = (x0 + (x - x0) * part, a0 + (a - a0) * part);
            along.push(cross);
            close(&mut under, &mut along, &mut back);
            along.push(cross);
        }
        under = now.or(under);
        along.push((x, a));
        back.push((x, b));
        before = here;
    }
    close(&mut under, &mut along, &mut back);
    shapes
}

/// `computed`'s indicators painted in order (later ones over earlier
/// ones) on `piece` of the bars of the plot showing `scene`, in `ink`'s
/// colors, each kept to where it is drawn: a line is cut where it has no
/// value, and where it starts over. A trend's line that changes sides is
/// painted a side at a time, each in its color; any other line in one
/// stroke. What an indicator's kind has filled is painted under its lines,
/// each color's shapes at once. No operation at all where nothing is on the
/// piece, so its canvas keeps no pixels.
pub(crate) fn paint(scene: &Scene, piece: &Stretch, computed: &Computed, ink: &Ink) -> Painter {
    let (_, width) = scene.place(piece);
    let buckets = buckets(scene, piece, computed.end());
    let mut pen = Pen(Painter::new());
    let mut painted = false;
    for (indicator, output, ground) in grounds(computed, scene) {
        let lines = &output.lines;
        let Some(ground) = ground.filter(|ground| ground.values().is_some()) else {
            continue;
        };
        let (top, height) = (f64::from(ground.top), f64::from(ground.height));
        let (highest, lowest) = (top - FAR * height, top + (FAR + 1.0) * height);
        pen.save();
        pen.clip(0.0, top, f64::from(width), height);
        if let Some(columns) = &output.columns {
            painted |= pillars(&mut pen, scene, piece, &ground, columns, ink);
        }
        for Fill { above, below } in indicator.kind().fills() {
            let (Some(above), Some(below)) = (lines.get(*above), lines.get(*below)) else {
                continue;
            };
            let on = (scene, piece);
            let shapes = filled(
                on,
                buckets.clone(),
                above,
                below,
                &ground,
                (highest, lowest),
            );
            for (shapes, color) in shapes.iter().zip([ink.filled_rising, ink.filled_falling]) {
                pen.fill(color);
                for shape in shapes {
                    pen.area(shape);
                    painted = true;
                }
            }
        }
        for line in lines {
            if line.is_dotted() {
                pen.fill(ink.of(
                    after(indicator.color(), line.color_after()),
                    line.is_quiet(),
                ));
                let wide = (scene.pitch() * DOT_WIDTH).clamp(DOT.0, DOT.1);
                for at in buckets.clone() {
                    let (x, bar) = scene.end_on(piece, at);
                    let y = line.at(bar).and_then(|value| ground.y_of(value));
                    // One off its ground is cut by the clip, and not drawn.
                    if let Some(y) = y.filter(|y| (top..=top + height).contains(y)) {
                        pen.rect(x - wide / 2.0, y - wide / 2.0, wide, wide);
                        painted = true;
                    }
                }
                continue;
            }
            let strokes = match line.rising_at(0) {
                _ if line.changes_sides() => {
                    vec![(ink.rising, Some(true)), (ink.falling, Some(false))]
                }
                Some(true) => vec![(ink.rising, None)],
                Some(false) => vec![(ink.falling, None)],
                None => {
                    let color = after(indicator.color(), line.color_after());
                    vec![(ink.of(color, line.is_quiet()), None)]
                }
            };
            for (stroke, side) in strokes {
                let mut points = false;
                pen.with(|painter| {
                    let mut painter = painter
                        .stroke_color(stroke)
                        .line_width(WIDTH)
                        .line_join(LineJoin::Round)
                        .begin_path();
                    // The bar the line was last drawn to, which the next
                    // is joined to unless the line starts over between
                    // them.
                    let mut drawn = None;
                    for at in buckets.clone() {
                        let (x, bar) = scene.end_on(piece, at);
                        let y = (line.at(bar).and_then(|value| ground.y_of(value)))
                            // Of a trend's line, the bars on this side.
                            .filter(|_| side.is_none() || line.rising_at(bar) == side);
                        let Some(y) = y else {
                            drawn = None;
                            continue;
                        };
                        let (x, y) = (x as f32, y.clamp(highest, lowest) as f32);
                        let joined = drawn.is_some_and(|drawn| !line.restarts(drawn, bar));
                        painter = if joined {
                            painter.line_to(x, y)
                        } else {
                            painter.move_to(x, y)
                        };
                        points = true;
                        drawn = Some(bar);
                    }
                    if points { painter.stroke() } else { painter }
                });
                painted |= points;
            }
        }
        pen.restore();
    }
    if painted { pen.0 } else { Painter::new() }
}

/// How far down the plot the levels of `computed`'s indicators drawn in
/// panes on `scene` are, in points: each on a half point, so it is one
/// sharp line.
pub(crate) fn levels(scene: &Scene, computed: &Computed) -> Vec<f32> {
    let below = grounds(computed, scene).filter_map(|(indicator, _, ground)| {
        let below = indicator.placement() == Placement::Below;
        ground.filter(|_| below).map(|ground| (indicator, ground))
    });
    let levels = below.flat_map(|(indicator, ground)| {
        let all = indicator.kind().guides().iter().chain(indicator.levels());
        all.filter_map(move |level| {
            let y = ground.y_of(*level)?.round() as f32;
            ground.holds(y).then_some(y + 0.5)
        })
    });
    levels.collect()
}

/// The name of a line at the plot's right edge: what it says, how far down
/// the plot its line is there, in points, and in what color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tag {
    pub name: &'static str,
    pub y: f32,
    pub color: LinkColor,
}

/// The names of `computed`'s lines that have theirs on the plot showing
/// `scene`, where their lines are at the last bar that shows; one that
/// would touch another before it, or is not whole over its line on the
/// ground, is left out.
pub(crate) fn tags(scene: &Scene, computed: &Computed) -> Vec<Tag> {
    let Some((_, end)) = scene.bars_shown() else {
        return Vec::new();
    };
    let mut tags: Vec<Tag> = Vec::new();
    for (indicator, output, ground) in grounds(computed, scene) {
        let Some(ground) = ground else {
            continue;
        };
        for line in &output.lines {
            let Some(name) = line.tag() else {
                continue;
            };
            let y = line.at(end - 1).and_then(|value| ground.y_of(value));
            let Some(y) = y.map(|y| y as f32) else {
                continue;
            };
            let whole = y >= ground.top + TAG && y <= ground.top + ground.height;
            if whole && tags.iter().all(|tag| (tag.y - y).abs() >= TAG) {
                tags.push(Tag {
                    name,
                    y,
                    color: after(indicator.color(), line.color_after()),
                });
            }
        }
    }
    tags
}

/// The column of each bucket of `scene` any of which is on `piece` of its
/// bars, on `ground`: from nothing up or down to what `columns` has for it.
/// A bucket with no value has none. Whether there is any.
fn pillars(
    pen: &mut Pen,
    scene: &Scene,
    piece: &Stretch,
    ground: &Pane,
    columns: &Columns,
    ink: &Ink,
) -> bool {
    let width = f64::from(scene.place(piece).1);
    let wide = (scene.pitch() * COLUMN_WIDTH).max(1.0);
    let Some(nothing) = ground.y_of(0.0) else {
        return false;
    };
    let mut painted = false;
    let held = (scene.first_bucket..).zip(&scene.buckets);
    let on = scene.buckets_on(piece);
    let before = on.start.saturating_sub(scene.first_bucket);
    for (at, bucket) in held.skip(before).take_while(|(at, _)| *at < on.end) {
        let (x, _) = scene.end_on(piece, at);
        if x + wide / 2.0 <= 0.0 || x - wide / 2.0 >= width {
            continue;
        }
        for (_, value) in columns.each(bars_in(scene, at)) {
            let value = value.filter(|value| *value != 0.0);
            let Some((value, y)) = value.and_then(|value| Some((value, ground.y_of(value)?)))
            else {
                continue;
            };
            // No shorter than a point, so what traded little still shows.
            let tall = (nothing - y).abs().clamp(1.0, f64::from(ground.height));
            let top = if value > 0.0 { nothing - tall } else { nothing };
            pen.fill(match columns.rises(value, bucket) {
                Some(true) => ink.rose,
                Some(false) => ink.fell,
                None => ink.guide,
            });
            pen.rect(x - wide / 2.0, top, wide, tall);
            painted = true;
        }
    }
    painted
}

/// All that places what is painted on the pieces of a scene's bars: where
/// the bars are along them, and each indicator's place and scale down the
/// plot. While it stays (the plot is panned, and no scale follows the bars
/// that come and go), every piece is as it was painted.
#[derive(Debug, PartialEq)]
pub(crate) struct Laid {
    bars: plot::Laid,
    grounds: Vec<Option<(f32, f32, Option<Prices>)>>,
}

impl Laid {
    pub fn of(scene: &Scene, computed: &Computed) -> Self {
        let grounds = grounds(computed, scene).map(|(_, _, ground)| {
            ground.map(|ground| (ground.top, ground.height, ground.values()))
        });
        Self {
            bars: scene.laid(),
            grounds: grounds.collect(),
        }
    }
}

/// What is painted on a piece, equal to what paints the same.
#[derive(Clone)]
struct Painted(Rc<Drawing>);

impl PartialEq for Painted {
    fn eq(&self, other: &Self) -> bool {
        *self.0 == *other.0
    }
}

/// The canvases of `session`'s indicators, over the plot's area and its
/// panes: what the chart lays over its plot under its drawings.
pub(crate) fn layer(session: &Rc<ChartSession>) -> View {
    let (scene, lines) = (session.plot.scene, session.indicators);
    // What a pan mostly leaves as it was, so that it paints nothing.
    let laid =
        computed(move || lines.with(|lines| scene.with(|scene| Laid::of(&scene.0, &lines.0))));
    // None while no indicator shows, so nothing is painted then.
    let pieces = computed(move || {
        if lines.with(|lines| lines.0.is_blank()) {
            return Vec::new();
        }
        scene.with(|scene| scene.0.pieces())
    });
    let canvases = each(
        move || pieces.get(),
        |piece: &Stretch| piece.number,
        move |piece, _| {
            let painted = computed(move || {
                laid.with(|_| ());
                let (piece, ink) = (piece.get(), Ink::themed());
                lines.with(|lines| {
                    let painter =
                        scene.with_untracked(|scene| paint(&scene.0, &piece, &lines.0, &ink));
                    Painted(Rc::new(painter.finish()))
                })
            });
            let place = computed(move || scene.with(|scene| scene.0.place(&piece.get())));
            let number = piece.with_untracked(|piece| piece.number);
            canvas(move || painted.with(|painted| Painter::from(painted.0.as_ref().clone())))
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(move || px(place.get().0))
                .w(move || px(place.get().1))
                .test_id(&format!("chart-indicator-lines-{number}"))
        },
    );
    let across = computed(move || scene.with(|scene| scene.0.width));
    let level = move |at: usize, levels: Memo<Vec<f32>>| {
        canvas(move || level(across.get(), Ink::themed().guide))
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .top(move || {
                px(levels.with(|levels| levels.get(at).copied().unwrap_or_default()) - 1.5)
            })
            .h(px(LEVEL))
            .test_id(&format!("chart-indicator-level-{at}"))
    };
    let levels =
        computed(move || lines.with(|lines| scene.with(|scene| levels(&scene.0, &lines.0))));
    let count = computed(move || levels.with(Vec::len));
    let tags = computed(move || lines.with(|lines| scene.with(|scene| tags(&scene.0, &lines.0))));
    let named = computed(move || tags.with(Vec::len));
    view()
        .absolute()
        .size_full()
        .child(plot::area().child(each(
            move || (0..count.get()).collect::<Vec<_>>(),
            |at: &usize| *at,
            move |at, _| level(at.get_untracked(), levels),
        )))
        .child(plot::on_bars(scene, canvases))
        .child(plot::area().child(each(
            move || (0..named.get()).collect::<Vec<_>>(),
            |at: &usize| *at,
            move |at, _| tag(at.get_untracked(), tags),
        )))
}

/// The name `at` of `tags`, over its line at the plot's right edge.
fn tag(at: usize, tags: Memo<Vec<Tag>>) -> Text {
    let tag = computed(move || tags.with(|tags| tags.get(at).copied()));
    text(move || tag.get().map_or("", |tag| tag.name).to_owned())
        .absolute()
        .right(px(TAG_INSET))
        .top(move || px(tag.get().map_or(0.0, |tag| tag.y) - TAG))
        .number_of_lines(1)
        .text_size(px(TAG_SIZE))
        .text_color(move || {
            let color = tag.get().map(|tag| tag.color);
            color.map_or_else(|| theme::TEXT_MUTED.get(), |color| color.role().get())
        })
        .test_id(&format!("chart-indicator-tag-{at}"))
}

/// How tall a level's canvas is, the line in its middle.
const LEVEL: f32 = 3.0;

/// A level: a dashed line `width` points long in `color`, down the middle
/// of its canvas.
fn level(width: f32, color: Hsla) -> Painter {
    Painter::new()
        .stroke_color(color)
        .line_width(1.0_f32)
        .line_dash(&[px(3.0), px(3.0)])
        .begin_path()
        .move_to(0.0, LEVEL / 2.0)
        .line_to(width, LEVEL / 2.0)
        .stroke()
}
