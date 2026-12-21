//! A widget's plot as a block of its view ([`plot_block`]): the shared
//! plot with the widget's badges in its top left corner, its figures a
//! line each under them ([`figure`], [`LINE`]), and under those what it
//! draws of its own across the plot's area.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{AREA_ORIGIN, HEADER_ORIGIN, Plot, PlotLook, UNDER_HEADER, plot_view};
use crate::theme;

/// How far apart a plot's badges are.
const GAP: f32 = 6.0;
/// A figure's line under a plot's header, and its text's size.
pub(crate) const LINE: f32 = 15.0;
const FIGURE_SIZE: f32 = 11.0;

/// One figure under a plot's header: its name in faint text, then what it
/// reads in `color`.
pub(crate) fn figure(
    name: impl IntoReactive<SharedString>,
    read: impl Fn() -> String + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
) -> View {
    view()
        .h(px(LINE))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            text(name)
                .flex_none()
                .number_of_lines(1)
                .text_color(theme::TEXT_FAINT),
        )
        .child(
            text(read)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color),
        )
}

/// A widget's plot: the shared one ([`plot_view`]) as `look` says, with
/// `layers` over it (what the widget draws across the plot's area: bands,
/// level lines), `figures` a line each under its header and, laid over its
/// view (after it, so over its surfaces: a press on a badge is its own),
/// `badges` in its top left corner. The header's test id is `<id>-header`.
pub(crate) fn plot_block(
    plot: &Rc<Plot>,
    look: PlotLook,
    layers: Vec<View>,
    badges: Vec<View>,
    figures: Vec<View>,
) -> View {
    let id = look.id;
    let (under_left, under_top) = UNDER_HEADER;
    let over = view().absolute().size_full().children(layers).child(
        view()
            .absolute()
            .left(px(under_left))
            .top(px(under_top))
            .flex_col()
            .text_size(px(FIGURE_SIZE))
            .children(figures),
    );
    // The header stays inside the plot's area in a pane too narrow for it.
    let size = plot.size;
    let (area_left, _) = AREA_ORIGIN;
    let (left, top) = HEADER_ORIGIN;
    let header = view()
        .test_id(&format!("{id}-header"))
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - area_left)).max(0.0)))
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .overflow_hidden()
        .children(badges);
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(plot, look, over))
        .child(header)
}
