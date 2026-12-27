//! Figures a widget shows as a grid of cells ([`stat_grid`]), each under
//! its title ([`stat`]), and the small capitals such a title is in
//! ([`heading`]).

use nsh_core::prelude::*;

use crate::{theme, ui};

/// A figure's cell in a grid of them: 44 and its line.
pub(crate) const CELL_HEIGHT: f32 = 45.0;

/// A title in the widgets' small capitals.
pub(crate) fn heading(name: impl IntoReactive<SharedString>) -> Text {
    text(name)
        .min_w(px(0.0))
        .truncate()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .uppercase()
        .text_color(theme::TEXT_FAINT)
}

/// A figure's cell in a grid of them ([`stat_grid`]): its title with
/// `note` at the far edge, which cuts the title where both have no room,
/// over what it reads in `color`; `hint` is its
/// tooltip. Its test id is `id`, its figure's `<id>-value`.
pub(crate) fn stat(
    id: &str,
    title: &'static str,
    note: impl Fn() -> String + 'static,
    read: impl Fn() -> String + Clone + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
    hint: impl Fn() -> String + 'static,
) -> View {
    let head = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(heading(title).flex_1())
        .child(
            text(note)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        );
    let spoken = read.clone();
    view()
        .test_id(id)
        .overflow_hidden()
        .flex_col()
        .justify_center()
        .gap(px(3.0))
        .px(px(10.0))
        .role(AccessibilityRole::Text)
        .label(move || format!("{title}: {}", spoken()))
        .tooltip(ui::hint(hint))
        .child(head)
        .child(
            view()
                .test_id(&format!("{id}-value"))
                .min_w(px(0.0))
                .flex_row()
                .child(
                    text(read)
                        .min_w(px(0.0))
                        .truncate()
                        .tabular_nums()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color),
                ),
        )
}

/// A grid of cells `columns` across, each [`CELL_HEIGHT`] high with a
/// line over it and, unless it ends its row, one at its right; the last
/// row is filled out with empty ones so those lines run whole. Made again
/// when `columns` changes (`cells` makes them). Its test id is `id`.
pub(crate) fn stat_grid(
    id: String,
    columns: Memo<usize>,
    cells: impl Fn() -> Vec<View> + 'static,
) -> AnyElement {
    dynamic(move || {
        let mut cells = cells();
        let columns = columns.get().clamp(1, cells.len().max(1));
        let whole = cells.len().div_ceil(columns) * columns;
        cells.resize_with(whole, view);
        let cells: Vec<View> = cells
            .into_iter()
            .enumerate()
            .map(|(at, cell)| {
                let cell = cell
                    .h(px(CELL_HEIGHT))
                    .min_w(px(0.0))
                    .border_t_1()
                    .border_color(theme::BORDER);
                if (at + 1) % columns == 0 {
                    cell
                } else {
                    cell.border_r_1()
                }
            })
            .collect();
        view()
            .test_id(&id)
            .w_full()
            .flex_none()
            .grid()
            .grid_cols(columns as u16)
            .children(cells)
    })
}
