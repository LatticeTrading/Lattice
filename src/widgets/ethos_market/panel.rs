//! The Ethos Market's settings panel, each row a compact select but the
//! last:
//!
//! - Interval: what a bar spans;
//! - Price: trust's or distrust's;
//! - Style: a line, the area under it filled, or candles;
//! - Below Plot: the market's trades, its holders, or nothing;
//! - Show Grid: the square checkbox.
//!
//! The pane's gear opens it for the active tab; every change is saved in
//! the tab record at once. The badges over the plot pick the interval and
//! the side too, the person's badge the market, and the tabs under the plot
//! which list shows.

use nsh_core::prelude::*;

use super::settings::{BELOW, EthosMarketSettings, INTERVAL, SIDE, STYLE};
use crate::{
    ui::{self, Side},
    widgets::{TabContext, common::choice::choice_row},
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<EthosMarketSettings>) -> Overlay {
    let saved = tab.settings;
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(EthosMarketSettings::grid),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.grid();
                tab.save(&settings.with_grid(!shown));
            },
        )
    };
    let body = view()
        .test_id("ethos-market-settings")
        .flex_col()
        .py(px(4.0))
        .child(choice_row(tab, &INTERVAL))
        .child(choice_row(tab, &SIDE))
        .child(choice_row(tab, &STYLE))
        .child(choice_row(tab, &BELOW))
        .child(ui::label_edge_row("Show Grid").child(grid));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Ethos Market settings",
        close,
        body,
    )
}
