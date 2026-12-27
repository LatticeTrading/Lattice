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
//!
//! What is dated ([`Dated`]: a time, a tag and a text) is marked apart from
//! those ([`place_dates`], [`dates_layer`]): on the bar it falls on, all that
//! falls on one sharing its dashed line and its tag (`CPI +2`), or, where the
//! day alone is known and the bars are shorter, as that day, shaded. With the
//! pointer over it its text shows ([`dates_hover`]). None of it takes a press:
//! what is drawn on the plot is drawn over it.

use std::{ops::Range, rc::Rc};

use nsh_core::{PointerEvents, prelude::*};

use crate::{
    theme,
    widgets::{
        chart::indicators::DAY,
        common::{
            Pen, SMALL_FONT,
            plot::{self, Scene, Timeline},
            width_of,
        },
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

/// Something dated that is marked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dated {
    /// Unix seconds: its time, or the start in UTC of the day it is on.
    pub time: f64,
    /// Its day alone is known.
    pub all_day: bool,
    /// How much it matters: of several with one tag, the most names it.
    pub weight: u8,
    pub tag: &'static str,
    /// What it says on hover.
    pub text: Rc<str>,
}

/// How far over the plot's bottom the tags are: over the sessions' names.
const TAG_OVER: f64 = OVER + NAME;
/// The room between two tags, and how far from its line one is hovered.
const TAG_APART: f64 = 4.0;
const REACH: f64 = 4.0;
/// The most texts that show at once.
const MOST_TEXTS: usize = 5;
/// How opaque a dated line is, and a day's shade.
const DATED: f32 = 0.7;
const SHADE: f32 = 0.07;
/// The hovered text's widest, and how far it is from its line and over the
/// tags.
const TEXT_WIDTH: f32 = 340.0;
const TEXT_BESIDE: f32 = 12.0;
const TEXT_OVER: f32 = 8.0;

/// Where what is dated is on the plot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Spot {
    /// A line, so far across.
    Line(f64),
    /// A day, from and to so far across.
    Day(f64, f64),
}

/// What is dated, on the plot as it looks now, in points from its area's top
/// left.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Dates {
    /// The area's width and height, and how far down its panes go.
    size: (f64, f64, f64),
    /// Each place something is at, left to right, with its texts.
    pub spots: Vec<(Spot, Vec<Rc<str>>)>,
    /// The tags: what each says, where it starts and ends across, and which
    /// of the places it is of.
    pub tags: Vec<(String, (f64, f64), Range<usize>)>,
}

