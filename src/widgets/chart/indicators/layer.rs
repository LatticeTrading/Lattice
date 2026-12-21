//! The indicators' layer: one canvas over the plot's area and its panes,
//! under the chart's drawings and the crosshair, on which every indicator
//! that shows is painted ([`paint`]) where it is drawn (the area on the
//! bars' prices, the strip along its bottom, or its pane: `grounds`): each
//! of its lines through its value at every bucket of the scene, over the
//! bucket's middle, as the plot draws a line's points, in its indicator's
//! color or, for a trend's line, in the bars' (the rising ones' under
//! them, the falling ones' over them); its columns, one a bucket from the
//! bottom of where it is drawn, in the color of the bucket's rise or fall;
//! and, in a pane, its kind's levels as dashed lines across it.
//! A line of an indicator of several may be in a color after its
//! indicator's ([`Line::color_after`]). A line displaced ahead of its bars
//! goes on past the newest one, over the middles of the empty slots the
//! plot has right of it ([`spot`]). Under an indicator's lines are the
//! areas its kind has filled ([`Fill`]): between two of its lines,
//! wherever both have a value, in the rising bars' color, faint, where the
//! first is over the second and in the falling ones' where it is under
//! it, changing where they cross: one shape from a crossing to the next.
//! It is painted again when the plot moves or its series or an indicator
//! changes, and not at all while no indicator shows.

use std::rc::Rc;

use nsh_core::{canvas::LineJoin, prelude::*};

