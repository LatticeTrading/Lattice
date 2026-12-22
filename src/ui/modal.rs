//! A panel in the middle of the window that asks one thing.

use nsh_base::dialog;
use nsh_core::prelude::*;

use crate::theme;

/// What the panel leaves of a narrow window around it.
const INSET: Points = px(16.0);

/// `body` in a panel in the middle of the window, `width` wide where there
/// is room, over the dimmed app. Escape and a press outside it call
/// `on_cancel`; leaving it out of the view is the caller's job.
///
/// Layout keeps it in the middle, whatever the window's size and `body`'s
/// become: it may open before the window has its size, as what a check at
/// launch finds does. A [`modal_panel`](super::modal_panel) is placed once,
/// when it opens, because it can be dragged.
pub fn modal(
    label: &'static str,
    width: Points,
    on_cancel: impl Fn() + Clone + 'static,
    body: impl IntoElement,
) -> impl IntoElement {
    let backdrop = view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .bg(theme::BACKDROP)
        .role(AccessibilityRole::Button)
        .label("Close")
        .on_press({
            let on_cancel = on_cancel.clone();
            move || on_cancel()
        });
    let panel = view()
        .w_full()
        .max_w(width)
        .flex_col()
        .bg(theme::PANEL)
        .border_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .font_family("IBM Plex Mono")
        .child(body);
    dialog()
        .animation(ModalAnimation::Fade)
        .label(label)
        .on_cancel(on_cancel)
        .child(
            view()
                .size_full()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(INSET)
                .child(backdrop)
                .child(panel),
        )
}
