//! The Market Data's settings panel, a row per setting as the Chart's: its
//! name on the left and its control on the right. The pane's gear opens it
//! for the active tab; every change is saved in the tab record at once.
//!
//! - Link Color: a compact select of None and the five link colors; the
//!   same choice as the pane header's link button ([`crate::link`]).
//! - Market: the market shown, in the chooser box (logo, pair, type,
//!   detail); pressing it opens the market picker ([`picker`], which the
//!   widget's own bar opens too).

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::MarketDataSettings;
use crate::{
    data::ferris::{Channel, Operation, Requirement},
    link::LinkColor,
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
        .requires(Requirement {
            snapshot: Some(Operation::FetchOhlcv),
            realtime: Some(Channel::Ohlcv),
        })
        .current(Some(settings.market()));
    if settings.has_market() {
        let tab = tab.clone();
        picker = picker.on_clear("Show the default market", move || {
            tab.save(&saved.get_untracked().with_market(None));
        });
    }
    picker.view(move || picking.set(false))
}
