//! The DeFi Protocols' view, a column of full-width blocks:
//!
//! - its bar: the search field, which fills it, then the category select;
//! - what is to be said of the list, as strips hidden while there is
//!   nothing to say: that it is loading or searching, in muted text; that
//!   DefiLlama is not answering, or that a request failed, as a warning;
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press, over a virtualized list of rows. A name has its
//!   token's symbol after it;
//! - its strip: how many protocols show of how many match and when the
//!   data is from, then the credit DefiLlama asks for.

use std::{borrow::Cow, rc::Rc};

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::{self, DefiProtocolsSession},
    settings::{Column, DefiProtocolsSettings},
};
use crate::{
    data::ferris::defillama::{Protocols, SOURCE_URL},
    format,
    shell::clock::{Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when, warning},
            books::quick_select,
            request, source_credit,
            table::{self, Extra, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "defi-protocols";
/// The strip under the table: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// The category select's width in the bar.
const SELECT_WIDTH: f32 = 180.0;
/// The category select's choice of every category (no category is named
/// so).
const EVERY: &str = "*";

/// What the strip under the table says of `list`: how many protocols show
/// (of how many match, when more do), and when Ferris got them, on the
/// clock `prefs` set.
pub(super) fn summary(list: &Protocols, prefs: ClockPrefs) -> String {
    let count = |count: usize| format::grouped(count as f64, 0);
    let shown = list.protocols.len();
    let mut summary = match (shown, list.total) {
        (1, 1) => "1 protocol".to_owned(),
        (shown, total) if total > shown => {
            format!("{} of {} protocols", count(shown), count(total))
        }
        (shown, _) => format!("{} protocols", count(shown)),
    };
    if let Some(at) = request::as_of(&list.credit, prefs) {
        summary.push_str(" · ");
        summary.push_str(&at);
    }
    summary
}

/// The DeFi Protocols of `session`, as its tab's settings say.
pub(super) fn protocols_view(
    session: &Rc<DefiProtocolsSession>,
    tab: &TabContext<DefiProtocolsSettings>,
) -> View {
    let (standing, saved, typed) = (session.standing, tab.settings, session.search);
    let waiting = session.note;
    let search = ui::text_field(typed)
        .placeholder("Search protocols…")
        .label("Search protocols")
        .test_id(&format!("{ID}-search"))
        .flex_1();
    let rows = Shown {
        id: ID,
        label: "Protocols",
        scrollbar: "Scroll protocols",
        table: session.table,
        standing,
        says: ["", "", "No protocols match."],
    }
    .view(
        tab,
        // Another category starts at the top, as a new search does.
        move || {
            saved.with(|_| ());
            typed.with(|_| ());
        },
        |listed, column| session::cell_of(listed.rank, listed.row, column),
        |column, _| match column {
            // The token's symbol; a protocol with no token has none.
            Column::Name => Extra::After(|row| row.symbol.as_deref().map(Cow::Borrowed)),
            _ => Extra::None,
        },
    );

    table::frame(ID)
        .child(
            table::bar()
                .child(search)
                .child(category_select(session, tab)),
        )
        .child(strip_when(
            move || waiting.get().map(str::to_owned),
            Voice::Plain,
        ))
        .child(
            warning(move || standing.with(|standing| standing.warning(&session::WORDS, "list")))
                .test_id(&format!("{ID}-warning")),
        )
        .child(rows)
        .child(strip(session))
}

/// The bar's category select: "Category", then the one listed ("All" for
/// every one), which opens the list of them. It offers every category a
/// list has named so far, and the one listed whether or not one has.
fn category_select(
    session: &Rc<DefiProtocolsSession>,
    tab: &TabContext<DefiProtocolsSettings>,
) -> impl IntoElement + use<> {
    let (saved, tab, known) = (tab.settings, tab.clone(), session.categories);
    let listed = computed(move || saved.with(|settings| settings.category().map(str::to_owned)));
    let shown = text(move || listed.get().unwrap_or_else(|| "All".to_owned()))
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .truncate();
    quick_select(
        "Category",
        SELECT_WIDTH,
        shown,
        move || {
            let (known, listed) = (known.get(), listed.get());
            let unknown = listed.filter(|listed| !known.contains(listed));
            std::iter::once(SelectItem::new(EVERY, "All"))
                .chain(
                    unknown
                        .iter()
                        .chain(&known)
                        .map(|category| SelectItem::new(category.clone(), category.clone())),
                )
                .collect()
        },
        move || SharedString::from(listed.get().unwrap_or_else(|| EVERY.to_owned())),
        move |picked| {
            let category = (picked != EVERY).then_some(picked);
            tab.save(&saved.get_untracked().with_category(category));
        },
    )
}

/// The strip under the table: what shows of what matches and when it is
/// from, which takes what room there is, then DefiLlama's credit.
fn strip(session: &Rc<DefiProtocolsSession>) -> View {
    let table = session.table;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table.with(|table| {
            table
                .0
                .list
                .as_deref()
                .map(|list| summary(list, prefs))
                .unwrap_or_default()
        })
    };
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || SOURCE_URL.to_owned(),
                |list| list.credit.source_url.clone(),
            )
        })
    };
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_color(theme::TEXT_MUTED)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .test_id(&format!("{ID}-summary"))
                .child(text(says).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(source_credit("DefiLlama", page).test_id(&format!("{ID}-credit")))
}
