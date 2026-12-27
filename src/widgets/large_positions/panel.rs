//! The Large Positions' settings panel, which the pane's gear opens for the
//! active tab; every change is saved in the tab record at once.
//!
//! - View: what the table is of, which the widget's own bar picks too;
//! - Worth at least: the least a position, or a change, is worth;
//! - Link Color: where a press on a row sends its market;
//! - Exchanges: whose wallets show; the last one cannot be unchecked. Jupiter
//!   is among them where Lattice's server counts it;
//! - Columns: those of the table that shows.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::LargeSession,
    settings::{
        Arrangement, ChangeColumn, LEAST, LIST, LargePositionsSettings, List, PositionColumn,
    },
};
use crate::{
    exchanges,
    link::LinkColor,
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            LogoStyle,
            choice::choice_row,
            exchange_logo,
            table::{
                self,
                columns::{Arranged, ColumnChoice, column_list},
            },
        },
        liquidation_map::session::offered,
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
pub(super) fn panel(
    session: &Rc<LargeSession>,
    tab: &TabContext<LargePositionsSettings>,
) -> Overlay {
    let saved = tab.settings;
    let list = computed(move || saved.with(LargePositionsSettings::list));
    let columns = {
        let tab = tab.clone();
        dynamic(move || {
            Some(match list.get() {
                List::Positions => columns::<PositionColumn>(
                    &tab,
                    LargePositionsSettings::positions,
                    LargePositionsSettings::with_positions,
                ),
                List::Changes => columns::<ChangeColumn>(
                    &tab,
                    LargePositionsSettings::changes,
                    LargePositionsSettings::with_changes,
                ),
            })
        })
    };
    let body = view()
        .test_id("large-positions-settings")
        .flex_col()
        .child(
            view()
                .flex_col()
                .py(px(4.0))
                .child(choice_row(tab, &LIST))
                .child(choice_row(tab, &LEAST))
                .child(link_row(tab.clone())),
        )
        .child(venues(session, tab.clone()))
        .child(
            view()
                .flex_col()
                .border_t_1()
                .border_color(theme::BORDER)
                .child(columns),
        );
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Large Positions settings",
        close,
        body,
    )
}

/// The columns of the table whose arrangement `read` finds in the settings
/// and `write` puts there.
fn columns<C: table::Column + Arranged + std::fmt::Debug>(
    tab: &TabContext<LargePositionsSettings>,
    read: fn(&LargePositionsSettings) -> &Arrangement<C>,
    write: fn(LargePositionsSettings, Arrangement<C>) -> LargePositionsSettings,
) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    column_list(
        ColumnChoice::<C>::offered(),
        move |column| saved.with(|settings| read(settings).shows(column)),
        move |column| saved.with(|settings| read(settings).toggled(column).is_none()),
        move |column| {
            let settings = saved.get_untracked();
            if let Some(next) = read(&settings).toggled(column) {
                tab.save(&write(settings, next));
            }
        },
    )
}

/// "Link Color": the link color the rows' markets are sent to, or none.
fn link_row(tab: TabContext<LargePositionsSettings>) -> View {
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

/// "Exchanges": a checked row each.
fn venues(session: &Rc<LargeSession>, tab: TabContext<LargePositionsSettings>) -> View {
    let (saved, census) = (tab.settings, session.census);
    let listed = computed(move || {
        let offered = census.with(|census| offered(census.as_ref().map(|census| &*census.0)));
        // One that is shown can be taken out, counted or not.
        let shown = saved.with(|settings| settings.venues().to_vec());
        let others = shown.into_iter().filter(|venue| !offered.contains(venue));
        let others: Vec<_> = others.collect();
        offered.into_iter().chain(others).collect::<Vec<_>>()
    });
    let rows = each(
        move || listed.get(),
        |venue: &&'static str| *venue,
        move |venue, _| {
            let (venue, tab) = (venue.get_untracked(), tab.clone());
            let shows = move || saved.with(|settings| settings.venues().contains(&venue));
            let last = move || shows() && saved.with(|settings| settings.venues().len() == 1);
            ui::icon_check_row(
                exchange_logo(venue, LOGO),
                exchanges::display_name(venue),
                shows,
                last,
                move || tab.save(&saved.get_untracked().toggled(venue)),
            )
            .test_id(&format!("large-positions-venue-{venue}"))
        },
    );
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
                .child(text("Exchanges")),
        )
        .child(rows)
}
