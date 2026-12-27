//! The Macro Strip's view:
//!
//! - what is wrong with its cells, as a warning strip, hidden while nothing
//!   is;
//! - the cells in one row, as wide as the pane shares out and no narrower
//!   than [`CELL_WIDTH`], past which the row scrolls sideways. A cell is
//!   its series' name, what it reads, and how far that moved with the day it
//!   is of; its tooltip has the full name, what it was, the source and the
//!   notice the source asks for.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{MacroStripSession, UNSERVED, WORDS, name_of},
    settings::MacroStripSettings,
};
use crate::{
    data::ferris::series::{LatestSeries, NOT_FOUND},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::warning,
            choice::Choice,
            figures::{NONE, Sign},
            latest::{Since, change_of, day_of, find, value_of, written},
            request::Standing,
            stats::heading,
            table::frame,
        },
    },
};

const ID: &str = "macro-strip";
/// The narrowest a cell gets, which holds a change and a day, and the
/// tallest.
const CELL_WIDTH: f32 = 148.0;
const CELL_HEIGHT: f32 = 72.0;

/// What a cell shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cell {
    pub name: String,
    pub value: String,
    /// How far it moved, empty where that is not known.
    pub change: String,
    pub sign: Sign,
    /// The day it is of.
    pub day: String,
    /// Its source stopped answering: this is the last it gave.
    pub stale: bool,
    pub hint: String,
}

/// The cell of the series `id` among `latest`, compared with `since`.
pub(super) fn cell_of(
    latest: &[LatestSeries],
    id: &str,
    since: Since,
    standing: &Standing,
) -> Cell {
    let series = find(latest, id);
    let name = name_of(latest, id);
    let value = series.and_then(value_of);
    let point = series.and_then(|series| series.point);
    let (change, sign) = series
        .and_then(|series| change_of(series, since))
        .unwrap_or((String::new(), Sign::Flat));
    let stale = series.is_some_and(|series| series.stale);

    let mut hint = vec![match series.and_then(|series| series.name.as_deref()) {
        Some(own) if !own.is_empty() => own.to_owned(),
        _ => name.clone(),
    }];
    match (series, point) {
        (Some(series), Some(point)) => {
            hint.push(match series.before(since.days()) {
                Some(then) => format!(
                    "{} on {}, {} on {}",
                    value.as_deref().unwrap_or(NONE),
                    day_of(point),
                    written(series, then.value),
                    day_of(then),
                ),
                None => format!(
                    "{} on {}, nothing published {}",
                    value.as_deref().unwrap_or(NONE),
                    day_of(point),
                    since.label(),
                ),
            });
            if stale {
                hint.push("Its source is not answering: this is the last it gave.".to_owned());
            }
        }
        _ => hint.push(
            match standing {
                Standing::Loading => "Loading…",
                Standing::Missing => UNSERVED,
                _ if series.and_then(|series| series.error.as_deref()) == Some(NOT_FOUND) => {
                    "Lattice's server does not have this series."
                }
                _ => "Its source has given no value.",
            }
            .to_owned(),
        ),
    }
    if let Some(series) = series {
        hint.extend(source_of(series));
    }
    Cell {
        name,
        value: value.unwrap_or_else(|| NONE.to_owned()),
        change,
        sign,
        day: point.map(day_of).unwrap_or_default(),
        stale,
        hint: hint.join("\n"),
    }
}