/// `dated` on the plot showing `scene`, of the series whose slots' times are
/// `times` and whose bars last `step` seconds (0 for ticks).
pub(crate) fn place_dates(scene: &Scene, times: Timeline<'_>, dated: &[Dated], step: f64) -> Dates {
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    let bucket = scene.bucket as f64;
    let mut found: Vec<(Spot, &Dated)> = dated
        .iter()
        .filter_map(|one| {
            let slot = times.slot_of(one.time)?;
            let spot = if one.all_day && step < DAY {
                let end = times.slot_of(one.time + DAY)?;
                Spot::Day(scene.x_of(slot).max(0.0), scene.x_of(end).min(width))
            } else {
                // The middle of the bar it falls on, as the crosshair is.
                let at = (slot / bucket).floor() + 0.5;
                Spot::Line(sharp(scene.x_of(at * bucket)))
            };
            let on = match spot {
                Spot::Line(x) => (0.0..=width).contains(&x),
                Spot::Day(from, to) => from < to,
            };
            on.then_some((spot, one))
        })
        .collect();
    let start = |spot: &Spot| match *spot {
        Spot::Line(x) | Spot::Day(x, _) => x,
    };
    // Left to right, a day before the lines on it, and what matters most
    // first.
    found.sort_by(|(left, one), (right, other)| {
        let line = |spot: &Spot| matches!(spot, Spot::Line(_));
        let place = start(left).total_cmp(&start(right));
        let place = place.then(line(left).cmp(&line(right)));
        place.then(other.weight.cmp(&one.weight))
    });

    let mut spots: Vec<(Spot, Vec<Rc<str>>)> = Vec::new();
    // Each tag's word, its weight and how many it stands for, where it is and
    // the places it is of.
    let mut words: Vec<(&str, u8, usize, f64, Range<usize>)> = Vec::new();
    for (spot, one) in found {
        match spots.last_mut() {
            Some((last, texts)) if *last == spot => texts.push(one.text.clone()),
            _ => spots.push((spot, vec![one.text.clone()])),
        }
        let (at, x) = (spots.len(), start(&spot) + BESIDE);
        match words.last_mut() {
            // One that would touch the last tag is counted by it.
            Some((word, weight, count, from, of))
                if x < *from + width_of(&tag_text(word, *count), SIZE) + TAG_APART =>
            {
                if one.weight > *weight {
                    (*word, *weight) = (one.tag, one.weight);
                }
                *count += 1;
                of.end = at;
            }
            _ => words.push((one.tag, one.weight, 1, x, at - 1..at)),
        }
    }
    let mut tags: Vec<(String, (f64, f64), Range<usize>)> = Vec::new();
    while let Some((word, weight, count, x, of)) = words.pop() {
        let text = tag_text(word, count);
        let wide = width_of(&text, SIZE);
        // Left of its line where there is no room right of it.
        let x = if x + wide > width {
            (x - 2.0 * BESIDE - wide).max(0.0)
        } else {
            x
        };
        // Where that is on the tag before it, the two are one.
        if let Some((before, most, held, from, all)) = words.last_mut()
            && x < *from + width_of(&tag_text(before, *held), SIZE) + TAG_APART
        {
            if weight > *most {
                (*before, *most) = (word, weight);
            }
            *held += count;
            all.end = of.end;
            continue;
        }
        tags.push((text, (x, x + wide), of));
    }
    tags.reverse();
    Dates {
        size: (width, height, height + f64::from(scene.below())),
        tags,
        spots,
    }
}

/// `word` as the tag of `count` that share it.
fn tag_text(word: &str, count: usize) -> String {
    match count {
        0 | 1 => word.to_owned(),
        _ => format!("{word} +{}", count - 1),
    }
}

impl Dates {
    /// The texts at (`x`, `y`): those of the tag there, else of the nearest
    /// line within reach; none elsewhere, a shaded day being hovered by its
    /// tag alone.
    pub fn at(&self, x: f64, y: f64) -> Option<Vec<Rc<str>>> {
        let (_, height, _) = self.size;
        let texts = |of: &[(Spot, Vec<Rc<str>>)]| {
            let texts = of.iter().flat_map(|(_, texts)| texts.iter().cloned());
            texts.collect::<Vec<_>>()
        };
        let row = height - TAG_OVER - NAME..=height - TAG_OVER + OVER;
        if row.contains(&y) {
            let near = |(from, to): (f64, f64)| (from - BESIDE..=to + BESIDE).contains(&x);
            if let Some((_, _, of)) = self.tags.iter().find(|(_, across, _)| near(*across)) {
                return Some(texts(&self.spots[of.clone()]));
            }
        }
        let far = |spot: &Spot| match spot {
            Spot::Line(at) => Some((at - x).abs()).filter(|far| *far <= REACH),
            Spot::Day(..) => None,
        };
        let near = self.spots.iter().enumerate();
        let near = near.filter_map(|(at, (spot, _))| Some((at, far(spot)?)));
        let (at, _) = near.min_by(|left, right| left.1.total_cmp(&right.1))?;
        Some(texts(&self.spots[at..=at]))
    }
}

/// The colors what is dated is painted in.
pub(crate) struct DatesInk {
    pub line: Hsla,
    pub shade: Hsla,
    pub tag: Hsla,
    /// Behind a tag.
    pub ground: Hsla,
}

impl DatesInk {
    /// The colors in the theme now (tracked).
    fn themed() -> Self {
        let color = nsh_core::element::color;
        Self {
            line: color(theme::TEXT_MUTED.opacity(DATED).get()),
            shade: color(theme::TEXT.opacity(SHADE).get()),
            tag: color(theme::TEXT.get()),
            ground: color(theme::BACKGROUND.opacity(GROUND).get()),
        }
    }
}

