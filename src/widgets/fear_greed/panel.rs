//! The Fear & Greed Index's settings panel, each row a compact select but
//! the last:
//!
//! - Show: the gauge, the history, or both;
//! - Range: the stretch of history plotted;
//! - Show Grid: the square checkbox.
//!
//! The pane's gear opens it for the active tab; every change is saved in
//! the tab record at once. The range's badge over the plot picks the range
//! too.

use nsh_core::prelude::*;

use super::settings::{FearGreedSettings, RANGE, SHOW};
use crate::{
    ui::{self, Side},
    widgets::{TabContext, common::choice::choice_row},
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<FearGreedSettings>) -> Overlay {
    let saved = tab.settings;
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(FearGreedSettings::grid),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.grid();
                tab.save(&settings.with_grid(!shown));
            },
        )
    };
    let body = view()
        .test_id("fear-greed-settings")
        .flex_col()
        .py(px(4.0))
        .child(choice_row(tab, &SHOW))
        .child(choice_row(tab, &RANGE))
        .child(ui::label_edge_row("Show Grid").child(grid));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Fear & Greed Index settings",
        close,
        body,
    )
}
