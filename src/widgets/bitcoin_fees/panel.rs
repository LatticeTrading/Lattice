//! The Bitcoin Fees' settings panel, a row a table, each with the square
//! checkbox:
//!
//! - Projected Blocks: the blocks mempool.space projects;
//! - Mined Blocks: the blocks mined last.
//!
//! The pane's gear opens it for the active tab; a change is saved in the
//! tab record at once.

use nsh_core::prelude::*;

use super::settings::BitcoinFeesSettings;
use crate::{
    ui::{self, Side},
    widgets::{TabContext, common::bitcoin::period_plot::switch_row},
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<BitcoinFeesSettings>) -> Overlay {
    let body = view()
        .test_id("bitcoin-fees-settings")
        .flex_col()
        .py(px(4.0))
        .child(switch_row(
            tab,
            "Projected Blocks",
            BitcoinFeesSettings::blocks,
            BitcoinFeesSettings::with_blocks,
        ))
        .child(switch_row(
            tab,
            "Mined Blocks",
            BitcoinFeesSettings::mined,
            BitcoinFeesSettings::with_mined,
        ));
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
