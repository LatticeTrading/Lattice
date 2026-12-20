//! The Ethos Score's picker: the panel its person's badge opens below
//! itself, flush blocks top to bottom:
//!
//! - the search field, which asks Ethos's people (through Ferris) once
//!   typing has stopped ([`Search`]), from two characters on;
//! - what is to be said of the search, as a strip: that it is asking, that
//!   it needs more to go by, that it found nobody, or why it failed;
//! - the people found, a line each: their name, their handle and their
//!   score. Before anything is typed the lines are the people Ethos has a
//!   market on. The one charted is in the accent color.
//!
//! A press on a line charts them (saved in the tab record), closes the
//! panel and empties the search.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{Choice, EthosScoreSession, Found, Search},
    settings::EthosScoreSettings,
};
use crate::{
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::ethos::{self, score_text},
    },
};

/// What its test ids start with.
const ID: &str = "ethos-score-picker";
/// The panel's width: the widgets' settings panels'.
const PANEL_WIDTH: Points = px(340.0);
/// A line of the list, with the line under it.
const LINE: f32 = 28.0;
/// The lines that show before the list scrolls.
const LINES_SHOWN: f32 = 10.0;

/// The picker of `session`'s widget, below `anchor` (its badge).
pub(super) fn panel(
    session: &Rc<EthosScoreSession>,
    tab: &TabContext<EthosScoreSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let Search { open, text, found } = session.search;
    let saved = tab.settings;
    let current = computed(move || saved.with(|settings| settings.user().to_owned()));
    let pick: Rc<dyn Fn(&str)> = {
        let tab = tab.clone();
        Rc::new(move |userkey: &str| {
            open.set(false);
            text.set(String::new());
            tab.save(&saved.get_untracked().with_user(userkey));
        })
    };
    let field = ui::text_field(text)
        .auto_focus(true)
        .placeholder("Search Ethos people…")
        .label("Search people")
        .flex_none()
        .w_full();
    let said = ethos::said(ID, move || match found.get() {
        Found::Waiting => Some("Loading…".to_owned()),
        Found::Short => Some("Type two characters or more.".to_owned()),
        Found::Searching => Some("Searching…".to_owned()),
        Found::Failed(error) => Some(format!("Could not search: {error}")),
        Found::Listed(choices) if choices.is_empty() => Some("Nobody found.".to_owned()),
        Found::Markets(_) | Found::Listed(_) => None,
    });
    let lines = dynamic(move || {
        let choices = match found.get() {
            Found::Markets(choices) | Found::Listed(choices) => choices,
            Found::Waiting | Found::Short | Found::Searching | Found::Failed(_) => Vec::new(),
        };
        let lines = choices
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
        "Person",
        move || open.set(false),
        body,
    )
}

/// One person of the list: their name, their handle and their score; in
/// the accent color while they are the one charted. A press charts them.
fn line(choice: Choice, current: Memo<String>, pick: Rc<dyn Fn(&str)>) -> View {
    let Choice {
        userkey,
        name,
        handle,
        score,
    } = choice;
    let charted = {
        let userkey = userkey.clone();
        move || current.with(|current| *current == userkey)
    };
    let selected = charted.clone();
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
            selected: selected(),
            ..Default::default()
        })
        .test_id(&format!("ethos-score-pick-{userkey}"))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(charted, |s| s.text_color(theme::ACCENT))
        .on_press(move || pick(&userkey))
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
    match score {
        Some(score) => row.child(
            text(score_text(score))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        ),
        None => row,
    }
}
