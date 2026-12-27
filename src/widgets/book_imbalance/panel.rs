//! The Book Imbalance's settings panel, below the pane's gear for the
//! active tab; every change is saved in the tab record at once.
//!
//! - Band, Book depth and Refresh: a row each, its name on the left and
//!   its select on the right, as every widget's panel has them.
//! - A strip saying what a figure with `+` means, and what Book depth does
//!   about it.
//!
//! The markets are not here: the table adds, changes and removes them.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::settings::{Band, BookImbalanceSettings, DEPTHS, REFRESHES, refresh_label};
use crate::{
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::access::{Voice, strip},
    },
};

/// The width of a widget's settings panel.
const PANEL_WIDTH: Points = px(340.0);
/// What the panel says of the depths.
const FLOORS: &str = "A book is loaded to a number of levels, not out to a price. Where it ends \
                      before a band's edge, the depth shown is a floor and has + after it. More \
                      levels reach further, and stream more. Hyperliquid's few levels go \
                      on in ones it groups by price.";

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: TabContext<BookImbalanceSettings>) -> Overlay {
    let options = view()
        .w_full()
        .flex_col()
        .py(px(4.0))
        .child(band(tab.clone()))
        .child(depth(tab.clone()))
        .child(refresh(tab.clone()));
    let body = view()
        .test_id("book-imbalance-settings")
        .flex_col()
        .child(options)
        .child(
            strip(FLOORS, Voice::Plain)
                .border_t_1()
                .border_color(theme::BORDER),
        );
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Book Imbalance settings",
        close,
        body,
    )
}

/// "Band": the band the bar and the quote depth are measured in, and the
/// one a narrow pane keeps.
fn band(tab: TabContext<BookImbalanceSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(BookImbalanceSettings::band));
    ui::label_edge_row("Band").child(ui::compact_dropdown(
        || {
            Band::ALL
                .into_iter()
                .map(|band| SelectItem::new(band.id(), band.label()))
                .collect()
        },
        move || SharedString::from(chosen.get().id()),
        move || chosen.get().label().to_owned(),
        move |picked| {
            if let Some(band) = Band::from_id(picked) {
                tab.save(&saved.get_untracked().with_band(band));
            }
        },
        "Band",
    ))
}

/// "Book depth": the levels a side asked of each book.
fn depth(tab: TabContext<BookImbalanceSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(BookImbalanceSettings::depth));
    ui::label_edge_row("Book depth").child(ui::compact_dropdown(
        || {
            DEPTHS
                .into_iter()
                .map(|depth| SelectItem::new(depth.to_string(), format!("{depth} levels")))
                .collect()
        },
        move || SharedString::from(chosen.get().to_string()),
        move || format!("{} levels", chosen.get()),
        move |picked| {
            if let Ok(depth) = picked.parse::<u16>() {
                tab.save(&saved.get_untracked().with_depth(depth));
            }
        },
        "Book depth",
    ))
}

/// "Refresh": the least time between two repaints the books cause.
fn refresh(tab: TabContext<BookImbalanceSettings>) -> View {
    let saved = tab.settings;
    let chosen = computed(move || saved.with(BookImbalanceSettings::refresh));
    ui::label_edge_row("Refresh").child(ui::compact_dropdown(
        || {
            REFRESHES
                .into_iter()
                .map(|ms| SelectItem::new(ms.to_string(), refresh_label(ms)))
                .collect()
        },
        move || SharedString::from(chosen.get().to_string()),
        move || refresh_label(chosen.get()),
        move |picked| {
            if let Ok(ms) = picked.parse::<u16>() {
                tab.save(&saved.get_untracked().with_refresh(ms));
            }
        },
        "Refresh",
    ))
}
