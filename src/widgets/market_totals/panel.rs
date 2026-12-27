//! The Market Totals' settings panel: which columns show and, for exchanges,
//! whose books their spread and depth are of. The pane's gear
//! opens it for the active tab; every change is saved in the tab record at
//! once.

use nsh_core::prelude::*;

use super::settings::{Column, DEPTH_COIN, Group, MarketTotalsSettings};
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

const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<MarketTotalsSettings>) -> Overlay {
    let saved = tab.settings;
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    // Coins are compared by nothing: what is of exchanges alone goes.
    let exchanges = computed(move || saved.with(|settings| settings.by() == Group::Exchange));
    let list = tab.clone();
    let body = dynamic(move || {
        let exchanges = exchanges.get();
        let tab = list.clone();
        let columns = column_list(
            ColumnChoice::<Column>::offered().filter(|column| exchanges || !column.compares()),
            move |column| saved.with(|settings| settings.shows(column)),
            move |column| saved.with(|settings| settings.toggled(column).is_none()),
            move |column| {
                if let Some(next) = saved.get_untracked().toggled(column) {
                    tab.save(&next);
                }
            },
        );
        let coin = exchanges.then(|| {
            choice_row(&list, &DEPTH_COIN)
                .border_b_1()
                .border_color(theme::BORDER)
        });
        view().flex_col().children(coin).child(columns)
    });
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Market Totals settings",
        close,
        view()
            .test_id("market-totals-settings")
            .flex_col()
            .child(body),
    )
}
