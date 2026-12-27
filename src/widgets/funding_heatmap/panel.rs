//! The Funding Heatmap's settings panel, laid out as the other widgets'
//! (`ui::settings_panel`, a row per setting: its name on the left, its
//! control on the right). The pane's gear opens it for the active tab; every
//! change is saved in the tab record at once.
//!
//! - Link Color: none or one of the five link colors, the same choice as
//!   the pane header's link button ([`crate::link`]).
//! - View: what the columns are, as the widget's bar picks it too.
//! - Exchange and Time, over time alone: whose funding, and how far back.
//! - Rate, by exchange alone: the rates of now, or a mean of what was paid.
//! - Coins: how many show, those that trade most; or in their place
//! - Named Coins: these, apart by commas.
//! - Sort By: the order of the rows.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::Heat,
    settings::{COLUMNS, COUNT, Columns, HeatSettings, ORDER, PERIOD, SPAN},
};
use crate::{
    exchanges,
    link::LinkColor,
    theme,
    ui::{self, Side},
    widgets::{TabContext, common::choice::choice_row},
};

/// The settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// What the Link Color select calls linked to no color.
const UNLINKED: &str = "none";

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(session: &Rc<Heat>, tab: TabContext<HeatSettings>) -> Overlay {
    let saved = tab.settings;
    let by_exchange = move || saved.with(|settings| settings.columns() == Columns::Exchange);
    let over_time = move || !by_exchange();
    let named = move || saved.with(|settings| !settings.assets().is_empty());
    let body = view()
        .test_id("funding-heatmap-settings")
        .flex_col()
        .py(px(4.0))
        .child(link_row(tab.clone()))
        .child(choice_row(&tab, &COLUMNS))
        .child(exchange_row(session, tab.clone()).style_when(by_exchange, |s| s.hidden()))
        .child(choice_row(&tab, &SPAN).style_when(by_exchange, |s| s.hidden()))
        .child(choice_row(&tab, &PERIOD).style_when(over_time, |s| s.hidden()))
        .child(choice_row(&tab, &COUNT).style_when(named, |s| s.hidden()))
        .child(assets_row(tab.clone()))
        .child(choice_row(&tab, &ORDER));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Funding Heatmap settings",
        close,
        body,
    )
}

/// "Link Color": the link color the widget is linked to, or none.
fn link_row(tab: TabContext<HeatSettings>) -> View {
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

/// "Exchange": the exchanges with funding statistics, and the one saved
/// whether it has them or not, so the select names it.
fn exchange_row(session: &Rc<Heat>, tab: TabContext<HeatSettings>) -> View {
    let (saved, offered) = (tab.settings, session.offered);
    let select = ui::compact_dropdown(
        move || {
            let current = saved.with(|settings| settings.exchange().to_owned());
            let mut ids: Vec<String> = offered.with(|offered| (**offered).clone());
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

/// "Named Coins": the coins shown in place of those that trade most, typed
/// apart by commas. Enter or leaving the field saves what is typed, and the
/// field then shows the coins as they were read.
fn assets_row(tab: TabContext<HeatSettings>) -> View {
    let saved = tab.settings;
    let shown = computed(move || saved.with(HeatSettings::assets_text));
    let draft = signal(shown.get_untracked());
    effect(move || draft.set(shown.get()));
    let commit = move || {
        let typed = draft.get_untracked();
        tab.save(&saved.get_untracked().with_assets_text(&typed));
        draft.set(shown.get_untracked());
    };
    let (submit, blur) = (commit.clone(), commit);
    let field = ui::text_field(draft)
        .w(px(170.0))
        .h(px(24.0))
        .flex_none()
        .px(px(6.0))
        .text_size(px(11.0))
        .bg(theme::SURFACE)
        .border_1()
        .border_color(theme::BORDER)
        .hover(|s| s.border_color(theme::TEXT_FAINT))
        .focus(|s| s.border_color(theme::ACCENT))
        .placeholder("BTC, ETH, SOL")
        .label("Named Coins")
        .hint("Coins apart by commas; empty for those that trade most")
        .test_id("funding-heatmap-assets")
        .on_submit(move |_: &str| submit())
        .on_blur(blur);
    ui::label_edge_row("Named Coins").child(field)
}
