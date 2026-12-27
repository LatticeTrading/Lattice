//! What is marked on the plot: prices as lines to its right edge, each with
//! its name there ([`Level`]), and moments as lines down it and its panes,
//! each with its name at the bottom of the plot's area ([`Mark`]).
//!
//! Both are plain data. [`place`] puts them on the plot as it looks now,
//! with the series' times ([`Timeline`]), and [`layer`] paints what it gives
//! ([`Placed`]); neither knows what is marked. The prices the plot fits
//! make no room for a level: one that is off the plot does not show.
//!
//! Names that would overlap are joined: levels nearer to each other than a
//! name is tall share one (`PDH PWH`), as moments at one place do. Moments
//! are given in groups, the ones that matter most first, and one nearer
//! than what the caller allows to one of a group before its own is left
//! out, as are those of one group that are so near to each other.

use nsh_core::prelude::*;

use crate::{
    theme,
    widgets::common::{
        Pen, SMALL_FONT,
        plot::{self, Scene, Timeline},
        width_of,
    },
};

/// A price marked from a moment on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Level {
    pub name: &'static str,
    pub price: f64,
    /// Unix seconds.
    pub from: f64,
}

/// A moment marked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mark {
    pub name: &'static str,
    /// Unix seconds.
    pub time: f64,
}

/// How tall a name is with the room about it, and how far it is over what
/// it names.
const NAME: f64 = 12.0;
const OVER: f64 = 3.0;
/// How far a level's name ends from the plot's right edge: clear of the
/// names indicators' lines have there (`R1`).
const FROM_EDGE: f64 = 24.0;
/// How far right of its line a moment's name starts.
const BESIDE: f64 = 3.0;
/// Two moments nearer than this are at one place, in points.
const SAME: f64 = 1.0;
/// How opaque the lines are: a level, and a moment, which is only to be
/// found when looked for.
const LEVEL: f32 = 0.8;
const MOMENT: f32 = 0.35;
/// How opaque the ground behind a level's name is.
const GROUND: f32 = 0.8;
/// A name's size, and the room its ground leaves beside it.
const SIZE: f64 = 10.0;
const PAD: f64 = 2.0;

/// What is marked, on the plot as it looks now, in points from its area's
/// top left.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Placed {
    /// The area's width and height, and how far down its panes go.
    size: (f64, f64, f64),
    /// Each level's line: where it starts, and how far down it is.
    pub levels: Vec<(f64, f64)>,
    /// The levels' names, joined, and how far down each one's line of text
    /// is.
    pub names: Vec<(String, f64)>,
    /// Each moment's line, and its name.
    pub moments: Vec<(f64, String)>,
}

