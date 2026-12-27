//! The Market Heatmap's settings panel, laid out as the other widgets'
//! (`ui::settings_panel`, a row per setting: its name on the left, its
//! select on the right). The pane's gear opens it for the active tab; every
//! change is saved in the tab record at once.
//!
//! - Link Color: none or one of the five link colors, the same choice as
//!   the pane header's link button ([`crate::link`]).
//! - Exchange: the exchanges with statistics of the product shown.
//! - Product: perpetuals or futures.
//! - Size By: what a tile's area measures.
//! - Group By: nothing, or a block per sector.
//! - Markets: how many the map shows, the largest first.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::Heatmap,
    settings::{COUNTS, Grouping, HeatmapSettings, Measure, PRODUCTS, product_label},
};
use crate::{
    exchanges,
    link::LinkColor,
    ui::{self, Side},
    widgets::TabContext,
};

/// The settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(session: &Rc<Heatmap>, tab: TabContext<HeatmapSettings>) -> Overlay {
    let body = view()
        .test_id("market-heatmap-settings")
        .flex_col()
        .py(px(4.0))
        .child(link_row(tab.clone()))
        .child(exchange_row(session, tab.clone()))
        .child(product_row(tab.clone()))
        .child(measure_row(tab.clone()))
        .child(grouping_row(tab.clone()))
        .child(count_row(tab.clone()));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Market Heatmap settings",
        close,
        body,
    )
}

/// "Link Color": the link color the widget is linked to, or none.
fn link_row(tab: TabContext<HeatmapSettings>) -> View {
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

/// "Exchange": the exchanges with statistics of the product shown, and
/// the one saved whether it has them or not, so the select names it.
fn exchange_row(session: &Rc<Heatmap>, tab: TabContext<HeatmapSettings>) -> View {
    let (saved, offered) = (tab.settings, session.offered);
    let select = ui::compact_dropdown(
        move || {
            let (current, product) =
                saved.with(|settings| (settings.exchange().to_owned(), settings.product()));
            let mut ids: Vec<String> = offered.with(|offered| {
                offered
                    .iter()
                    .flat_map(|offered| offered.iter())
                    .filter(|offer| offer.products.contains(&product))
                    .map(|offer| offer.exchange.clone())
                    .collect()
            });
            if !ids.contains(&current) {
                ids.insert(0, current);
            }
            ids.into_iter()
                .map(|id| {
                    let name = exchanges::display_name(&id).to_owned();
                    SelectItem::new(id, name)
                })
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.exchange().to_owned())),
        move || saved.with(|settings| exchanges::display_name(settings.exchange()).to_owned()),
        move |id| tab.save(&saved.get_untracked().with_exchange(id)),
        "Exchange",
    );
    ui::label_edge_row("Exchange").child(select)
}

/// "Product": perpetuals or futures.
fn product_row(tab: TabContext<HeatmapSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            PRODUCTS
                .iter()
                .map(|product| SelectItem::new(product.as_str(), product_label(*product)))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.product().as_str())),
        move || saved.with(|settings| product_label(settings.product()).to_owned()),
        move |id| {
            if let Some(product) = PRODUCTS.into_iter().find(|product| product.as_str() == id) {
                tab.save(&saved.get_untracked().with_product(product));
            }
        },
        "Product",
    );
    ui::label_edge_row("Product").child(select)
}

/// "Size By": what a tile's area measures.
fn measure_row(tab: TabContext<HeatmapSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            Measure::ALL
                .iter()
                .map(|measure| SelectItem::new(measure.id(), measure.label()))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.measure().id())),
        move || saved.with(|settings| settings.measure().label().to_owned()),
        move |id| {
            if let Some(measure) = Measure::from_id(id) {
                tab.save(&saved.get_untracked().with_measure(measure));
            }
        },
        "Size By",
    );
    ui::label_edge_row("Size By").child(select)
}

/// "Group By": what the tiles are put together by.
fn grouping_row(tab: TabContext<HeatmapSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            Grouping::ALL
                .iter()
                .map(|grouping| SelectItem::new(grouping.id(), grouping.label()))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.grouping().id())),
        move || saved.with(|settings| settings.grouping().label().to_owned()),
        move |id| {
            if let Some(grouping) = Grouping::from_id(id) {
                tab.save(&saved.get_untracked().with_grouping(grouping));
            }
        },
        "Group By",
    );
    ui::label_edge_row("Group By").child(select)
}

/// "Markets": how many the map shows.
fn count_row(tab: TabContext<HeatmapSettings>) -> View {
    let saved = tab.settings;
    let select = ui::compact_dropdown(
        || {
            COUNTS
                .iter()
                .map(|count| SelectItem::new(count.to_string(), format!("Top {count}")))
                .collect()
        },
        move || SharedString::from(saved.with(|settings| settings.count().to_string())),
        move || saved.with(|settings| format!("Top {}", settings.count())),
        move |id| {
            if let Ok(count) = id.parse::<u16>() {
                tab.save(&saved.get_untracked().with_count(count));
            }
        },
        "Markets",
    );
    ui::label_edge_row("Markets").child(select)
}
