//! The Futures Curve's settings panel, which the pane's gear opens for the
//! active tab; every change is saved in the tab record at once.
//!
//! - Margin: every contract, or only those that settle in a dollar or in the
//!   coin.
//! - Min days on line: how many days a contract has left at the fewest to be
//!   on the plot.
//! - Exchanges: each with dated futures, checked while it is taken in.
//! - Columns: each that can be hidden, checked while it shows.
//!
//! The coin is the badge's over the plot.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::CurveSession,
    settings::{Column, CurveSettings, MARGIN, MIN_DAYS},
};
use crate::{
    data::ferris::Venue,
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            LogoStyle,
            choice::choice_row,
            exchange_logo, number_field,
            table::columns::{ColumnChoice, column_list},
        },
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
/// How an exchange's row draws its logo.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> Overlay {
    let saved = tab.settings;
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(choice_row(tab, &MARGIN))
        .child(days_row(tab.clone()));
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
        .test_id("futures-curve-settings")
        .flex_col()
        .child(options)
        .child(exchanges(session, tab))
        .child(columns);
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Futures Curve settings",
        close,
        body,
    )
}

/// "Min days on line": how many days a contract on the plot has left at the
/// fewest.
fn days_row(tab: TabContext<CurveSettings>) -> View {
    let saved = tab.settings;
    let field = number_field(
        move || saved.with(CurveSettings::min_days),
        MIN_DAYS,
        1,
        move |next| tab.save(&saved.get_untracked().with_min_days(next)),
    )
    .label("Min days on line")
    .hint("A small basis is a large one a year days before expiry")
    .test_id("futures-curve-min-days");
    ui::label_edge_row("Min days on line").child(field)
}

/// "Exchanges": a checked row each.
fn exchanges(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> View {
    let (saved, venues, tab) = (tab.settings, session.venues, tab.clone());
    let rows = dynamic(move || {
        let venues = venues.get().unwrap_or_default();
        venues
            .iter()
            .filter_map(|id| Venue::listed(id))
            .map(|venue| {
                let (tab, id) = (tab.clone(), venue.id);
                let taken =
                    move || saved.with(|settings| !settings.excluded().iter().any(|out| out == id));
                ui::icon_check_row(
                    exchange_logo(id, LOGO),
                    venue.name,
                    taken,
                    || false,
                    move || {
                        let on = !untracked(taken);
                        tab.save(&saved.get_untracked().with_venue(id, on));
                    },
                )
            })
            .collect::<Vec<_>>()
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
                .child(text("Exchanges")),
        )
        .child(rows)
}
