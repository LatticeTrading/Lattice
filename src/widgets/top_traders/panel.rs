//! The Top Traders' settings panel, which the pane's gear opens for the
//! active tab: the list, the period and the least a row is worth. Every
//! change is saved in the tab record at once.

use nsh_core::prelude::*;

use super::settings::{LEAST, LIST, PERIOD, TopTradersSettings};
use crate::{
    ui::{self, Side},
    widgets::{TabContext, common::choice::choice_row},
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<TopTradersSettings>) -> Overlay {
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    let least = choice_row(tab, &LEAST).tooltip(ui::hint(|| {
        "Leaves out accounts worth less, and vaults with less in them: a small one's return is \
         large by chance"
            .to_owned()
    }));
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Top Traders settings",
        close,
        view()
            .test_id("top-traders-settings")
            .flex_col()
            .py(px(4.0))
            .child(choice_row(tab, &LIST))
            .child(choice_row(tab, &PERIOD))
            .child(least),
    )
}
