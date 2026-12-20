//! The Bitcoin Mempool's settings panel, each row a compact select but
//! the last:
//!
//! - Period: the stretch of time plotted;
//! - Measure: what is plotted of the mempool;
//! - Show Grid: the square checkbox.
//!
//! The pane's gear opens it for the active tab; every change is saved in
//! the tab record at once. The badges over the plot pick the period and
//! the measure too.

use nsh_core::prelude::*;

use super::settings::{BitcoinMempoolSettings, Measure};
use crate::{
    data::ferris::bitcoin::Period,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::bitcoin::{Choice, choice_setting},
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<BitcoinMempoolSettings>) -> Overlay {
    let saved = tab.settings;
    let period = {
        let tab = tab.clone();
        choice_setting(
            "Period",
            Choice::periods(&Period::MEMPOOL),
            move || saved.with(|settings| settings.period().id()),
            move |id| {
                if let Some(period) = Period::from_id(id) {
                    tab.save(&saved.get_untracked().with_period(period));
                }
            },
        )
    };
    let measure = {
        let tab = tab.clone();
        choice_setting(
            "Measure",
            Measure::choices(),
            move || saved.with(|settings| settings.measure().id()),
            move |id| {
                if let Some(measure) = Measure::from_id(id) {
                    tab.save(&saved.get_untracked().with_measure(measure));
                }
            },
        )
    };
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(BitcoinMempoolSettings::grid),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.grid();
                tab.save(&settings.with_grid(!shown));
            },
        )
    };
    let body = view()
        .test_id("bitcoin-mempool-settings")
        .flex_col()
        .py(px(4.0))
        .child(period)
        .child(measure)
        .child(ui::label_edge_row("Show Grid").child(grid));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Bitcoin Mempool settings",
        close,
        body,
    )
}
