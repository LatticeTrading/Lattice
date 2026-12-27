//! The Liquidation Map's settings panel, which the pane's gear opens for the
//! active tab; every change is saved in the tab record at once.
//!
//! - Asset and Range: what the widget's own bar picks too;
//! - My Liquidations: whether the connected wallet's own are marked;
//! - Link Color: whose picks the map takes;
//! - Exchanges: whose positions show, in the order they are stacked in. One
//!   that is checked goes on top; the last one cannot be unchecked. Jupiter is
//!   among them where Lattice's server counts it.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::MapSession,
    settings::{LiquidationMapSettings, RANGE},
};
use crate::{
    exchanges,
    link::LinkColor,
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{LogoStyle, choice::choice_row, exchange_logo},
    },
};

/// As wide as the other widgets' panels.
const PANEL_WIDTH: Points = px(340.0);
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";
/// How an exchange's row draws its logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(session: &Rc<MapSession>, tab: &TabContext<LiquidationMapSettings>) -> Overlay {
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(asset_row(session, tab.clone()))
        .child(choice_row(tab, &RANGE))
        .child(mine_row(tab.clone()))
        .child(link_row(tab.clone()));
    let body = view()
        .test_id("liquidation-map-settings")
        .flex_col()
        .child(options)
        .child(venues(session, tab.clone()));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Liquidation Map settings",
        close,
        body,
    )
}

/// "Asset": the coin mapped, of those the exchanges shown have positions in.
fn asset_row(session: &Rc<MapSession>, tab: TabContext<LiquidationMapSettings>) -> View {
    let (saved, assets) = (tab.settings, session.assets);
    let asset = move || saved.with(|settings| settings.asset().to_owned());
    let select = ui::compact_dropdown(
        move || {
            assets.with(|assets| {
                let coins = assets.iter().map(|asset| asset.coin.clone());
                coins
                    .map(|coin| SelectItem::new(coin.clone(), coin))
                    .collect()
            })
        },
        move || SharedString::from(asset()),
        asset,
        move |coin| tab.save(&saved.get_untracked().with_asset(coin)),
        "Asset",
    );
    ui::label_edge_row("Asset").child(select)
}

/// "My Liquidations": whether the wallet's own prices are marked.
fn mine_row(tab: TabContext<LiquidationMapSettings>) -> View {
    let saved = tab.settings;
    let check = ui::check_box(
        "My Liquidations",
        move || saved.with(LiquidationMapSettings::mine),
        move || {
            let settings = saved.get_untracked();
            let next = !settings.mine();
            tab.save(&settings.with_mine(next));
        },
    );
    ui::label_edge_row("My Liquidations")
        .tooltip(ui::hint(|| {
            "Mark where the connected wallet's own positions are liquidated".to_owned()
        }))
        .child(check.test_id("liquidation-map-mine"))
}

/// "Link Color": the link color whose picks the map takes, or none.
fn link_row(tab: TabContext<LiquidationMapSettings>) -> View {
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

/// "Exchanges": a checked row each, those shown first, as they are stacked.
fn venues(session: &Rc<MapSession>, tab: TabContext<LiquidationMapSettings>) -> View {
    let (saved, offered) = (tab.settings, session.offered);
    let shown = computed(move || saved.with(|settings| settings.venues().to_vec()));
    let rows = dynamic(move || {
        let shown = shown.get();
        let last = shown.len() == 1;
        let others = offered.get().into_iter();
        let others = others.filter(|venue| !shown.contains(venue));
        let listed: Vec<&'static str> = shown.iter().copied().chain(others).collect();
        let rows = listed.into_iter().map(|venue| {
            let tab = tab.clone();
            let checked = shown.contains(&venue);
            ui::icon_check_row(
                exchange_logo(venue, LOGO),
                exchanges::display_name(venue),
                move || checked,
                move || checked && last,
                move || tab.save(&saved.get_untracked().toggled(venue)),
            )
            .test_id(&format!("liquidation-map-venue-{venue}"))
        });
        Some(view().flex_col().children(rows))
    });
    view()
        .flex_col()
        .pb(px(4.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .label("Exchanges")
        .child(
            view()
                .h(px(28.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .role(AccessibilityRole::Header)
                .child(text("Exchanges, from the bottom of the stack up")),
        )
        .child(rows)
}
