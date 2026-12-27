//! The Unusual Activity's settings panel, which the pane's gear opens for the
//! active tab; every change is saved in the tab record at once.
//!
//! - Exchange: one, or all;
//! - Least open interest: a market with less, or one that does not say, is
//!   left out;
//! - Notify from: how many times its usual a row is told of from;
//! - Watched: a checked row a measure. The last one stays.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{LEAST_OI, Measured, NOTIFY_FROM, UnusualSettings};
use crate::{
    data::ferris::{VENUES, Venue},
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::choice::{Choice, choice_row},
    },
};

/// A widget's settings panel's width.
const PANEL_WIDTH: Points = px(340.0);
/// What the select calls every exchange (none has the id).
const EVERY: &str = "*";

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<UnusualSettings>) -> Overlay {
    let options = view()
        .flex_col()
        .py(px(4.0))
        .child(exchange_row(tab.clone()))
        .child(choice_row(tab, &LEAST_OI))
        .child(choice_row(tab, &NOTIFY_FROM));
    let body = view()
        .test_id("unusual-activity-settings")
        .flex_col()
        .child(options)
        .child(measures(tab));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Unusual Activity settings",
        close,
        body,
    )
}

/// "Exchange": all, or one of those Lattice knows.
fn exchange_row(tab: TabContext<UnusualSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(|settings| settings.exchange().map(str::to_owned)));
    let label = move || {
        let venue = chosen.with(|id| Venue::listed(id.as_deref()?));
        venue.map_or("All", |venue| venue.name).to_owned()
    };
    ui::label_edge_row("Exchange").child(ui::compact_dropdown(
        || {
            let venues = VENUES.iter();
            std::iter::once(SelectItem::new(EVERY, "All"))
                .chain(venues.map(|venue| SelectItem::new(venue.id, venue.name)))
                .collect()
        },
        move || SharedString::from(chosen.get().unwrap_or_else(|| EVERY.to_owned())),
        label,
        move |picked| {
            let exchange = (picked != EVERY).then_some(picked);
            tab.save(&saved.get_untracked().with_exchange(exchange));
        },
        "Exchange",
    ))
}

/// "Watched": a checked row a measure.
fn measures(tab: &TabContext<UnusualSettings>) -> View {
    let saved = tab.settings;
    let rows = Measured::ALL.iter().map(|&measure| {
        let tab = tab.clone();
        ui::check_row(
            measure.label(),
            move || saved.with(|settings| settings.watches(measure)),
            move || saved.with(|settings| settings.toggled(measure).is_none()),
            move || {
                if let Some(next) = saved.get_untracked().toggled(measure) {
                    tab.save(&next);
                }
            },
        )
    });
    view()
        .flex_col()
        .pb(px(4.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .label("Watched")
        .child(
            view()
                .h(px(28.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .role(AccessibilityRole::Header)
                .child(text("Watched")),
        )
        .children(rows)
}
