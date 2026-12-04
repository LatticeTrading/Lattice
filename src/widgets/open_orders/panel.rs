//! The Open Orders' settings panel, a row per setting as the other
//! widgets' panels are laid out (its name on the left, its control on the
//! right). The pane's gear opens it for the active tab; every change is
//! saved in the tab record at once.
//!
//! - Confirm Cancel All: whether the cell that cancels every order asks
//!   again before it does.

use nsh_core::prelude::*;

use super::settings::OpenOrdersSettings;
use crate::{
    ui::{self, Side},
    widgets::TabContext,
};

/// As wide as the other widgets' panels.
const PANEL_WIDTH: Points = px(340.0);
/// What the setting is named.
const CONFIRM: &str = "Confirm Cancel All";

/// The settings panel of the Open Orders' tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<OpenOrdersSettings>) -> Overlay {
    let saved = tab.settings;
    let confirm = {
        let tab = tab.clone();
        ui::label_edge_row(CONFIRM).child(
            ui::check_box(
                CONFIRM,
                move || saved.with(OpenOrdersSettings::confirm),
                move || {
                    let settings = saved.get_untracked();
                    let next = !settings.confirm();
                    tab.save(&settings.with_confirm(next));
                },
            )
            .test_id("open-orders-confirm"),
        )
    };
    let body = view()
        .test_id("open-orders-settings")
        .flex_col()
        .py(px(4.0))
        .child(confirm);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Open Orders settings",
        close,
        body,
    )
}
