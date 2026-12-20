//! The Ethos Market's settings panel, each row a compact select but the
//! last:
//!
//! - Interval: what a bar spans;
//! - Price: trust's or distrust's;
//! - Style: a line, the area under it filled, or candles;
//! - Show Grid: the square checkbox.
//!
//! The pane's gear opens it for the active tab; every change is saved in
//! the tab record at once. The badges over the plot pick the interval and
//! the side too, and the person's badge the market.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    settings::{EthosMarketSettings, Style},
    view::interval_label,
};
use crate::{
    data::ferris::ethos::{Interval, Side as Price},
    ui::{self, Side},
    widgets::TabContext,
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<EthosMarketSettings>) -> Overlay {
    let saved = tab.settings;
    let interval = {
        let tab = tab.clone();
        ui::compact_dropdown(
            || {
                Interval::ALL
                    .iter()
                    .map(|interval| SelectItem::new(interval.id(), interval_label(*interval)))
                    .collect()
            },
            move || SharedString::from(saved.with(|settings| settings.interval().id())),
            move || saved.with(|settings| interval_label(settings.interval()).to_owned()),
            move |id| {
                if let Some(interval) = Interval::from_id(id) {
                    tab.save(&saved.get_untracked().with_interval(interval));
                }
            },
            "Interval",
        )
    };
    let price = {
        let tab = tab.clone();
        ui::compact_dropdown(
            || {
                Price::ALL
                    .iter()
                    .map(|side| SelectItem::new(side.id(), side.label()))
                    .collect()
            },
            move || SharedString::from(saved.with(|settings| settings.side().id())),
            move || saved.with(|settings| settings.side().label().to_owned()),
            move |id| {
                if let Some(side) = Price::from_id(id) {
                    tab.save(&saved.get_untracked().with_side(side));
                }
            },
            "Price",
        )
    };
    let style = {
        let tab = tab.clone();
        ui::compact_dropdown(
            || {
                Style::ALL
                    .iter()
                    .map(|style| SelectItem::new(style.id(), style.label()))
                    .collect()
            },
            move || SharedString::from(saved.with(|settings| settings.style().id())),
            move || saved.with(|settings| settings.style().label().to_owned()),
            move |id| {
                if let Some(style) = Style::from_id(id) {
                    tab.save(&saved.get_untracked().with_style(style));
                }
            },
            "Style",
        )
    };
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
        .child(ui::label_edge_row("Interval").child(interval))
        .child(ui::label_edge_row("Price").child(price))
        .child(ui::label_edge_row("Style").child(style))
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
