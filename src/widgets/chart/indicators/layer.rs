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
//! It is painted again when the plot moves or its series or an indicator
//! changes, and not at all while no indicator shows.

use std::rc::Rc;

use nsh_core::{canvas::LineJoin, prelude::*};

use super::{Columns, Computed, Placement, grounds};
use crate::{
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
/// How far off the plot (in plot heights) a value is drawn at most, as
/// the plot's own prices are: nothing is asked of the canvas beyond it.
const FAR: f64 = 64.0;
/// How opaque a column is: the bars show through one over them.
const COLUMN: f32 = 0.5;
/// How much of its bucket's width a column takes.
const COLUMN_WIDTH: f64 = 0.7;

/// The colors lines are painted in: each link color's
/// ([`LinkColor::index`]), as it is and as a quiet line has it, and the
/// two a trend's line has, under the bars and over them; those a column
/// of a bar that rose and one that fell have; and a level's.
pub(crate) struct Ink {
    pub plain: [Hsla; 5],
    pub quiet: [Hsla; 5],
    pub rising: Hsla,
    pub falling: Hsla,
    pub rose: Hsla,
    pub fell: Hsla,
    pub guide: Hsla,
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
        }
    }

    fn of(&self, link: LinkColor, quiet: bool) -> Hsla {
        let colors = if quiet { &self.quiet } else { &self.plain };
        colors[link.index()]
    }
}

/// `computed`'s indicators painted in order (later ones over earlier
/// ones) on the plot showing `scene`, in `ink`'s colors, each kept to
/// where it is drawn: a line is cut where it has no value, and where it
/// starts over. A trend's line is painted a side at a time, each in its
/// color.
pub(crate) fn paint(scene: &Scene, computed: &Computed, ink: &Ink) -> Painter {
    let width = f64::from(scene.width);
    let buckets = scene.first_bucket..scene.first_bucket + scene.buckets.len();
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
        if let Some(columns) = indicator.kind().columns() {
            pillars(&mut pen, scene, &ground, columns, ink);
        }
        for line in lines {
            let strokes = if line.is_trend() {
                vec![(ink.rising, Some(true)), (ink.falling, Some(false))]
            } else {
                vec![(ink.of(indicator.color(), line.is_quiet()), None)]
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
                        let spot = scene
                            .bucket_end(at)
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

/// `columns` of each bucket of `scene` on `ground`: from its bottom up to
/// the bucket's value, in the color of the bucket's rise or fall. A
/// bucket with no value has none.
fn pillars(pen: &mut Pen, scene: &Scene, ground: &Pane, columns: Columns, ink: &Ink) {
    let wide = (scene.pitch() * COLUMN_WIDTH).max(1.0);
    let bottom = f64::from(ground.top + ground.height);
    for (number, bucket) in scene.buckets.iter().enumerate() {
        let spot = scene.bucket_end(scene.first_bucket + number);
        let value = (columns.of)(bucket).filter(|value| *value > 0.0);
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