use super::{COLORS, Computed, Fill, Line, Placement, grounds};
use crate::{
    data::ferris::Candle,
    link::LinkColor,
    theme,
    widgets::{
        chart::session::ChartSession,
        common::{
            Pen, Shared,
            plot::{self, Pane, Scene},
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

/// The buckets a line may be drawn at on `scene`'s plot, where the last
/// bar any has a value at is the one before `end`: the scene's own, and
/// past the newest bar those of the empty slots under the plot (and one
/// more) that a line displaced ahead reaches.
fn buckets(scene: &Scene, end: usize) -> std::ops::Range<usize> {
    let held = scene.first_bucket + scene.buckets.len();
    if end <= scene.bars {
        return scene.first_bucket..held;
    }
    let bucket = scene.bucket as f64;
    let first = ((scene.left / bucket).floor() - 1.0).max(scene.first_bucket as f64) as usize;
    let last = ((scene.right / bucket).floor() + 2.0).max(0.0) as usize;
    first..last.min(end.div_ceil(scene.bucket)).max(held)
}

/// The middle of bucket `at`'s slots on `scene`'s plot, in points from its
/// left edge, and the bar a line is read at there: the newest of the
/// bucket's bars ([`Scene::bucket_end`]) and, past the series' newest bar,
/// the last of its slots. None for a bucket of bars the scene does not
/// hold.
fn spot(scene: &Scene, at: usize) -> Option<(f64, usize)> {
    scene.bucket_end(at).or_else(|| {
        (at * scene.bucket >= scene.bars).then(|| {
            (
                scene.x_of((at as f64 + 0.5) * scene.bucket as f64),
                (at + 1) * scene.bucket - 1,
            )
        })
    })
}

/// The shapes that fill the area between `above` and `below` on `scene`'s
/// plot through `buckets`, on `ground`, wherever both have a value: those where `above`
/// is over `below`, then those where it is under it. Each is the area
/// from where the two cross (or start) to where they next do (or end):
/// its corners along `above`, then back along `below`.
fn filled(
    scene: &Scene,
    buckets: std::ops::Range<usize>,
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
        let here = spot(scene, at).and_then(|(x, bar)| {
            let down = |value: f64| Some(ground.y_of(value)?.clamp(top, bottom));
            Some((x, down(above.at(bar)?)?, down(below.at(bar)?)?))
        });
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
/// ones) on the plot showing `scene`, in `ink`'s colors, each kept to
/// where it is drawn: a line is cut where it has no value, and where it
/// starts over. A trend's line that changes sides is painted a side at a
/// time, each in its color; any other line in one stroke. What an
/// indicator's kind has filled is painted under its lines, each color's
/// shapes at once.
pub(crate) fn paint(scene: &Scene, computed: &Computed, ink: &Ink) -> Painter {
    let width = f64::from(scene.width);
    let buckets = buckets(scene, computed.end());
    let mut pen = Pen(Painter::new());
    for (indicator, lines, ground) in grounds(computed, scene) {
        let Some(ground) = ground.filter(|ground| ground.values().is_some()) else {
            continue;
        };
        let (top, height) = (f64::from(ground.top), f64::from(ground.height));
        let (highest, lowest) = (top - FAR * height, top + (FAR + 1.0) * height);
        pen.save();
        pen.clip(0.0, top, width, height);
        if indicator.placement() == Placement::Below {
            guides(&mut pen, &ground, indicator.kind().guides(), width, ink);
        }
        if let Some(of) = indicator.kind().columns() {
            pillars(&mut pen, scene, &ground, of, ink);
        }
        for Fill { above, below } in indicator.kind().fills() {
            let (Some(above), Some(below)) = (lines.get(*above), lines.get(*below)) else {
                continue;
            };
            let reach = (highest, lowest);
            let shapes = filled(scene, buckets.clone(), above, below, &ground, reach);
            for (shapes, color) in shapes.iter().zip([ink.filled_rising, ink.filled_falling]) {
                pen.fill(color);
                for shape in shapes {
                    pen.area(shape);
                }
            }
        }
        for line in lines {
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
                        let spot = spot(scene, at)
                            .and_then(|(x, bar)| Some((x, bar, ground.y_of(line.at(bar)?)?)))
                            // Of a trend's line, the bars on this side.
                            .filter(|(_, bar, _)| side.is_none() || line.rising_at(*bar) == side);
                        let Some((x, bar, y)) = spot else {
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
                        drawn = Some(bar);
                    }
                    painter.stroke()
                });
            }
        }
        pen.restore();
    }
    pen.0
}

/// The levels `at` of what is drawn on `ground`, as dashed lines across
/// the plot's `width`.
fn guides(pen: &mut Pen, ground: &Pane, at: &[f64], width: f64, ink: &Ink) {
    for level in at {
        let Some(y) = ground.y_of(*level) else {
            continue;
        };
        // On a half point, so it is one sharp line.
        let y = y.round() as f32 + 0.5;
        pen.save();
        pen.with(|painter| {
            painter
                .stroke_color(ink.guide)
                .line_width(1.0_f32)
                .line_dash(&[px(3.0), px(3.0)])
                .begin_path()
                .move_to(0.0, y)
                .line_to(width as f32, y)
                .stroke()
        });
        pen.restore();
    }
}

/// The column of each bucket of `scene` on `ground`: from its bottom up
/// to the bucket's value (`of` it), in the color of the bucket's rise or
/// fall. A bucket with no value has none.
fn pillars(pen: &mut Pen, scene: &Scene, ground: &Pane, of: fn(&Candle) -> Option<f64>, ink: &Ink) {
    let wide = (scene.pitch() * COLUMN_WIDTH).max(1.0);
    let bottom = f64::from(ground.top + ground.height);
    for (number, bucket) in scene.buckets.iter().enumerate() {
        let spot = scene.bucket_end(scene.first_bucket + number);
        let value = of(bucket).filter(|value| *value > 0.0);
        let (Some((x, _)), Some(y)) = (spot, value.and_then(|value| ground.y_of(value))) else {
            continue;
        };
        // No shorter than a point, so what traded little still shows.
        let tall = (bottom - y).clamp(1.0, f64::from(ground.height));
        pen.fill(if bucket.close >= bucket.open {
            ink.rose
        } else {
            ink.fell
        });
        pen.rect(x - wide / 2.0, bottom - tall, wide, tall);
    }
}

/// The canvas of `session`'s indicators, over the plot's area and its
/// panes: a child of what the chart lays over its plot.
pub(crate) fn layer(session: &Rc<ChartSession>) -> View {
    let (scene, lines) = (session.plot.scene, session.indicators);
    // Nothing while no indicator shows, so the plot's moves paint nothing
    // then.
    let painted = computed(move || {
        let lines = lines.get();
        (!lines.0.is_blank()).then(|| {
            let ink = Ink::themed();
            scene.with(|scene| Shared::new(paint(&scene.0, &lines.0, &ink)))
        })
    });
    plot::area().child(
        canvas(move || {
            painted.with(|painted| {
                painted
                    .as_ref()
                    .map_or_else(Painter::new, |painted| painted.0.as_ref().clone())
            })
        })
        .absolute()
        .size_full()
        .test_id("chart-indicator-lines"),
    )
}
