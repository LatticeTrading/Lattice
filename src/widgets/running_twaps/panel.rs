//! The Running TWAPs' settings panel, which the pane's gear opens for the
//! active tab: the least an order is worth, and which side. Every change is
//! saved in the tab record at once.

use nsh_core::prelude::*;

use super::settings::{LEAST, RunningTwapsSettings, SIDE};
use crate::{
    ui::{self, Side},
    widgets::{TabContext, common::choice::choice_row},
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<RunningTwapsSettings>) -> Overlay {
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    let least = choice_row(tab, &LEAST).tooltip(ui::hint(|| {
        "What the whole order is worth, filled or not, in US dollars".to_owned()
    }));
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Running TWAPs settings",
        close,
        view()
            .test_id("running-twaps-settings")
            .flex_col()
            .py(px(4.0))
            .child(least)
            .child(choice_row(tab, &SIDE)),
    )
}
