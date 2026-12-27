//! The Correlation Finder's settings panel, which the pane's gear opens for
//! the active tab; every change is saved in the tab record at once.
//!
//! - Market: the market the others are held against, in the chooser box,
//!   which opens the market picker ([`picker`], which the widget's own bar
//!   opens too);
//! - Period: how many days back;
//! - Columns: each that can be hidden, checked while shown. The last one
//!   shown cannot be unchecked.

use nsh_core::prelude::*;

use super::settings::{Column, CorrelationFinderSettings, DAYS};
use crate::{
    data::ferris::{Operation, Requirement},
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            MarketPicker,
            choice::{Choice, choice_row},
            market_chooser, market_name,
            table::columns::ColumnChoice,
        },
    },
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);
/// The market box's widest.
const CHOOSER_WIDTH: f32 = 260.0;

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<CorrelationFinderSettings>) -> Overlay {
    let picking = signal(false);
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().then(|| picker(&tab, picking)))
    };
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(market_row(tab.settings, picking))
        .child(choice_row(tab, &DAYS));
    let body = view()
        .test_id("correlation-finder-settings")
        .flex_col()
        .child(options)
        .child(columns(tab))
        .child(picker);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Correlation Finder settings",
        close,
        body,
    )
}

/// "Market": the market asked about, in its box.
fn market_row(saved: Memo<CorrelationFinderSettings>, picking: Signal<bool>) -> View {
    let market = computed(move || saved.with(CorrelationFinderSettings::market));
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
            .test_id("correlation-finder-settings-market")
            .on_press(move || picking.set(true))
    });
    ui::label_edge_row("Market").child(chooser)
}

/// "Columns": a checked row a column.
fn columns(tab: &TabContext<CorrelationFinderSettings>) -> View {
    let saved = tab.settings;
    let rows = ColumnChoice::<Column>::offered().map(|column| {
        let tab = tab.clone();
        ui::check_row(
            column.label(),
            move || saved.with(|settings| settings.chosen().contains(&column)),
            move || saved.with(|settings| settings.chosen() == [column]),
            move || tab.save(&saved.get_untracked().toggled(column)),
        )
    });
    view()
        .flex_col()
        .pb(px(4.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .label("Columns")
        .child(
            view()
                .h(px(28.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .role(AccessibilityRole::Header)
                .child(text("Columns")),
        )
        .children(rows)
}

/// The market picker, offering the markets whose exchange has candles; a
/// pick is saved and closes it. With a market picked, its Clear goes back to
/// the default one.
pub(super) fn picker(tab: &TabContext<CorrelationFinderSettings>, picking: Signal<bool>) -> View {
    let saved = tab.settings;
    let settings = saved.get_untracked();
    let pick = {
        let tab = tab.clone();
        move |picked| tab.save(&saved.get_untracked().with_market(Some(picked)))
    };
    let mut picker = MarketPicker::new(pick)
        .requires(Requirement::snapshot(Operation::FetchOhlcv))
        .current(Some(settings.market()));
    if settings.has_market() {
        let tab = tab.clone();
        picker = picker.on_clear("Show the default market", move || {
            tab.save(&saved.get_untracked().with_market(None));
        });
    }
    picker.view(move || picking.set(false))
}
