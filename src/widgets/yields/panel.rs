//! The Yields' settings panel, which the pane's gear opens for the active
//! tab; every change is saved in the tab record at once.
//!
//! - Market: the market the rates are held against, in the chooser box, which
//!   opens the market picker ([`picker`], which the widget's own bar opens
//!   too);
//! - Show: rates on its coin, on dollars, or both;
//! - Columns: each that can be hidden, checked while it shows.

use nsh_core::prelude::*;

use super::settings::{Column, SHOW, YieldsSettings};
use crate::{
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            MarketPicker,
            choice::choice_row,
            market_chooser, market_name,
            table::columns::{ColumnChoice, column_list},
        },
    },
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);
/// The market box's widest.
const CHOOSER_WIDTH: f32 = 260.0;

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<YieldsSettings>) -> Overlay {
    let saved = tab.settings;
    let picking = signal(false);
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().then(|| picker(&tab, picking)))
    };
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(market_row(saved, picking))
        .child(choice_row(tab, &SHOW));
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
        .test_id("yields-settings")
        .flex_col()
        .child(options)
        .child(columns)
        .child(picker);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Yields settings",
        close,
        body,
    )
}

/// "Market": the market the rates are held against, in its box.
fn market_row(saved: Memo<YieldsSettings>, picking: Signal<bool>) -> View {
    let market = computed(move || saved.with(YieldsSettings::market));
    let chooser = dynamic(move || {
        let market = market.get();
        market_chooser(&market)
            .flex_shrink(1.0)
            .min_w(px(0.0))
            .max_w(px(CHOOSER_WIDTH))
            .role(AccessibilityRole::Button)
            .label(format!("Market {}", market_name(&market)))
            .accessibility_state(move || AccessibilityState {
                expanded: Some(picking.get()),
                has_popup: true,
                ..Default::default()
            })
            .test_id("yields-settings-market")
            .on_press(move || picking.set(true))
    });
    ui::label_edge_row("Market").child(chooser)
}

/// The market picker; a pick is saved and closes it. With a market picked, its
/// Clear goes back to the default one.
pub(super) fn picker(tab: &TabContext<YieldsSettings>, picking: Signal<bool>) -> View {
    let saved = tab.settings;
    let settings = saved.get_untracked();
    let pick = {
        let tab = tab.clone();
        move |picked| tab.save(&saved.get_untracked().with_market(Some(picked)))
    };
    let mut picker = MarketPicker::new(pick).current(Some(settings.market()));
    if settings.has_market() {
        let tab = tab.clone();
        picker = picker.on_clear("Show the default market", move || {
            tab.save(&saved.get_untracked().with_market(None));
        });
    }
    picker.view(move || picking.set(false))
}