/// `levels` and the `groups` of moments (each in time order) on the plot
/// showing `scene`, of the series whose slots' times are `times`. Moments
/// nearer than `apart` points are left out as the module says.
pub(crate) fn place(
    scene: &Scene,
    times: Timeline<'_>,
    levels: &[Level],
    groups: &[Vec<Mark>],
    apart: f64,
) -> Placed {
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    let x_of = |time: f64| Some(scene.x_of(times.slot_of(time)?));

    let shown = levels.iter().filter_map(|level| {
        let (x, y) = (x_of(level.from)?, scene.y_of(level.price));
        let on = x < width && (0.0..=height).contains(&y);
        on.then_some((x.max(0.0), sharp(y), level.name))
    });
    let mut shown: Vec<(f64, f64, &str)> = shown.collect();
    // Down the plot; of two at one price, the first given first.
    shown.sort_by(|left, right| left.1.total_cmp(&right.1));
    let mut names: Vec<(String, f64)> = Vec::new();
    for (_, y, name) in &shown {
        // Over its line, or as far up as it is whole.
        let at = (y - OVER).max(NAME - OVER);
        match names.last_mut() {
            Some((joined, over)) if at - *over < NAME => {
                joined.push(' ');
                joined.push_str(name);
            }
            _ => names.push(((*name).to_owned(), at)),
        }
    }

    let mut moments: Vec<(f64, String)> = Vec::new();
    for group in groups {
        let group = group.iter();
        let spots: Vec<(f64, &str)> = group
            .filter_map(|mark| Some((x_of(mark.time)?, mark.name)))
            .collect();
        for (at, (x, name)) in spots.iter().enumerate() {
            let clear = |other: f64| {
                let far = (other - x).abs();
                far < SAME || far >= apart
            };
            let beside = [at.checked_sub(1), Some(at + 1)];
            let mut beside = beside.into_iter().flatten().filter_map(|at| spots.get(at));
            if !beside.all(|(other, _)| clear(*other)) {
                continue;
            }
            if let Some((_, joined)) = moments.iter_mut().find(|(held, _)| (held - x).abs() < SAME)
            {
                joined.push(' ');
                joined.push_str(name);
            } else if moments.iter().all(|(held, _)| clear(*held)) {
                moments.push((*x, (*name).to_owned()));
            }
        }
    }
    // Those off the plot counted: what shows does not change as they come.
    moments.retain(|(x, _)| (0.0..=width).contains(x));
    for (x, _) in &mut moments {
        *x = sharp(*x);
    }

    Placed {
        size: (width, height, height + f64::from(scene.below())),
        levels: shown.into_iter().map(|(x, y, _)| (x, y)).collect(),
        names,
        moments,
    }
}

/// `at` on the middle of a point, so a line there is one sharp one.
fn sharp(at: f64) -> f64 {
    at.floor() + 0.5
}

/// The colors marks are painted in.
pub(crate) struct Ink {
    pub level: Hsla,
    pub moment: Hsla,
    pub name: Hsla,
    /// Behind a level's name: the bars under it would cut through it.
    pub ground: Hsla,
}

impl Ink {
    /// The colors in the theme now (tracked).
    fn themed() -> Self {
        let color = nsh_core::element::color;
        Self {
            level: color(theme::TEXT_MUTED.opacity(LEVEL).get()),
            moment: color(theme::TEXT_FAINT.opacity(MOMENT).get()),
            name: color(theme::TEXT_MUTED.get()),
            ground: color(theme::BACKGROUND.opacity(GROUND).get()),
        }
    }
}

/// `placed` painted in `ink`'s colors: the moments under the levels.
pub(crate) fn paint(placed: &Placed, ink: &Ink) -> Painter {
    let (width, height, bottom) = placed.size;
    let mut pen = Pen(Painter::new());
    pen.font(SMALL_FONT);
    pen.stroke(ink.moment);
    for (x, _) in &placed.moments {
        pen.line(*x, 0.0, *x, bottom);
    }
    pen.stroke(ink.level);
    for (x, y) in &placed.levels {
        pen.line(*x, *y, width, *y);
    }
    pen.fill(ink.name);
    for (x, name) in &placed.moments {
        pen.text(name, x + BESIDE, height - OVER);
    }
    pen.align(nsh_core::canvas::CanvasTextAlign::Right);
    let right = width - FROM_EDGE;
    for (name, y) in &placed.names {
        let wide = width_of(name, SIZE) + 2.0 * PAD;
        pen.fill(ink.ground);
        pen.rect(right + PAD - wide, y + PAD - NAME + 1.0, wide, NAME - 1.0);
        pen.fill(ink.name);
        pen.text(name, right, *y);
    }
    pen.0
}

/// The canvas of what is marked, over the plot's area and its panes; none
/// while nothing is.
pub(crate) fn layer(placed: Memo<Option<Placed>>) -> View {
    let marked = computed(move || placed.with(Option::is_some));
    plot::area().child(dynamic(move || {
        marked.get().then(|| {
            canvas(move || {
                placed.with(|placed| match placed {
                    Some(placed) => paint(placed, &Ink::themed()),
                    None => Painter::new(),
                })
            })
            .absolute()
            .size_full()
            .test_id("chart-marks")
        })
    }))
}
