//! The Market Data's settings panel, a row per setting as the Chart's: its
//! name on the left and its control on the right. The pane's gear opens it
//! for the active tab; every change is saved in the tab record at once.
//!
//! - Link Color: a compact select of None and the five link colors; the
//!   same choice as the pane header's link button ([`crate::link`]).
//! - Market: the market shown, in the chooser box (logo, pair, type,
//!   detail); pressing it opens the market picker ([`picker`], which the
//!   widget's own bar opens too).
//! - Contract details: the four blocks that can show under the statistics,
//!   a line each with a check and ↑ and ↓ to move it: the ones shown first,
//!   in their order.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{details::Detail, settings::MarketDataSettings};
use crate::{
    data::ferris::Requirement,
    link::LinkColor,
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{MarketPicker, market_chooser, market_name},
    },
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);
/// The market box's widest.
const CHOOSER_WIDTH: f32 = 260.0;
/// The height of a block's line with the line over it.
const DETAIL_HEIGHT: Points = px(29.0);
/// The width of a cell that moves a block.
const MOVE_WIDTH: Points = px(28.0);
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<MarketDataSettings>) -> Overlay {
    let saved = tab.settings;
    let picking = signal(false);
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().then(|| picker(&tab, picking)))
    };
    let body = view()
        .test_id("market-data-settings")
        .flex_col()
        .py(px(4.0))
        .child(link_row(tab.clone()))
        .child(market_row(saved, picking))
        .child(detail_rows(&tab))
        .child(picker);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Market Data settings",
        close,
        body,
    )
}

/// "Link Color": the link color whose picks the widget takes, or none.
fn link_row(tab: TabContext<MarketDataSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            std::iter::once(SelectItem::new(UNLINKED, "None"))
                .chain(
                    LinkColor::ALL
                        .iter()
                        .map(|color| SelectItem::new(color.id(), color.label())),
                )
                .collect()
        },
        move || {
            SharedString::from(
                saved.with(|settings| settings.link().map_or(UNLINKED, LinkColor::id)),
            )
        },
        move || saved.with(|settings| settings.link().map_or("None", LinkColor::label).to_owned()),
        move |id| {
            let color = LinkColor::from_id(id);
            if color.is_some() || id == UNLINKED {
                tab.save(&saved.get_untracked().with_link(color));
            }
        },
        "Link Color",
    );
    ui::label_edge_row("Link Color").child(select)
}

/// "Market": the market shown, in its box, which opens the market picker.
fn market_row(saved: Memo<MarketDataSettings>, picking: Signal<bool>) -> View {
    let market = computed(move || saved.with(MarketDataSettings::market));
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
            .test_id("market-data-settings-market")
            .on_press(move || picking.set(true))
    });
    ui::label_edge_row("Market").child(chooser)
}

/// "Contract details": a line for each block, the ones shown first.
fn detail_rows(tab: &TabContext<MarketDataSettings>) -> View {
    let saved = tab.settings;
    let listed = computed(move || {
        saved.with(|settings| {
            let shown = settings.details();
            let rest = Detail::ALL.iter().filter(|detail| !shown.contains(detail));
            shown.iter().chain(rest).copied().collect::<Vec<_>>()
        })
    });
    let lines = {
        let tab = tab.clone();
        dynamic(move || {
            let lines = listed
                .get()
                .into_iter()
                .map(|detail| detail_row(&tab, detail));
            Some(view().flex_col().children(lines.collect::<Vec<_>>()))
        })
    };
    view()
        .test_id("market-data-settings-details")
        .w_full()
        .flex_col()
        .child(ui::label_edge_row("Contract details"))
        .child(lines)
}

/// The line of `detail`: a check that shows it, and the cells that move it.
fn detail_row(tab: &TabContext<MarketDataSettings>, detail: Detail) -> View {
    let saved = tab.settings;
    let place = computed(move || {
        saved.with(|settings| {
            let shown = settings.details();
            let at = shown.iter().position(|shown| *shown == detail);
            (at, shown.len())
        })
    });
    let shown = move || place.get().0.is_some();
    let mover = |glyph: &'static str, up: bool| {
        let tab = tab.clone();
        let way = if up { "up" } else { "down" };
        ui::button(glyph, ui::Tone::Normal)
            .w(MOVE_WIDTH)
            .h_full()
            .flex_none()
            .justify_center()
            .px(px(0.0))
            .border_l_1()
            .border_color(theme::BORDER)
            .label(format!("Move {} {way}", detail.title()))
            .test_id(&format!("market-data-details-{}-{way}", detail.id()))
            .disabled(move || {
                let (at, count) = place.get();
                at.is_none_or(|at| if up { at == 0 } else { at + 1 == count })
            })
            .on_press(move || tab.save(&saved.get_untracked().moving(detail, up)))
    };
    let check = {
        let tab = tab.clone();
        ui::check_row(
            detail.title(),
            shown,
            || false,
            move || tab.save(&saved.get_untracked().toggling(detail)),
        )
        .flex_1()
        .min_w(px(0.0))
        .test_id(&format!("market-data-details-{}", detail.id()))
    };
    view()
        .h(DETAIL_HEIGHT)
        .w_full()
        .flex_row()
        .items_center()
        .border_t_1()
        .border_color(theme::BORDER)
        .child(check)
        .child(mover("↑", true))
        .child(mover("↓", false))
}

/// The market picker, offering the markets whose exchange has hourly
/// candles to read the price and the last 24 hours from, history and live;
/// a pick is saved and closes it. With a market picked, its Clear goes back
/// to the default one.
pub(super) fn picker(tab: &TabContext<MarketDataSettings>, picking: Signal<bool>) -> View {
    let saved = tab.settings;
    let settings = saved.get_untracked();
    let pick = {
        let tab = tab.clone();
        move |picked| tab.save(&saved.get_untracked().with_market(Some(picked)))
    };
    let mut picker = MarketPicker::new(pick)
        .requires(Requirement::candles())
        .current(Some(settings.market()));
    if settings.has_market() {
        let tab = tab.clone();
        picker = picker.on_clear("Show the default market", move || {
            tab.save(&saved.get_untracked().with_market(None));
        });
    }
    picker.view(move || picking.set(false))
}
