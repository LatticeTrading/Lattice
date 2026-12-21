//! The Fear & Greed Index's gauge: the latest reading on a dial, and the
//! readings it is compared to.
//!
//! - The dial is half a ring from 0 at its left to 100 at its right, cut
//!   into the index's five classes, each in its color ([`tint`]): the
//!   latest reading's class at full strength, the others faint, and a knob
//!   on the ring where the reading is. Inside it, the reading and what it
//!   is called, in its class's color.
//! - Beside or under it, a row each: the readings of a day, a week and a
//!   month before, each with its value and its class.
//!
//! It fits the room it is given ([`Fit`]): the dial over the rows where
//! that is tall enough, beside them otherwise, and the rows without their
//! classes' names where those would not fit (the value's color still says
//! the class, and the row's tooltip names it).

use std::f32::consts::PI;

use nsh_core::{LineHeight, canvas::LineCap, element::color, prelude::*};

use super::session::{self, Earlier, NO_READING};
use crate::{
    data::ferris::fear_greed::{Band, FearGreed, HIGHEST, LOWEST, Reading},
    theme, ui,
    widgets::common::{Shared, figures::NONE, request::Standing},
};

/// What its test ids start with.
const ID: &str = "fear-greed";
/// The room around the gauge, and between its dial and its rows.
const PADDING: f32 = 12.0;
const GAP: f32 = 12.0;
/// A row's height, and how many there are.
const ROW: f32 = 22.0;
const ROWS: f32 = Earlier::ALL.len() as f32;
/// The ring's width, the room it keeps from its canvas' edges (its knob
/// reaches past it), and the gap between two classes along it, in radians.
const RING: f32 = 10.0;
const EDGE: f32 = 9.0;
const SPLIT: f32 = 0.025;
/// The knob's radius, and its middle's.
const KNOB: f32 = 8.0;
const KNOB_MIDDLE: f32 = 5.0;
/// How strong the classes the reading is not in are drawn.
const FAINT: f32 = 0.3;
/// The dial's smallest and largest radius: under the smallest a class's
/// name does not fit inside it.
const LEAST_RADIUS: f32 = 60.0;
const MOST_RADIUS: f32 = 150.0;
/// The least height the dial goes over the rows at.
const STACKED_FROM: f32 = 210.0;
/// The narrowest rows that name their classes.
const NAMED_FROM: f32 = 176.0;

/// The theme's color for `band`.
pub(super) fn tint(band: Band) -> theme::Role {
    match band {
        Band::ExtremeFear => theme::SENTIMENT_EXTREME_FEAR,
        Band::Fear => theme::SENTIMENT_FEAR,
        Band::Neutral => theme::SENTIMENT_NEUTRAL,
        Band::Greed => theme::SENTIMENT_GREED,
        Band::ExtremeGreed => theme::SENTIMENT_EXTREME_GREED,
    }
}

/// Where `value` is on the dial: its angle, clockwise from the x axis as
/// a canvas counts them, from 0 at the left through the top to 100 at the
/// right.
pub(super) fn angle_of(value: f64) -> f32 {
    let along = ((value - LOWEST) / (HIGHEST - LOWEST)).clamp(0.0, 1.0);
    PI + along as f32 * PI
}

/// How the gauge fits a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fit {
    /// The dial is over the rows; beside them otherwise.
    pub stacked: bool,
    /// The dial's canvas: its width and height.
    pub dial: (f32, f32),
    /// Whether a row names its reading's class.
    pub named: bool,
}

impl Fit {
    /// How the gauge fits a box `width` by `height`.
    pub fn of(width: f32, height: f32) -> Self {
        let (inner_w, inner_h) = (
            (width - 2.0 * PADDING).max(0.0),
            (height - 2.0 * PADDING).max(0.0),
        );
        let canvas = |radius: f32| {
            let radius = radius.clamp(LEAST_RADIUS, MOST_RADIUS);
            (2.0 * (radius + EDGE), radius + 2.0 * EDGE)
        };
        if height >= STACKED_FROM {
            let by_height = inner_h - ROWS * ROW - GAP - 2.0 * EDGE;
            let by_width = inner_w / 2.0 - EDGE;
            Self {
                stacked: true,
                dial: canvas(by_height.min(by_width)),
                named: inner_w >= NAMED_FROM,
            }
        } else {
            let by_height = inner_h - 2.0 * EDGE;
            // The rows keep at least half of the width.
            let by_width = inner_w / 4.0 - EDGE;
            let dial = canvas(by_height.min(by_width));
            Self {
                stacked: false,
                dial,
                named: inner_w - dial.0 - GAP >= NAMED_FROM,
            }
        }
    }

