//! What a press acts on in a list: the row or the cell it went down on,
//! whatever shows in its place by the release ([`aimed`]), as a button while
//! there is something to act on ([`pressable`]), which for a row of a market
//! is mostly to send that market to the widget's link color ([`sends`]).

use std::{cell::RefCell, ops::Deref, rc::Rc};

use nsh_core::prelude::*;

use crate::{
    data::ferris::MarketSelection,
    theme::{self, Role},
    widgets::{TabContext, host::KindSettings},
};

/// `cell`, a press on which hears what `now` gave when it went down. A list
/// binds its views to other rows as it scrolls and as its rows change, so
/// what is there by the release may be another one.
pub(crate) fn aimed<T: 'static>(
    cell: View,
    now: impl Fn() -> T + 'static,
    press: impl Fn(T) + 'static,
) -> View {
    let now = Rc::new(now);
    let aim = Rc::new(RefCell::new(None::<T>));
    let (down, aimed) = (now.clone(), aim.clone());
    cell.on_press_down(move |_: &PressEvent| {
        *aimed.borrow_mut() = Some(untracked(|| down()));
    })
    .on_press(move || {
        // An assistive technology presses without a pointer going down.
        let aimed = aim.borrow_mut().take();
        press(aimed.unwrap_or_else(|| untracked(|| now())));
    })
}

/// What a cell lies on, which says how it lights up under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ground {
    /// A table's rows.
    Rows,
    /// A widget's bar, strip or titles.
    Bar,
}

/// `cell` as a button on `ground` while `now` gives something for a press to
/// act on (tracked), which `press` then hears ([`aimed`]). While it gives
/// nothing, the cell is plain text: no button, no stop of the keyboard, and
/// it does not change under the pointer.
pub(crate) fn pressable<T: 'static>(
    cell: View,
    ground: Ground,
    now: impl Fn() -> Option<T> + 'static,
    press: impl Fn(T) + 'static,
) -> View {
    let now = Rc::new(now);
    let offered = {
        let now = now.clone();
        computed(move || now().is_some())
    };
    let on = move || offered.get();
    let cell = cell
        .role(move || {
            if on() {
                AccessibilityRole::Button
            } else {
                AccessibilityRole::Text
            }
        })
        .focusable(on)
        .hover(move |s| {
            s.style_when(on, |s| match ground {
                Ground::Rows => s.bg(theme::ACCENT.opacity(0.06)),
                Ground::Bar => s.bg(theme::PANEL),
            })
        })
        .active(move |s| s.style_when(on, |s| s.bg(PRESSED)));
    aimed(
        cell,
        move || now(),
        move |aimed| {
            if let Some(aimed) = aimed {
                press(aimed);
            }
        },
    )
}

const PRESSED: Role = theme::BORDER;

/// `cell` as a button on `ground` that sends the market `market` gives
/// (tracked) to `tab`'s link color; plain text while the tab has no color,
/// or there is no market Lattice knows to send.
pub(crate) fn sends<S, M>(
    cell: View,
    ground: Ground,
    tab: &TabContext<S>,
    market: impl Fn() -> Option<M> + 'static,
) -> View
where
    S: KindSettings,
    M: Deref<Target = MarketSelection> + 'static,
{
    let (link, tab) = (tab.clone(), tab.clone());
    pressable(
        cell,
        ground,
        move || link.link_color().and_then(|_| market()),
        move |market: M| tab.link_market(&market),
    )
}