/// `dates` painted in `ink`'s colors: the days shaded, the lines over them and
/// the tags over those.
pub(crate) fn paint_dates(dates: &Dates, ink: &DatesInk) -> Painter {
    let (_, height, bottom) = dates.size;
    let mut pen = Pen(Painter::new());
    pen.font(SMALL_FONT);
    pen.fill(ink.shade);
    pen.stroke(ink.line);
    pen.with(|painter| painter.line_dash(&[px(3.0), px(3.0)]));
    for (spot, _) in &dates.spots {
        match *spot {
            Spot::Day(from, to) => pen.rect(from, 0.0, to - from, bottom),
            Spot::Line(x) => pen.line(x, 0.0, x, bottom),
        }
    }
    let y = height - TAG_OVER;
    for (tag, (from, to), _) in &dates.tags {
        pen.fill(ink.ground);
        pen.rect(
            from - PAD,
            y + PAD - NAME + 1.0,
            to - from + 2.0 * PAD,
            NAME - 1.0,
        );
        pen.fill(ink.tag);
        pen.text(tag, *from, y);
    }
    pen.0
}

/// The canvas of what is dated, over the plot's area and its panes; none while
/// nothing is.
pub(crate) fn dates_layer(dates: Memo<Option<Dates>>) -> View {
    let marked = computed(move || {
        dates.with(|dates| dates.as_ref().is_some_and(|dates| !dates.spots.is_empty()))
    });
    plot::area().child(dynamic(move || {
        marked.get().then(|| {
            canvas(move || {
                dates.with(|dates| match dates {
                    Some(dates) => paint_dates(dates, &DatesInk::themed()),
                    None => Painter::new(),
                })
            })
            .absolute()
            .size_full()
            .test_id("chart-dates")
        })
    }))
}

/// What the date under the plot's pointer (`pointer`, in points from the
/// area's top left) says, over the tags and beside it.
pub(crate) fn dates_hover(dates: Memo<Option<Dates>>, pointer: Signal<Option<(f32, f32)>>) -> View {
    let hovered = computed(move || {
        let (x, y) = pointer.get()?;
        dates.with(|dates| {
            let dates = dates.as_ref()?;
            let texts = dates.at(f64::from(x), f64::from(y))?;
            let more = texts.len().saturating_sub(MOST_TEXTS);
            let mut said: Vec<String> = texts
                .iter()
                .take(MOST_TEXTS)
                .map(|text| text.to_string())
                .collect();
            if more > 0 {
                said.push(format!("{more} more"));
            }
            let (width, height, bottom) = dates.size;
            let up = (bottom - height + TAG_OVER + NAME) as f32 + TEXT_OVER;
            Some((said.join("\n\n"), x, width as f32, up))
        })
    });
    let of = move |read: fn(&(String, f32, f32, f32)) -> f32| {
        hovered.with(|hovered| hovered.as_ref().map_or(0.0, read))
    };
    // On the side with the more room.
    let right = move || of(|(_, x, width, _)| f32::from(u8::from(*x < width / 2.0))) > 0.0;
    let room = move || of(|(_, x, width, _)| x.max(width - x) - TEXT_BESIDE);
    plot::area().pointer_events(PointerEvents::None).child(
        view()
            .absolute()
            .bottom(move || px(of(|(_, _, _, up)| *up)))
            .left(move || {
                px(if right() {
                    of(|(_, x, ..)| x + TEXT_BESIDE)
                } else {
                    0.0
                })
            })
            .right(move || {
                px(if right() {
                    0.0
                } else {
                    of(|(_, x, width, _)| width - x + TEXT_BESIDE)
                })
            })
            .flex_row()
            .style_when(move || !right(), |s| s.justify_end())
            .style_when(move || hovered.with(Option::is_none), |s| s.hidden())
            .child(
                view()
                    .max_w(move || px(room().min(TEXT_WIDTH)))
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(theme::PANEL.opacity(0.92))
                    .text_color(theme::TEXT)
                    .text_size(px(11.0))
                    .test_id("chart-date-hover")
                    .child(text(move || {
                        hovered.with(|hovered| {
                            hovered
                                .as_ref()
                                .map_or_else(String::new, |(said, ..)| said.clone())
                        })
                    })),
            ),
    )
}
