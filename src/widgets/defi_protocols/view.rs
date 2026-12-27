//! The DeFi Protocols' view, a column of full-width blocks:
//!
//! - its bar: the list's select (the protocols, the chains), the search
//!   field of the one shown, which fills it, and for the protocols the
//!   chain they are narrowed to, with a × that lists every chain's, and the
//!   category select;
//! - what is to be said of the list, as strips hidden while there is
//!   nothing to say: that it is loading or searching, in muted text; that
//!   DefiLlama is not answering, or that a request failed, as a warning;
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press, over a virtualized list of rows. A name has its
//!   token's symbol after it. A press on a chain lists its protocols;
//! - its strip: how many rows show of how many match and when the data is
//!   from, then the credit DefiLlama asks for.

use std::{borrow::Cow, rc::Rc};

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::{self, DefiProtocolsSession},
    settings::{ChainColumn, Column, DefiProtocolsSettings, LIST, List},
};
use crate::{
    data::ferris::{
        Credit,
        defillama::{Chain, Chains, Protocols, SOURCE_URL},
    },
    format,
    shell::clock::{Clock, ClockPrefs},
    theme,
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{
            Shared,
            access::{Voice, strip_when, warning},
            books::{NARROW, fitted_select},
            choice::fitted_choice_select,
            credit_strip, request,
            request::Standing,
            source_credit, strip_cell,
            table::{self, Extra, RowPress, Rows, Shown, Table},
        },
    },
};

/// What its test ids start with.
const ID: &str = "defi-protocols";
/// How wide a cell of the bar is, and how wide in a pane of [`NARROW`] points
/// or less, where the selects show no name and the search keeps some room.
type Wide = (f32, f32);
/// The list's and the category's select, and the most a chain's name takes.
const LIST_WIDTH: Wide = (120.0, 80.0);
const CHAIN_WIDTH: Wide = (120.0, 56.0);
const SELECT_WIDTH: Wide = (180.0, 84.0);
/// The category select's choice of every category (no category is named
/// so).
const EVERY: &str = "*";

/// Which of its widths a cell of the bar has (tracked).
fn fitting((wide, slim): Wide, narrow: Memo<bool>) -> f32 {
    if narrow.get() { slim } else { wide }
}

/// `shown` of `total` rows, counted as `one` or `several`.
fn counted(shown: usize, total: usize, one: &str, several: &str) -> String {
    let count = |count: usize| format::grouped(count as f64, 0);
    match (shown, total) {
        (1, 1) => format!("1 {one}"),
        (shown, total) if total > shown => {
            format!("{} of {} {several}", count(shown), count(total))
        }
        (shown, _) => format!("{} {several}", count(shown)),
    }
}

/// What the strip under the table says of `list`, the protocols on `chain`
/// where they are narrowed to one: how many show (of how many match, when
/// more do), and when Ferris got them, on the clock `prefs` set.
pub(super) fn summary(list: &Protocols, chain: Option<&str>, prefs: ClockPrefs) -> String {
    let shown = list.protocols.len();
    let mut summary = counted(shown, list.total, "protocol", "protocols");
    if let Some(chain) = chain {
        // The list has no figure of a protocol on one chain alone.
        summary.push_str(&format!(" on {chain} · TVL on all their chains"));
    }
    dated(summary, &list.credit, prefs)
}

/// The same of the chains, of which `shown` match the search.
pub(super) fn chains_summary(shown: usize, list: &Chains, prefs: ClockPrefs) -> String {
    let summary = counted(shown, list.chains.len(), "chain", "chains");
    dated(summary, &list.credit, prefs)
}

fn dated(mut summary: String, credit: &Credit, prefs: ClockPrefs) -> String {
    if let Some(at) = request::as_of(credit, prefs) {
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
    let saved = tab.settings;
    let listed = computed(move || saved.with(DefiProtocolsSettings::list));
    let width = signal(f32::INFINITY);
    let narrow = computed(move || width.get() <= NARROW);
    // A search of its own for each list, so what found a chain does not
    // narrow its protocols.
    let search = |typed, list: List, placeholder: &'static str, label: &'static str| {
        ui::text_field(typed)
            .placeholder(placeholder)
            .label(label)
            .flex_1()
            .min_w(px(0.0))
            .border_l_1()
            .border_color(theme::BORDER)
            .style_when(move || listed.get() != list, |s| s.hidden())
    };
    let list = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || {
            Some(match listed.get() {
                List::Protocols => protocols(&session, &tab),
                List::Chains => chains(&session, &tab),
            })
        })
    };
    table::frame(ID)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(
            table::bar()
                .child(fitted_choice_select(
                    tab,
                    &LIST,
                    move || fitting(LIST_WIDTH, narrow),
                    move || !narrow.get(),
                ))
                .child(
                    search(
                        session.search,
                        List::Protocols,
                        "Search protocols…",
                        "Search protocols",
                    )
                    .test_id(&format!("{ID}-search")),
                )
                .child(
                    search(
                        session.chains.search,
                        List::Chains,
                        "Search chains…",
                        "Search chains",
                    )
                    .test_id(&format!("{ID}-chains-search")),
                )
                .child(chain_cell(tab, narrow))
                .child(
                    view()
                        .h_full()
                        .flex_none()
                        .style_when(move || listed.get() != List::Protocols, |s| s.hidden())
                        .child(category_select(session, tab, narrow)),
                ),
        )
        .child(list)
}

