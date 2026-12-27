//! The credit a widget gives the outside source of its data, where that
//! source asks to be named (DefiLlama): a cell at the far end of the
//! widget's strip that says the source and opens its page in the browser
//! ([`source_credit`]), and the strip it ends ([`credit_strip`], with what
//! the widget says in it before the credit: [`strip_cell`]).

use nsh_core::prelude::*;

use crate::{theme, ui};

/// The strip under a widget: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;

/// The strip under a widget that shows an outside source's data, with the
/// stack's line over it: `said` ([`strip_cell`]), then `credit`
/// ([`source_credit`]).
pub(crate) fn credit_strip(said: View, credit: View) -> View {
    foot_strip().child(said).child(credit)
}

/// The strip under a widget, with the stack's line over it, for the cells it
/// is given.
pub(crate) fn foot_strip() -> View {
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
}

/// What a strip says before its credit: `said` on one line, cut where it
/// has no room, in a cell that takes the room the credit leaves. Its
/// widget names it, and gives it a tooltip where it has more to say.
pub(crate) fn strip_cell(said: Text) -> View {
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .px(px(10.0))
        .child(said.flex_1().min_w(px(0.0)).truncate())
}

/// The credit cell of a strip: `name`, as high as the strip, with the
/// strip's line at its left. A press opens `page` (as it is when pressed)
/// outside the app; the page is the caller's to vouch for.
pub(crate) fn source_credit(name: &'static str, page: impl Fn() -> String + 'static) -> View {
    view()
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .px(px(10.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Link)
        .label(format!("Open {name}"))
        .tooltip(ui::hint(move || {
            format!("Data from {name}. Opens its page in the browser.")
        }))
        .hover(|s| s.bg(theme::PANEL).text_color(theme::TEXT))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || {
            // Whether it opened changes nothing here.
            drop(open_url(page()));
        })
        .child(text(name).number_of_lines(1))
}
