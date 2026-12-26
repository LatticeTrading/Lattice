//! What a book widget's overlay hands its view ([`Drawn`]): the canvas's
//! drawing, the lines that go under it and the exchange logos that go over
//! it. A canvas draws no SVG, so the tiny logos beside its line labels are
//! views, put where the overlay says ([`logos`]). And what a plot says
//! while it has no book ([`status`]).
//!
//! What follows the pointer (its line, its box) is not on the overlay's
//! canvas, which is as big as the widget and drawn again whole whenever
//! anything on it changes: it is on canvases of its own, no bigger than
//! what they show ([`Patch`]), so a move draws only those. The pointer's
//! line goes over the plot's own lines and under its text, so those lines
//! are patches too ([`lines`]), under the pointer's.
//!
//! In a browser it is the moving that costs: whatever moves over the page,
//! a plain line too and by its place or a transform, has Chrome work out
//! its layers again every frame, 4 to 10 times what drawing on a canvas
//! that stays does. There the pointer's canvases cover the plot and stay
//! ([`PLOT_WIDE`], [`following`]).

use nsh_core::{
    canvas::{CanvasTextBaseline, Drawing},
    prelude::*,
};

use crate::{
    exchanges, theme,
    widgets::common::{FONT, Pen, Shared},
};

/// What a plot says in its middle while no book has arrived.
pub(crate) const WAITING: &str = "Waiting for order book...";
pub(crate) const UNAVAILABLE: &str = "Live data is unavailable for this market.";

/// An exchange's logo beside a line label: where the view puts it, in
/// points from the canvas's top left.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Logo {
    pub exchange: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

/// One overlay: the canvas's drawing, the lines under it, the first the
/// lowest, and the logos that go over it.
pub(crate) struct Drawn {
    pub painter: Painter,
    pub lines: Vec<Patch>,
    pub logos: Vec<Logo>,
}

/// What a patch's edges are whole multiples of, in points from the plot's
/// top left. A display scaled by quarters (125%, 150%) has whole pixels
/// only every four points: there, a patch starting anywhere else would be
/// drawn between pixels, and its text blurred.
const PATCH_STEP: f64 = 4.0;

/// Whether what follows the pointer is on canvases that cover the plot and
/// stay where they are, instead of ones no bigger than it that move.
pub(crate) const PLOT_WIDE: bool = cfg!(target_arch = "wasm32");

/// A part of a plot drawn on a canvas of its own, no bigger than it: where
/// that is, in points from the plot's top left, and the drawing, from the
/// patch's own.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Patch {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub drawing: Drawing,
}

impl Patch {
    /// What `paint` draws in `area` (left, top, right and bottom), in the
    /// plot's own points, with an overlay's pen ([`overlay_pen`]).
    pub fn new(area: [f64; 4], paint: impl FnOnce(&mut Pen)) -> Self {
        Self::drawn(area, false, paint)
    }

    /// [`Self::new`] for what follows the pointer: what [`following`] shows.
    pub fn following(area: [f64; 4], paint: impl FnOnce(&mut Pen)) -> Self {
        Self::drawn(area, PLOT_WIDE, paint)
    }

    /// The patch, its drawing from the plot's top left when it is for a
    /// canvas as wide as the plot, and from its own when it is not.
    fn drawn(
        [left, top, right, bottom]: [f64; 4],
        plot_wide: bool,
        paint: impl FnOnce(&mut Pen),
    ) -> Self {
        let before = |edge: f64| (edge / PATCH_STEP).floor() * PATCH_STEP;
        let after = |edge: f64| (edge / PATCH_STEP).ceil() * PATCH_STEP;
        let (x, y) = (before(left), before(top));
        let mut pen = overlay_pen();
        if !plot_wide {
            pen.with(|painter| painter.translate(-x as f32, -y as f32));
        }
        paint(&mut pen);
        Self {
            left: x,
            top: y,
            width: after(right) - x,
            height: after(bottom) - y,
            drawing: pen.0.finish(),
        }
    }
}

/// A pen as an overlay writes with it: the rows' font, about the middle of
/// a line.
pub(crate) fn overlay_pen() -> Pen {
    let mut pen = Pen(Painter::new());
    pen.font(FONT);
    pen.with(|painter| painter.text_baseline(CanvasTextBaseline::Middle));
    pen
}

/// The canvas of `shown`, where it says; nothing while there is none. It
/// is drawn again only when what is on it changes, not when it moves.
pub(crate) fn patch(shown: Memo<Option<Patch>>) -> CanvasView {
    let drawing = drawing(shown);
    let edge = move |read: fn(&Patch) -> f64| {
        move || px(shown.with(|patch| patch.as_ref().map_or(0.0, read)) as f32)
    };
    canvas(move || Painter::from(drawing.get()))
        .absolute()
        .left(edge(|patch| patch.left))
        .top(edge(|patch| patch.top))
        .w(edge(|patch| patch.width))
        .h(edge(|patch| patch.height))
}

