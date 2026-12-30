//! Shared Lattice controls: text fields, flat buttons, tooltips, settings
//! rows ([`form`]), movable floating panels ([`panel`]), the panel
//! that asks one thing ([`modal`]), the link button
//! ([`link`]) and engine-driven list scrolling ([`RowScroll`]).
//!
//! NSH's `input` is a complete text field on every host (on Windows the
//! system's RichEdit text box, on the web an `<input>`), so typing, caret
//! movement, selection, undo, clipboard shortcuts, and IME composition need no
//! workarounds. A controlled `value` is safe while typing fast: the host drops
//! values based on an older edit. What these helpers add is Lattice's look and
//! one consistent way to bind a field to a signal, so the Layout Manager, the
//! symbol search, and future widgets all behave the same way.

mod form;
mod link;
mod modal;
mod panel;
mod row_scroll;

pub use form::{
    check_box, check_mark, check_row, compact_dropdown, dropdown, icon_check_row, label_column_row,
    label_column_text, label_edge_list_row, label_edge_row, select_from, sized_label_column_row,
};
pub use link::link_button;
pub use modal::modal;
pub use panel::{
    Side, centered_panel, floating_panel, modal_panel, recentered_panel, settings_panel,
};
pub use row_scroll::RowScroll;

use nsh_core::{
    PropertyValue, StyleKey,
    element::{Input, Style, input},
    prelude::*,
};

use crate::theme;

/// The default height of a single-line field or a panel row.
pub const ROW_HEIGHT: Points = px(36.0);

/// Text in the middle of its box's height (a text is drawn from the top
/// otherwise), for an `inline_style`.
pub fn middle() -> Style {
    Style::default().with(
        StyleKey::TextAlignVertical,
        PropertyValue::AlignVertical(Some(Percentage(0.5))),
    )
}

/// A single-line text field bound to `value`.
///
/// The field is controlled: every edit writes `value`, and writing `value`
/// from code (clearing it, filling a generated key) updates the field.
/// Chain `placeholder`, `label`, `on_submit`, or more `on_change` listeners
/// onto the returned `Input` as needed.
pub fn text_field(value: Signal<String>) -> Input {
    input()
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .h(ROW_HEIGHT)
        .min_w(px(0.0))
        .px(px(10.0))
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .bg(theme::BACKGROUND)
        .placeholder_color(theme::TEXT_FAINT)
        .caret_color(theme::ACCENT)
        // Since NSH 0.10 every platform draws a translucent selection color
        // as written, over what is behind the field, and an opaque one at
        // 30%: the tint is given with its alpha rather than laid over the
        // field's background up front, as Windows' text box needed before.
        .selection_color(|| nsh_core::element::color(theme::ACCENT.opacity(0.35).get()))
        .auto_correct(false)
        .auto_capitalize(AutoCapitalize::None)
}

/// A tooltip's box: `content` in small text on a panel (an element's
/// `.tooltip(..)`).
pub fn hint(content: impl Fn() -> String + 'static) -> View {
    view()
        .max_w(px(420.0))
        .px(px(6.0))
        .py(px(4.0))
        .bg(theme::PANEL)
        .border_1()
        .border_color(theme::BORDER)
        // Whatever it hangs from (a figure is set to the right).
        .text_left()
        .text_size(px(10.0))
        .text_color(theme::TEXT)
        .child(text(content))
}

/// The fill of a block that shows progress, under what the block says: a
/// tint of the accent up to `fraction` of its width, none while that is not
/// known. The block is `relative`, and this its first child.
pub fn progress_fill(fraction: impl Fn() -> Option<f32> + 'static) -> View {
    view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left(px(0.0))
        .w(move || relative(fraction().unwrap_or(0.0).clamp(0.0, 1.0)))
        .bg(theme::ACCENT.opacity(0.10))
}

/// The fill of the row the keyboard is on (which the pointer moves too), in
/// a list a key picks from: it stands out from a panel in every theme.
pub const KEYED: theme::Role = theme::ACCENT.opacity(0.14);

/// The fill of the half of a title or a tab that a dragged one would go to.
pub const DROP: theme::Role = theme::ACCENT.opacity(0.3);

/// How a [`button`] reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Primary text: ordinary actions.
    Normal,
    /// Accent text: the action a row is there for.
    Accent,
    /// Muted text that turns red on hover: a destructive row action.
    Quiet,
    /// Red text: confirming something destructive.
    Danger,
}

/// A flat, borderless text button that fills its row's height, with hover,
/// press, focus, and disabled states.
pub fn button(label: impl Into<String>, tone: Tone) -> View {
    let color = match tone {
        Tone::Normal => theme::TEXT,
        Tone::Accent => theme::ACCENT,
        Tone::Quiet => theme::TEXT_MUTED,
        Tone::Danger => theme::DANGER,
    };
    view()
        .h_full()
        .flex()
        .items_center()
        .px(px(10.0))
        .text_size(px(11.0))
        .text_color(color)
        .role(AccessibilityRole::Button)
        .hover(move |style| {
            let style = style.bg(theme::SURFACE);
            if tone == Tone::Quiet {
                style.text_color(theme::DANGER)
            } else {
                style
            }
        })
        .active(|style| style.bg(theme::BORDER))
        .disabled_style(|style| style.opacity(0.5))
        .child(text(label.into()))
}