    /// The dial's ring: its center in its canvas, and its radius.
    pub fn ring(&self) -> ((f32, f32), f32) {
        let (width, height) = self.dial;
        ((width / 2.0, height - EDGE), (height - 2.0 * EDGE).max(1.0))
    }
}

/// The colors a dial is painted in.
struct Inks {
    /// The classes', as [`Band::ALL`] lists them.
    bands: [Hsla; 5],
    /// The knob's, and what is around it.
    knob: Hsla,
    around: Hsla,
}

/// The dial of `fit` painted for `reading`: the ring, and the knob where
/// the reading is. Without a reading every class is faint and there is no
/// knob.
fn paint(fit: &Fit, reading: Option<Reading>, inks: &Inks) -> Painter {
    let ((x, y), radius) = fit.ring();
    let mut painter = Painter::new().line_width(RING).line_cap(LineCap::Butt);
    let lit = reading.map(|reading| reading.band());
    for (band, ink) in Band::ALL.into_iter().zip(inks.bands) {
        let (from, to) = band.span();
        // A gap between two classes, none at the ring's ends.
        let start = angle_of(from) + if from > LOWEST { SPLIT / 2.0 } else { 0.0 };
        let end = angle_of(to) - if to < HIGHEST { SPLIT / 2.0 } else { 0.0 };
        painter = painter
            .stroke_color(if lit == Some(band) {
                ink
            } else {
                ink.opacity(FAINT)
            })
            .begin_path()
            .arc(x, y, radius, Radians(start), Radians(end))
            .stroke();
    }
    if let Some(reading) = reading {
        let angle = angle_of(reading.value);
        let (at_x, at_y) = (x + radius * angle.cos(), y + radius * angle.sin());
        for (ink, radius) in [(inks.around, KNOB), (inks.knob, KNOB_MIDDLE)] {
            painter = painter
                .fill_color(ink)
                .begin_path()
                .arc(at_x, at_y, radius, Radians(0.0), Radians(2.0 * PI))
                .fill();
        }
    }
    painter
}

/// The gauge of `index`, which says how the index stands where it has no
/// reading. It fills the room it is given.
pub(super) fn gauge(index: Memo<Option<Shared<FearGreed>>>, standing: Memo<Standing>) -> View {
    let room = signal((0.0_f32, 0.0_f32));
    let fit = computed(move || {
        let (width, height) = room.get();
        Fit::of(width, height)
    });
    let stacked = computed(move || fit.with(|fit| fit.stacked));
    let named = computed(move || fit.with(|fit| fit.named));
    let rows = view()
        .test_id(&format!("{ID}-earlier"))
        .min_w(px(0.0))
        .flex_col()
        .justify_center()
        .style_when(move || stacked.get(), |s| s.w_full().flex_none())
        .style_when(move || !stacked.get(), |s| s.flex_1())
        .children(Earlier::ALL.map(|earlier| row(index, earlier, named)));
    view()
        .test_id(&format!("{ID}-gauge"))
        .size_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(GAP))
        .px(px(PADDING))
        .py(px(PADDING))
        .style_when(move || stacked.get(), |s| s.flex_col())
        .style_when(move || !stacked.get(), |s| s.flex_row())
        .on_layout(move |bounds: &Bounds<Points>| {
            let measured = (bounds.size.width.0, bounds.size.height.0);
            if room.get_untracked() != measured {
                room.set(measured);
            }
        })
        .child(dial(index, standing, fit))
        .child(rows)
}