/// The protocols, under what is to be said of them, over their strip.
fn protocols(session: &Rc<DefiProtocolsSession>, tab: &TabContext<DefiProtocolsSettings>) -> View {
    let (standing, saved, typed) = (session.standing, tab.settings, session.search);
    let waiting = session.note;
    let rows = Shown {
        id: ID,
        label: "Protocols",
        scrollbar: "Scroll protocols",
        table: session.table,
        standing,
        says: ["", "", "No protocols match."],
        press: None,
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
    board(
        move || waiting.get().map(str::to_owned),
        move || standing.with(|standing| standing.warning(&session::WORDS, "list")),
        rows,
        strip(
            session.table,
            |list| &list.credit,
            move |_, list, prefs| saved.with(|settings| summary(list, settings.chain(), prefs)),
        ),
    )
}

/// The chains, in the same way.
fn chains(session: &Rc<DefiProtocolsSession>, tab: &TabContext<DefiProtocolsSettings>) -> View {
    let board_of = &session.chains;
    let (standing, trouble, typed) = (board_of.standing, board_of.trouble, board_of.search);
    let order = tab.project(
        DefiProtocolsSettings::chains,
        DefiProtocolsSettings::with_chains,
    );
    let rows = Shown {
        id: "defi-chains",
        label: "Chains",
        scrollbar: "Scroll chains",
        table: board_of.table,
        standing,
        says: ["", "", "No chains match."],
        press: Some(opens(session, tab)),
    }
    .view(
        &order,
        move || typed.with(|_| ()),
        |listed, column| session::chain_cell(listed.rank, listed.row, column),
        |column, _| match column {
            ChainColumn::Name => Extra::After(|row| row.symbol.as_deref().map(Cow::Borrowed)),
            _ => Extra::None,
        },
    );
    board(
        move || (standing.get() == Standing::Loading).then(|| "Loading chains…".to_owned()),
        move || trouble.get(),
        rows,
        strip(
            board_of.table,
            |list| &list.credit,
            |table, list, prefs| chains_summary(table.len(), list, prefs),
        ),
    )
}

/// A press on a chain lists its protocols: every one, whatever category or
/// search the protocols were narrowed to before.
fn opens(
    session: &Rc<DefiProtocolsSession>,
    tab: &TabContext<DefiProtocolsSettings>,
) -> RowPress<Chain> {
    let (typed, tab) = (session.search, tab.clone());
    RowPress {
        chosen: None,
        offered: Box::new(|_| true),
        press: Box::new(move |chain| {
            typed.set(String::new());
            let settings = tab.settings.get_untracked();
            tab.save(
                &settings
                    .with_list(List::Protocols)
                    .with_category(None)
                    .with_chain(Some(&chain.name)),
            );
        }),
    }
}

/// A list's rows under what is to be said of it, over its strip.
fn board(
    note: impl Fn() -> Option<String> + 'static,
    trouble: impl Fn() -> Option<String> + 'static,
    rows: View,
    strip: View,
) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(strip_when(note, Voice::Plain))
        .child(warning(trouble).test_id(&format!("{ID}-warning")))
        .child(rows)
        .child(strip)
}

/// The bar's cell of the chain the protocols are narrowed to, with the ×
/// that lists every chain's again; hidden while there is none.
fn chain_cell(tab: &TabContext<DefiProtocolsSettings>, narrow: Memo<bool>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let chain = computed(move || {
        saved.with(|settings| {
            (settings.list() == List::Protocols)
                .then(|| settings.chain().map(str::to_owned))
                .flatten()
        })
    });
    let named = move || chain.get().unwrap_or_default();
    view()
        .h_full()
        .flex_none()
        .flex_row()
        .border_l_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-chain"))
        .style_when(move || chain.with(Option::is_none), |s| s.hidden())
        .child(
            view()
                .h_full()
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(theme::ACCENT)
                .tooltip(ui::hint(move || {
                    format!("Only the protocols on {}", named())
                }))
                // Cut at a width of its own: the cell is as wide as its name.
                .child(
                    text(named)
                        .max_w(move || px(fitting(CHAIN_WIDTH, narrow)))
                        .truncate(),
                ),
        )
        .child(
            ui::button("×", Tone::Quiet)
                .flex_none()
                .border_l_1()
                .border_color(theme::BORDER)
                .label("List every chain's protocols")
                .test_id(&format!("{ID}-chain-clear"))
                .on_press(move || tab.save(&saved.get_untracked().with_chain(None))),
        )
}

/// The bar's category select: "Category", then the one listed ("All" for
/// every one), which opens the list of them. It offers every category a
/// list has named so far, and the one listed whether or not one has.
fn category_select(
    session: &Rc<DefiProtocolsSession>,
    tab: &TabContext<DefiProtocolsSettings>,
    narrow: Memo<bool>,
) -> impl IntoElement + use<> {
    let (saved, tab, known) = (tab.settings, tab.clone(), session.categories);
    let listed = computed(move || saved.with(|settings| settings.category().map(str::to_owned)));
    let shown = text(move || listed.get().unwrap_or_else(|| "All".to_owned()))
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .truncate();
    fitted_select(
        "Category",
        move || fitting(SELECT_WIDTH, narrow),
        move || !narrow.get(),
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

/// The strip under a `table`: what `says` tells of it and of its list, which
/// takes what room there is, then DefiLlama's credit.
fn strip<L: Rows>(
    table: Signal<Shared<Table<L>>>,
    credit: fn(&L) -> &Credit,
    says: impl Fn(&Table<L>, &L, ClockPrefs) -> String + 'static,
) -> View {
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| says(&table.0, list, prefs))
                .unwrap_or_default()
        })
    };
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || SOURCE_URL.to_owned(),
                |list| credit(list).source_url.clone(),
            )
        })
    };
    credit_strip(
        strip_cell(text(says).tabular_nums()).test_id(&format!("{ID}-summary")),
        source_credit("DefiLlama", page).test_id(&format!("{ID}-credit")),
    )
}
