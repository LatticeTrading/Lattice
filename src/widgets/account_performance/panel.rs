//! The Account Performance's settings panel: the rows its accounts are
//! listed and added with (what every account widget's panel starts with:
//! [`account_panel`]), then its own, each a compact select but the last:
//!
//! - Period: the stretch of history plotted;
//! - Plot: the account's value, its profit and loss, or its return against
//!   BTC's;
//! - Of: the whole account, or its perpetuals alone;
//! - Style: a line, or the area under it filled;
//! - Show Grid: the square checkbox.
//!
//! The pane's gear opens it for the active tab; every change is saved in
//! the tab record at once. The period's badge over the plot picks the
//! period too.

use nsh_core::prelude::*;

use super::settings::{AccountPerformanceSettings, METRIC, PERIOD, SCOPE, STYLE};
use crate::{
    data::Portfolio,
    ui,
    widgets::{
        TabContext,
        common::{accounts::account_panel, choice::choice_row},
    },
};

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(
    tab: &TabContext<AccountPerformanceSettings>,
    portfolio: &Portfolio,
) -> Overlay {
    let saved = tab.settings;
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(AccountPerformanceSettings::grid),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.grid();
                tab.save(&settings.with_grid(!shown));
            },
        )
    };
    let rows = [
        choice_row(tab, &PERIOD),
        choice_row(tab, &METRIC),
        choice_row(tab, &SCOPE),
        choice_row(tab, &STYLE),
        ui::label_edge_row("Show Grid").child(grid),
    ];
    account_panel(tab, portfolio, "Account Performance settings", rows)
}
