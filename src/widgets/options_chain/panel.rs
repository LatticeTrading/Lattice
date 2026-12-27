//! The Options Chain's settings panel, which the pane's gear opens for the
//! active tab: what prices are in, and the columns each side shows. Every
//! change is saved in the tab record at once.

use nsh_core::prelude::*;

use super::settings::{Column, OptionsChainSettings, PRICES};
use crate::{
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            choice::choice_row,
            table::columns::{ColumnChoice, column_list},
        },
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<OptionsChainSettings>) -> Overlay {
    let saved = tab.settings;
    let columns = {
        let tab = tab.clone();
        column_list(
            ColumnChoice::<Column>::offered(),
            move |column| saved.with(|settings| settings.shows(column)),
            move |column| saved.with(|settings| settings.toggled(column).is_none()),
            move |column| {
                if let Some(next) = saved.get_untracked().toggled(column) {
                    tab.save(&next);
                }
            },
        )
        .border_t_1()
        .border_color(theme::BORDER)
    };
    let body = view()
        .test_id("options-chain-settings")
        .flex_col()
        .child(
            view()
                .flex_col()
                .py(px(4.0))
                .child(choice_row(tab, &PRICES)),
        )
        .child(columns);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Options Chain settings",
        close,
        body,
    )
}
