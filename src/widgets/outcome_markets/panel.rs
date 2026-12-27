//! The Outcome Markets' settings panel, which the pane's gear opens for the
//! active tab, one row: whether the chart shows. A change is saved in the tab
//! record at once.

use nsh_core::prelude::*;

use super::settings::OutcomeMarketsSettings;
use crate::{
    ui::{self, Side},
    widgets::{TabContext, common::bitcoin::period_plot::switch_row},
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<OutcomeMarketsSettings>) -> Overlay {
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    let history = switch_row(
        tab,
        "Price History",
        OutcomeMarketsSettings::history,
        OutcomeMarketsSettings::with_history,
    )
    .tooltip(ui::hint(|| {
        "The price of the outcome pressed, under the table where the pane is tall enough".to_owned()
    }));
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Outcome Markets settings",
        close,
        view()
            .test_id("outcome-markets-settings")
            .flex_col()
            .py(px(4.0))
            .child(history),
    )
}