/// The dial, with the reading and what it is called inside it.
fn dial(index: Memo<Option<Shared<FearGreed>>>, standing: Memo<Standing>, fit: Memo<Fit>) -> View {
    let reading = computed(move || index.with(|index| index.as_ref()?.0.current));
    let band = computed(move || reading.get().map(|reading| reading.band()));
    let ink = move || match band.get() {
        Some(band) => tint(band).get(),
        None => theme::TEXT_MUTED.get(),
    };
    // What the dial is to assistive tech: its reading in words.
    let said = move || match reading.get() {
        Some(current) => format!(
            "Fear & Greed Index: {} of 100, {}",
            session::value_text(current.value),
            current.band().label()
        ),
        None => format!(
            "Fear & Greed Index: {}",
            standing.get().said(false, NO_READING)
        ),
    };
    let ring = canvas(move || {
        let inks = Inks {
            bands: Band::ALL.map(|band| color(tint(band).get())),
            knob: color(theme::TEXT.get()),
            around: color(theme::BACKGROUND.get()),
        };
        fit.with(|fit| paint(fit, reading.get(), &inks))
    })
    .absolute()
    .size_full();
    // The reading's size follows the dial's.
    let size = move || fit.with(|fit| (fit.ring().1 * 0.42).clamp(22.0, 40.0));
    let inside = view()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(EDGE - 5.0))
        .flex_col()
        .items_center()
        .child(
            view().test_id(&format!("{ID}-value")).child(
                text(move || {
                    reading.get().map_or_else(
                        || NONE.to_owned(),
                        |reading| session::value_text(reading.value),
                    )
                })
                .number_of_lines(1)
                .tabular_nums()
                .select_text()
                .text_size(move || px(size()))
                .line_height(LineHeight::Multiple(1.1))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink),
            ),
        )
        .child(
            view().test_id(&format!("{ID}-class")).child(
                text(move || match band.get() {
                    Some(band) => band.label().to_owned(),
                    None => standing.get().said(false, NO_READING).to_owned(),
                })
                .number_of_lines(1)
                .select_text()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink),
            ),
        );
    view()
        .test_id(&format!("{ID}-dial"))
        .relative()
        .flex_none()
        .w(move || px(fit.with(|fit| fit.dial.0)))
        .h(move || px(fit.with(|fit| fit.dial.1)))
        .role(AccessibilityRole::Image)
        .label(said)
        .child(ring)
        .child(inside)
}

/// One earlier reading: its name, then what its value is called (where
/// that fits) and its value, in its class's color.
fn row(index: Memo<Option<Shared<FearGreed>>>, earlier: Earlier, named: Memo<bool>) -> View {
    let reading = computed(move || index.with(|index| earlier.of(&index.as_ref()?.0)));
    let band = computed(move || reading.get().map(|reading| reading.band()));
    let ink = move || match band.get() {
        Some(band) => tint(band).get(),
        None => theme::TEXT_FAINT.get(),
    };
    let detail = move || match reading.get() {
        Some(reading) => format!(
            "{}: {} of 100, {} ({} UTC)",
            earlier.label(),
            session::value_text(reading.value),
            reading.band().label(),
            session::day_of(&reading)
        ),
        None => format!("{}: the index's history does not reach.", earlier.label()),
    };
    view()
        .test_id(&format!("{ID}-{}", earlier.id()))
        .h(px(ROW))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_size(px(11.0))
        .tooltip(ui::hint(detail))
        .child(
            text(earlier.label())
                .flex_none()
                .number_of_lines(1)
                .text_color(theme::TEXT_MUTED),
        )
        .child(
            text(move || band.get().map_or("", Band::label).to_owned())
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_right()
                .text_color(ink)
                .style_when(move || !named.get(), |s| s.invisible()),
        )
        .child(
            text(move || {
                reading.get().map_or_else(
                    || NONE.to_owned(),
                    |reading| session::value_text(reading.value),
                )
            })
            .flex_none()
            .min_w(px(22.0))
            .number_of_lines(1)
            .tabular_nums()
            .select_text()
            .text_right()
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink),
        )
}
