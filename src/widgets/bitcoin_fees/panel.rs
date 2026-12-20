//! The Bitcoin Fees' settings panel, one row:
//!
//! - Projected Blocks: the square checkbox, for the table of the blocks
//!   mempool.space projects.
//!
//! The pane's gear opens it for the active tab; a change is saved in the
//! tab record at once.

use nsh_core::prelude::*;

use super::settings::BitcoinFeesSettings;
use crate::{
    ui::{self, Side},
    widgets::TabContext,
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<BitcoinFeesSettings>) -> Overlay {
    let saved = tab.settings;
    let blocks = {
        let tab = tab.clone();
        ui::check_box(
            "Projected Blocks",
            move || saved.with(BitcoinFeesSettings::blocks),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.blocks();
                tab.save(&settings.with_blocks(!shown));
            },
        )
    };
    let body = view()
        .test_id("bitcoin-fees-settings")
        .flex_col()
        .py(px(4.0))
        .child(ui::label_edge_row("Projected Blocks").child(blocks));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Bitcoin Fees settings",
        close,
        body,
    )
}
