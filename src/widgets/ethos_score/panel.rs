//! The Ethos Score's settings panel, each row a compact select or the
//! square checkbox:
//!
//! - Span: the stretch of history plotted;
//! - Style: a line, or the area under it filled;
//! - Show Levels: the lines at the scores where a level begins;
//! - Show Grid.
//!
//! The pane's gear opens it for the active tab; every change is saved in
//! the tab record at once. The span's badge over the plot picks the span
//! too, and the person's badge the person.

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    settings::{EthosScoreSettings, Style},
    view::span_label,
};
use crate::{
    data::ferris::ethos::Span,
    ui::{self, Side},
    widgets::TabContext,
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(tab: &TabContext<EthosScoreSettings>) -> Overlay {
    let saved = tab.settings;
    let span = {
        let tab = tab.clone();
        ui::compact_dropdown(
            || {
                Span::ALL
                    .iter()
                    .map(|span| SelectItem::new(span.id(), span_label(*span)))
                    .collect()
            },
            move || SharedString::from(saved.with(|settings| settings.span().id())),
            move || saved.with(|settings| span_label(settings.span()).to_owned()),
            move |id| {
                if let Some(span) = Span::from_id(id) {
                    tab.save(&saved.get_untracked().with_span(span));
                }
            },
            "Span",
        )
    };
    let style = {
        let tab = tab.clone();
        ui::compact_dropdown(
            || {
                Style::ALL
                    .iter()
                    .map(|style| SelectItem::new(style.id(), style.label()))
                    .collect()
            },
            move || SharedString::from(saved.with(|settings| settings.style().id())),
            move || saved.with(|settings| settings.style().label().to_owned()),
            move |id| {
                if let Some(style) = Style::from_id(id) {
                    tab.save(&saved.get_untracked().with_style(style));
                }
            },
            "Style",
        )
    };
    let levels = {
        let tab = tab.clone();
        ui::check_box(
            "Show Levels",
            move || saved.with(EthosScoreSettings::levels),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.levels();
                tab.save(&settings.with_levels(!shown));
            },
        )
    };
    let grid = {
        let tab = tab.clone();
        ui::check_box(
            "Show Grid",
            move || saved.with(EthosScoreSettings::grid),
            move || {
                let settings = saved.get_untracked();
                let shown = settings.grid();
                tab.save(&settings.with_grid(!shown));
            },
        )
    };
    let body = view()
        .test_id("ethos-score-settings")
        .flex_col()
        .py(px(4.0))
        .child(ui::label_edge_row("Span").child(span))
        .child(ui::label_edge_row("Style").child(style))
        .child(ui::label_edge_row("Show Levels").child(levels))
        .child(ui::label_edge_row("Show Grid").child(grid));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Ethos Score settings",
        close,
        body,
    )
}