/// Where `series` is from, in the words its source asks for, with the notice
/// the New York Fed wants beside its data
/// (<https://www.newyorkfed.org/privacy/termsofuse>).
fn source_of(series: &LatestSeries) -> Vec<String> {
    let source = &series.source;
    let credit = source.credit.as_deref().filter(|credit| !credit.is_empty());
    let mut said: Vec<String> = match credit {
        Some(credit) => vec![credit.to_owned()],
        None if source.name.is_empty() => Vec::new(),
        None => vec![format!("Data: {}", source.name)],
    };
    let of_new_york = [Some(source.name.as_str()), credit, source.page.as_deref()]
        .into_iter()
        .flatten()
        .any(|named| {
            let named = named.to_lowercase();
            ["new york fed", "newyorkfed", "bank of new york"]
                .iter()
                .any(|bank| named.contains(bank))
        });
    if of_new_york && !said.iter().any(|said| said.contains("Terms of Use")) {
        let name = series.name.as_deref().unwrap_or(&series.id);
        said.push(format!(
            "The {name} is subject to the Terms of Use posted at newyorkfed.org. The New York \
             Fed is not responsible for publication of the {name} by Lattice, does not sanction \
             or endorse any particular republication, and has no liability for your use."
        ));
    }
    said
}

/// The Macro Strip of `session`, as its tab's settings say.
pub(super) fn strip_view(
    session: &Rc<MacroStripSession>,
    tab: &TabContext<MacroStripSettings>,
) -> View {
    let (saved, standing) = (tab.settings, session.standing);
    let said = move || {
        standing.with(|standing| match standing {
            Standing::Missing => Some(UNSERVED.to_owned()),
            // Its own cell says which one is, and the others are fine.
            Standing::Stale => None,
            standing => standing.warning(&WORDS, "values"),
        })
    };
    let width = signal(0.0_f32);
    let row = {
        let session = session.clone();
        view()
            .w(move || {
                let cells = saved.with(|saved| saved.cells().len());
                px(width.get().max(cells as f32 * CELL_WIDTH))
            })
            .h_full()
            .flex_row()
            .role(AccessibilityRole::List)
            .label("Macro Strip")
            .child(each(
                move || saved.with(MacroStripSettings::cells),
                String::clone,
                move |id, _| cell(id.get_untracked(), &session, saved),
            ))
    };
    frame(ID)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(warning(said).test_id(&format!("{ID}-warning")))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .max_h(px(CELL_HEIGHT))
                .w_full()
                .relative()
                .border_b_1()
                .border_color(theme::BORDER)
                .child(scroll().horizontal().absolute().inset_0().child(row)),
        )
}

/// One cell.
fn cell(id: String, session: &Rc<MacroStripSession>, saved: Memo<MacroStripSettings>) -> View {
    let (latest, standing) = (session.latest, session.standing);
    let test_id = format!("{ID}-{id}");
    let cell = computed(move || {
        let since = saved.with(MacroStripSettings::change);
        standing.with(|standing| latest.with(|latest| cell_of(&latest.0, &id, since, standing)))
    });
    let read = move |part: fn(&Cell) -> &String| move || cell.with(|cell| part(cell).clone());
    view()
        .h_full()
        .flex_1()
        .min_w(px(CELL_WIDTH))
        .flex_col()
        .justify_center()
        .gap(px(3.0))
        .px(px(10.0))
        .border_r_1()
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Text)
        .label(move || cell.with(|cell| format!("{}: {} {}", cell.name, cell.value, cell.change)))
        .test_id(&test_id)
        .tooltip(ui::hint(read(|cell| &cell.hint)))
        .child(heading(read(|cell| &cell.name)))
        .child(
            view()
                .test_id(&format!("{test_id}-value"))
                .flex_row()
                .child(
                    text(read(|cell| &cell.value))
                        .min_w(px(0.0))
                        .truncate()
                        .tabular_nums()
                        .text_size(px(13.0))
                        .text_color(move || {
                            let quiet = cell.with(|cell| cell.stale || cell.value == NONE);
                            if quiet {
                                theme::TEXT_MUTED.get()
                            } else {
                                theme::TEXT.get()
                            }
                        }),
                ),
        )
        .child(
            view()
                .flex_row()
                .justify_between()
                .gap(px(8.0))
                .text_size(px(10.0))
                .child(
                    text(read(|cell| &cell.change))
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_color(move || cell.with(|cell| cell.sign.color())),
                )
                .child(
                    text(read(|cell| &cell.day))
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_color(theme::TEXT_FAINT),
                ),
        )
}
