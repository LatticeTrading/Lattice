//! The Open Interest Tracker's settings panel, below the pane's gear for
//! the active tab; every change is saved in the tab record at once.
//!
//! A row per switch (a group of the table's columns), its name on the left
//! and its checkbox on the right, then "Positioning Window": the window the
//! positioning tag is read over. The markets are not here: the table adds,
//! changes and removes them, and the pane header's link button picks the
//! link color.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{OpenInterestSettings, Toggle, Window};
use crate::{
    ui::{self, Side},
    widgets::TabContext,
};

/// The width of a widget's settings panel.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<OpenInterestSettings>) -> Overlay {
    let body = view()
        .test_id("open-interest-settings")
        .flex_col()
        .py(px(4.0))
        .children(
            Toggle::ALL
                .into_iter()
                .map(|toggle| toggle_row(tab.clone(), toggle)),
        )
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