/// The canvas of what follows the pointer ([`Patch::following`]).
pub(crate) fn following(shown: Memo<Option<Patch>>) -> CanvasView {
    if !PLOT_WIDE {
        return patch(shown);
    }
    let drawing = drawing(shown);
    // None of the plot's size is kept while there is nothing to show.
    let side = move || {
        relative(if shown.with(Option::is_some) {
            1.0
        } else {
            0.0
        })
    };
    canvas(move || Painter::from(drawing.get()))
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .w(side)
        .h(side)
}

/// What is drawn on `shown`'s canvas.
fn drawing(shown: Memo<Option<Patch>>) -> Memo<Drawing> {
    computed(move || {
        shown.with(|patch| {
            let patch = patch.as_ref();
            patch.map_or_else(Drawing::default, |patch| patch.drawing.clone())
        })
    })
}

/// The plot's own lines, where an overlay placed them.
pub(crate) fn lines(drawn: Memo<Shared<Drawn>>) -> impl IntoElement {
    let count = computed(move || drawn.with(|drawn| drawn.0.lines.len()));
    each(
        move || (0..count.get()).collect::<Vec<_>>(),
        |line: &usize| *line,
        move |line, _| {
            let at = line.get_untracked();
            patch(computed(move || {
                drawn.with(|drawn| drawn.0.lines.get(at).cloned())
            }))
        },
    )
}

/// What a plot says in its middle, from whether each of its books has
/// arrived (`loaded`) and whether its topic was refused (`failed`):
/// nothing once one has arrived.
pub(crate) fn status(loaded: &[bool], failed: &[bool]) -> &'static str {
    if loaded.iter().any(|loaded| *loaded) {
        ""
    } else if failed.iter().any(|failed| *failed) {
        UNAVAILABLE
    } else {
        WAITING
    }
}

/// The exchange logos beside an overlay's line labels, where it placed
/// them: `most` views over the canvas, each hidden while the overlay has
/// no logo for it.
pub(crate) fn logos(most: usize, drawn: Memo<Shared<Drawn>>) -> impl Iterator<Item = View> {
    (0..most).map(move |slot| {
        let logo = computed(move || drawn.with(|drawn| drawn.0.logos.get(slot).cloned()));
        let source = computed(move || logo.with(|logo| exchanges::logo(&logo.as_ref()?.exchange)));
        let of = move |read: fn(&Logo) -> f32| logo.with(|logo| logo.as_ref().map_or(0.0, read));
        view()
            .absolute()
            .left(move || px(of(|logo| logo.x)))
            .top(move || px(of(|logo| logo.y)))
            .size(move || px(of(|logo| logo.size)))
            .text_color(theme::TEXT_MUTED)
            .style_when(move || source.with(Option::is_none), |s| s.hidden())
            .child(svg(move || source.get().unwrap_or_else(exchanges::blank_logo)).size_full())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::common::books::testing::Record;

    #[test]
    fn a_patch_holds_its_area_from_a_whole_step() {
        let patch = Patch::new([10.5, 3.0, 21.0, 8.25], |pen| pen.text("here", 11.0, 5.0));
        // Whole steps around the area, and no more.
        assert_eq!((patch.left, patch.top), (8.0, 0.0));
        assert_eq!((patch.width, patch.height), (16.0, 12.0));
        // What is drawn is where the plot has it.
        let record = Record::of(&patch.drawing);
        let here = record.find("here");
        assert_eq!((here.x, here.y), (11.0, 5.0));
        assert_eq!(here.origin, (-8.0, 0.0));
        // Moved by whole steps, it is the same drawing in another place.
        let moved = Patch::new([14.5, 7.0, 25.0, 12.25], |pen| pen.text("here", 15.0, 9.0));
        assert_eq!((moved.left, moved.top), (12.0, 4.0));
        assert_eq!((moved.width, moved.height), (patch.width, patch.height));
    }

    #[test]
    fn a_plot_wide_canvas_has_the_patch_where_the_plot_does() {
        let area = [10.5, 3.0, 21.0, 8.25];
        let small = Patch::drawn(area, false, |pen| pen.text("here", 11.0, 5.0));
        let wide = Patch::drawn(area, true, |pen| pen.text("here", 11.0, 5.0));
        // The same place either way, which the depth chart's band goes by.
        assert_eq!((wide.left, wide.top), (small.left, small.top));
        assert_eq!((wide.width, wide.height), (small.width, small.height));
        // The canvas starts at the plot's corner, so nothing is shifted.
        let record = Record::of(&wide.drawing);
        let here = record.find("here");
        assert_eq!((here.x, here.y, here.origin), (11.0, 5.0, (0.0, 0.0)));
    }
}
