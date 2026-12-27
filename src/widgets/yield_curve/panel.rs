//! The Yield Curve's settings panel, which the pane's gear opens for the
//! active tab: what the curve is compared with, whether the real curve is
//! drawn too, and the grid. Every change is saved in the tab record at once.

use nsh_core::prelude::*;

use super::settings::{COMPARE, YieldCurveSettings};
use crate::{
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{bitcoin::period_plot::switch_row, choice::choice_row},
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<YieldCurveSettings>) -> Overlay {
    let body = view()
        .test_id("yield-curve-settings")
        .flex_col()
        .py(px(4.0))
        .child(choice_row(tab, &COMPARE))
        .child(switch_row(
            tab,
            "Real yields",
            YieldCurveSettings::real,
            YieldCurveSettings::with_real,
        ))
        .child(switch_row(
            tab,
            "Show Grid",
            YieldCurveSettings::grid,
            YieldCurveSettings::with_grid,
        ));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Yield Curve settings",
        close,
        body,
    )
}
