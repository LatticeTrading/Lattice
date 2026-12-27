//! The Market Totals' settings panel: which columns show. The pane's gear
//! opens it for the active tab; every change is saved in the tab record at
//! once.

use nsh_core::prelude::*;

use super::settings::{Column, MarketTotalsSettings};
use crate::{
    ui::{self, Side},
    widgets::{
        TabContext,
        common::table::columns::{ColumnChoice, column_list},
    },
};

const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<MarketTotalsSettings>) -> Overlay {
    let saved = tab.settings;
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    let toggled = tab.clone();
    let columns = column_list(
        ColumnChoice::<Column>::offered(),
        move |column| saved.with(|settings| settings.shows(column)),
        move |column| saved.with(|settings| settings.toggled(column).is_none()),
        move |column| {
            if let Some(next) = saved.get_untracked().toggled(column) {
                toggled.save(&next);
            }
        },
    );
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Market Totals settings",
        close,
        view()
            .test_id("market-totals-settings")
            .flex_col()
            .child(columns),
    )
}
