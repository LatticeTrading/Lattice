//! The Basis Monitor's settings panel: a row per switch, its name on the
//! left and its checkbox on the right, as the other widgets' panels. The
//! pane's gear opens it for the active tab; every change is saved in the
//! tab record at once.
//!
//! The markets are not here: the table adds, changes and removes them. The
//! link color is the pane header's link button's.

use nsh_core::prelude::*;

use super::settings::{BasisMonitorSettings, Toggle};
use crate::{
    ui::{self, Side},
    widgets::TabContext,
};

/// The width of a widget's settings panel.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<BasisMonitorSettings>) -> Overlay {
    let body = view()
        .test_id("basis-monitor-settings")
        .flex_col()
        .py(px(4.0))
        .children(
            Toggle::ALL
                .into_iter()
                .map(|toggle| toggle_row(tab.clone(), toggle)),
        );
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Basis Monitor settings",
        close,
        body,
    )
}

/// One switch: its name and its checkbox.
fn toggle_row(tab: TabContext<BasisMonitorSettings>, toggle: Toggle) -> View {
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
