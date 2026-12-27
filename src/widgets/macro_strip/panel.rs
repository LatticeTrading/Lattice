//! The Macro Strip's settings panel, which the pane's gear opens for the
//! active tab; every change is saved in the tab record at once.
//!
//! - Its cells, as flush lines at its top: a series' name, the buttons that
//!   move it a place, and × to take it out, which takes no press on the
//!   last one; a long list of them scrolls; then the row that adds one, which opens the catalog's picker
//!   ([`Picker`]) and says how many of the most there are.
//! - Change since: how long ago the cells are compared with.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{MacroStripSession, name_of},
    settings::{CHANGE, MOST, MacroStripSettings},
};
use crate::{
    data::ferris::series::SeriesInfo,
    theme,
    ui::{self, Side, Tone},
    widgets::{
        TabContext,
        common::{
            choice::choice_row,
            search_picker::{Found, Line, Picker, Search},
        },
    },
};

/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);
const LINE_HEIGHT: Points = px(28.0);
/// How many cells the panel lists before they scroll, so that a long strip's
/// settings still fit the window.
const LISTED: usize = 12;

impl From<SeriesInfo> for Line<String> {
    fn from(series: SeriesInfo) -> Self {
        Self {
            key: series.id,
            name: series.name,
            note: series.source.name,
            figure: None,
            exchange: None,
        }
    }
}

/// The settings panel of the widget's tab, below the pane's gear.
pub(super) fn panel(
    session: &Rc<MacroStripSession>,
    tab: &TabContext<MacroStripSettings>,
) -> Overlay {
    let saved = tab.settings;
    let cells = computed(move || saved.with(MacroStripSettings::cells));
    let lines = {
        let (session, tab) = (session.clone(), tab.clone());
        view()
            .flex_col()
            .role(AccessibilityRole::List)
            .label("Cells")
            .child(each(
                move || cells.get(),
                String::clone,
                move |id, _| line(id.get_untracked(), cells, &session, &tab),
            ))
    };
    let lines = scroll()
        .w_full()
        .flex_none()
        .h(move || px(cells.with(Vec::len).min(LISTED) as f32 * LINE_HEIGHT.0))
        .child(lines);
    let body = view()
        .test_id("macro-strip-settings")
        .flex_col()
        .child(lines)
        .child(add_row(session, tab, cells))
        .child(
            view()
                .flex_col()
                .py(px(4.0))
                .child(choice_row(tab, &CHANGE)),
        );
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        "Macro Strip settings",
        close,
        body,
    )
}

/// The line of the cell `id`: its series' name, then what moves it and
/// takes it out at the line's far edge.
fn line(
    id: String,
    cells: Memo<Vec<String>>,
    session: &Rc<MacroStripSession>,
    tab: &TabContext<MacroStripSettings>,
) -> View {
    let (saved, latest) = (tab.settings, session.latest);
    let name = {
        let id = id.clone();
        computed(move || latest.with(|latest| name_of(&latest.0, &id)))
    };
    let button = |mark: &'static str, does: &'static str, what: &str| {
        ui::button(mark, Tone::Quiet)
            .flex_none()
            .border_l_1()
            .border_color(theme::BORDER)
            .label(move || format!("{does} {}", name.get()))
            .test_id(&format!("macro-strip-{what}-{id}"))
    };
    let moves = |later: bool| {
        let (tab, own) = (tab.clone(), id.clone());
        let edge = id.clone();
        let (mark, does, what) = if later {
            ("▾", "Move later:", "later")
        } else {
            ("▴", "Move earlier:", "earlier")
        };
        button(mark, does, what)
            .disabled(move || {
                cells.with(|cells| {
                    let edge_cell = if later { cells.last() } else { cells.first() };
                    edge_cell == Some(&edge)
                })
            })
            .on_press(move || tab.save(&saved.get_untracked().moved(&own, later)))
    };
    let remove = {
        let (tab, own) = (tab.clone(), id.clone());
        button("×", "Remove", "remove")
            .disabled(move || cells.with(Vec::len) == 1)
            .on_press(move || tab.save(&saved.get_untracked().without(&own)))
    };
    view()
        .h(LINE_HEIGHT)
        .w_full()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(
            text(move || name.get())
                .flex_1()
                .min_w(px(0.0))
                .px(px(10.0))
                .truncate(),
        )
        .child(moves(false))
        .child(moves(true))
        .child(remove)
}

/// The row that adds a cell, with how many there are at its far edge, and
/// the picker it opens below itself.
fn add_row(
    session: &Rc<MacroStripSession>,
    tab: &TabContext<MacroStripSettings>,
    cells: Memo<Vec<String>>,
) -> View {
    let Search {
        open,
        text: typed,
        found,
    } = session.search;
    // The picker is the panel's: one closed under it is not open the next
    // time.
    cleanup(move || {
        open.try_set(false);
    });
    let anchor = element_ref();
    let tab = tab.clone();
    let picker = move || {
        let picker = Picker {
            id: "macro-strip",
            title: "Series",
            placeholder: "Search series…",
            label: "Search series",
            open,
            text: typed,
            current: computed(String::new),
            // Only those with no cell yet.
            choices: computed(move || {
                let mut choices = found.with(Found::choices);
                cells.with(|cells| choices.retain(|series| !cells.contains(&series.id)));
                choices
            }),
        };
        let said = move || found.with(|found| found.said("No series found."));
        let tab = tab.clone();
        picker.panel(&anchor, said, move |id: &String| {
            tab.save(&tab.settings.get_untracked().with(id));
        })
    };
    ui::button("Add series", Tone::Normal)
        .element_ref(&anchor)
        // A row and the line under it.
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .justify_between()
        .border_b_1()
        .border_color(theme::BORDER)
        .label("Add a series")
        .test_id("macro-strip-add")
        .accessibility_state(move || AccessibilityState {
            has_popup: true,
            expanded: Some(open.get()),
            ..Default::default()
        })
        .disabled(move || cells.with(Vec::len) >= MOST)
        .on_press(move || open.set(!open.get_untracked()))
        .child(
            text(move || format!("{} of {MOST}", cells.with(Vec::len)))
                .text_color(theme::TEXT_FAINT),
        )
        .child(dynamic(move || open.get().then(&picker)))
}
