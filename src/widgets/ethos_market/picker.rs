//! The Ethos Market's picker: the panel its person's badge opens below
//! itself, flush blocks top to bottom:
//!
//! - the search field, which narrows the markets listed to the people it
//!   names (it asks for nothing: Ferris's one reply holds every market);
//! - what is to be said of the list, as a strip: that it is loading, that
//!   nobody matches, or why it failed;
//! - the markets, the most traded over the day first, a line each: the
//!   person's name, their handle and what trust in them costs. The one
//!   charted is in the accent color.
//!
//! A press on a line charts it (saved in the tab record), closes the panel
//! and empties the search.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{Choice, EthosMarketSession, Picking, choices_of},
    settings::EthosMarketSettings,
};
use crate::{
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::ethos::{self, Standing, price_text},
    },
};

/// What its test ids start with.
const ID: &str = "ethos-market-picker";
/// The panel's width: the widgets' settings panels'.
const PANEL_WIDTH: Points = px(340.0);
/// A line of the list, with the line under it.
const LINE: f32 = 28.0;
/// The lines that show before the list scrolls.
const LINES_SHOWN: f32 = 10.0;

/// The picker of `session`'s widget, below `anchor` (its badge).
pub(super) fn panel(
    session: &Rc<EthosMarketSession>,
    tab: &TabContext<EthosMarketSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let Picking { open, text } = session.picking;
    let (markets, listing, saved) = (session.markets, session.listing, tab.settings);
    let current = computed(move || saved.with(EthosMarketSettings::market));
    let pick: Rc<dyn Fn(u64)> = {
        let tab = tab.clone();
        Rc::new(move |market: u64| {
            open.set(false);
            text.set(String::new());
            tab.save(&saved.get_untracked().with_market(market));
        })
    };
    let choices = computed(move || {
        markets.with(|markets| {
            markets
                .as_ref()
                .map(|markets| text.with(|text| choices_of(&markets.0, text)))
        })
    });
    let field = ui::text_field(text)
        .auto_focus(true)
        .placeholder("Search Ethos markets…")
        .label("Search markets")
        .flex_none()
        .w_full();
    let said = ethos::said(ID, move || {
        match (listing.get(), choices.with(|c| c.as_ref().map(Vec::len))) {
            (Standing::Failed(error), _) => Some(format!("Could not load the markets: {error}")),
            (_, None) => Some("Loading markets…".to_owned()),
            (_, Some(0)) => Some("No market found.".to_owned()),
            (_, Some(_)) => None,
        }
    });
    let lines = dynamic(move || {
        let lines = choices
            .get()
            .unwrap_or_default()
            .into_iter()
            .map(|choice| line(choice, current, pick.clone()));
        view().w_full().flex_col().children(lines)
    });
    let body = view()
        .test_id(ID)
        .flex_col()
        .child(field)
        .child(said)
        .child(
            scroll()
                .w_full()
                .max_h(px(LINE * LINES_SHOWN))
                .border_t_1()
                .border_color(theme::BORDER)
                .child(lines),
        );
    ui::settings_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        "Market",
        move || open.set(false),
        body,
    )
}

/// One market of the list: its person's name, their handle, and what
/// trust in them costs; in the accent color while it is the one charted.
/// A press charts it.
fn line(choice: Choice, current: Memo<u64>, pick: Rc<dyn Fn(u64)>) -> View {
    let Choice {
        id,
        name,
        handle,
        trust,
    } = choice;
    let charted = move || current.get() == id;
    let row = view()
        .h(px(LINE))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .role(AccessibilityRole::Button)
        .label(format!("Chart {name}"))
        .accessibility_state(move || AccessibilityState {
            selected: charted(),
            ..Default::default()
        })
        .test_id(&format!("ethos-market-pick-{id}"))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(charted, |s| s.text_color(theme::ACCENT))
        .on_press(move || pick(id))
        .child(text(name).flex_1().min_w(px(0.0)).truncate());
    let row = if handle.is_empty() {
        row
    } else {
        row.child(
            text(handle)
                .flex_none()
                .number_of_lines(1)
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        )
    };
    match trust {
        Some(trust) => row.child(
            text(price_text(trust))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        ),
        None => row,
    }
}
