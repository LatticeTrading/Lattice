//! The Open Interest Tracker's settings panel, below the pane's gear for
//! the active tab; every change is saved in the tab record at once.
//!
//! "View" first: the table or the quadrant. Then the rows of the one picked:
//! the table's are a row per switch (a group of its columns), its name on the
//! left and its checkbox on the right; the quadrant's, "Exchange" (one, or
//! all) and "Least OI". Last, for both, "Positioning Window": the window the
//! positioning is read over. The markets are not here: the table adds,
//! changes and removes them, and the pane header's link button picks the
//! link color.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::Tracker,
    settings::{LEAST, OpenInterestSettings, Shown, Toggle, VIEW, Window},
};
use crate::{
    exchanges,
    ui::{self, Side},
    widgets::{TabContext, common::choice::choice_row},
};

/// The width of a widget's settings panel.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tracker: &Tracker, tab: TabContext<OpenInterestSettings>) -> Overlay {
    let (saved, exchanges) = (tab.settings, tracker.exchanges);
    let view_picked = computed(move || saved.with(OpenInterestSettings::view));
    let rows = {
        let tab = tab.clone();
        dynamic(move || {
            let rows = view().flex_col();
            match view_picked.get() {
                Shown::Table => {
                    let toggles = Toggle::ALL.into_iter();
                    rows.children(toggles.map(|toggle| toggle_row(tab.clone(), toggle)))
                }
                Shown::Quadrant => rows
                    .child(exchange_row(tab.clone(), exchanges))
                    .child(choice_row(&tab, &LEAST)),
            }
        })
    };
    let body = view()
        .test_id("open-interest-settings")
        .flex_col()
        .py(px(4.0))
        .child(choice_row(&tab, &VIEW))
        .child(rows)
        .child(tag_window(tab.clone()));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Open Interest Tracker settings",
        close,
        body,
    )
}

/// One switch: its name and its checkbox.
fn toggle_row(tab: TabContext<OpenInterestSettings>, toggle: Toggle) -> View {
    let saved = tab.settings;
    let check = ui::check_box(
        toggle.label(),
        move || saved.with(|settings| settings.shows(toggle)),
        move || {
            let settings = saved.get_untracked();
            let on = !settings.shows(toggle);
            tab.save(&settings.with_toggle(toggle, on));
        },
    );
    ui::label_edge_row(toggle.label()).child(check)
}

/// "Exchange": the one of `exchanges` whose markets the quadrant has, or all
/// of them.
fn exchange_row(tab: TabContext<OpenInterestSettings>, exchanges: Memo<Vec<String>>) -> View {
    const ALL: &str = "All";
    let saved = tab.settings;
    let chosen = computed(move || saved.with(|settings| settings.exchange().map(str::to_owned)));
    let named = |exchange: &str| exchanges::display_name(exchange).to_owned();
    ui::label_edge_row("Exchange").child(ui::compact_dropdown(
        move || {
            let all = SelectItem::new("", ALL);
            let each = exchanges.get().into_iter().map(move |exchange| {
                let name = named(&exchange);
                SelectItem::new(exchange, name)
            });
            [all].into_iter().chain(each).collect()
        },
        move || SharedString::from(chosen.get().unwrap_or_default()),
        move || {
            let chosen = chosen.get();
            chosen.map_or_else(|| ALL.to_owned(), |exchange| named(&exchange))
        },
        move |picked| {
            let settings = saved.get_untracked();
            tab.save(&settings.with_exchange(Some(picked.to_owned())));
        },
        "Exchange",
    ))
}

/// "Positioning Window": the window the positioning tag is read over.
fn tag_window(tab: TabContext<OpenInterestSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(OpenInterestSettings::tag_window));
    ui::label_edge_row("Positioning Window").child(ui::compact_dropdown(
        || {
            Window::ALL
                .into_iter()
                .map(|window| SelectItem::new(window.id(), window.id()))
                .collect()
        },
        move || SharedString::from(chosen.get().id()),
        move || chosen.get().id().to_owned(),
        move |picked| {
            if let Some(window) = Window::from_id(picked) {
                tab.save(&tab.settings.get_untracked().with_tag_window(window));
            }
        },
        "Positioning Window",
    ))
}
