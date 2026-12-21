//! The Ethos Markets' view, a column of full-width blocks:
//!
//! - its bar: the search field, which fills it, then the unit select;
//! - what is to be said of the markets, as strips hidden while there is
//!   nothing to say: that they are loading, in muted text; that Ethos is
//!   not answering, or that a request failed, as a warning;
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press, over a virtualized list of rows. A person has their
//!   handle after their name;
//! - its strip: how many markets show, what every market holds and traded
//!   over the day and when the data is from, then Ethos's credit.

use std::{borrow::Cow, rc::Rc};

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    session::{self, EthosMarketsSession},
    settings::{Column, EthosMarketsSettings},
};
use crate::{
    data::ferris::ethos::{Markets, SITE_URL},
    shell::clock::{Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when, warning},
            books::quick_select,
            ethos::{self, CREDIT, Unit, amount_text},
            figures::NONE,
            request::{self, Standing},
            source_credit,
            table::{self, Extra, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "ethos-markets";
/// The strip under the table: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// The unit select's width in the bar.
const SELECT_WIDTH: f32 = 110.0;

/// What the strip under the table says of `list`, `shown` of whose markets
/// are listed: how many (of how many, when a search hides some), what
/// every market holds and traded over the day in `unit`, and when Ferris
/// got them, on the clock `prefs` set.
pub(super) fn summary(list: &Markets, shown: usize, unit: Unit, prefs: ClockPrefs) -> String {
    let all = list.markets.len();
    let mut parts = vec![match (shown, all) {
        (1, 1) => "1 market".to_owned(),
        (shown, all) if shown < all => format!("{shown} of {all} markets"),
        (_, all) => format!("{all} markets"),
    }];
    // WHUF is named with its figure; a dollar figure names itself.
    let amount = |amount: Option<f64>| match (amount_text(amount, unit, list.whuf_usd), unit) {
        (text, _) if text == NONE => None,
        (text, Unit::Whuf) => Some(format!("{text} WHUF")),
        (text, Unit::Usd) => Some(text),
    };
    if let Some(backing) = amount(list.backing) {
        parts.push(format!("{backing} backing"));
    }
    if let Some(volume) = amount(list.volume_24h) {
        parts.push(format!("{volume} 24h volume"));
    }
    parts.extend(request::as_of(&list.credit, prefs));
    parts.join(" · ")
}

/// The Ethos Markets of `session`, as its tab's settings say.
pub(super) fn markets_view(
    session: &Rc<EthosMarketsSession>,
    tab: &TabContext<EthosMarketsSettings>,
) -> View {
    let (standing, saved, typed) = (session.standing, tab.settings, session.search);
    let unit = computed(move || saved.with(EthosMarketsSettings::unit));
    let search = ui::text_field(typed)
        .placeholder("Search people…")
        .label("Search markets")
        .test_id(&format!("{ID}-search"))
        .flex_1();
    let rows = Shown {
        id: ID,
        label: "Markets",
        scrollbar: "Scroll markets",
        table: session.table,
        standing,
        says: ["", "", "No markets match."],
    }
    .view(
        tab,
        // A new search starts at the top, as another order does; another
        // unit leaves the rows where they are.
        move || typed.with(|_| ()),
        move |listed, column| {
            let rate = listed.list.whuf_usd;
            session::cell_of(listed.rank, listed.row, column, unit.get(), rate)
        },
        |column, _| match column {
            // Their handle; a market with no person has none.
            Column::Name => Extra::After(|market| {
                let handle = market.subject.as_ref()?.handle()?;
                Some(Cow::Owned(handle))
            }),
            _ => Extra::None,
        },
    );

    table::frame(ID)
        .child(table::bar().child(search).child(unit_select(tab)))
        .child(strip_when(
            move || (standing.get() == Standing::Loading).then(|| "Loading markets…".to_owned()),
            Voice::Plain,
        ))
        .child(
            warning(move || standing.with(|standing| standing.warning(&ethos::WORDS, "markets")))
                .test_id(&format!("{ID}-warning")),
        )
        .child(rows)
        .child(strip(session, unit))
}

/// The bar's unit select: "Unit", then the one amounts are counted in,
/// which opens the list of them.
fn unit_select(tab: &TabContext<EthosMarketsSettings>) -> impl IntoElement + use<> {
    let (saved, tab) = (tab.settings, tab.clone());
    let unit = move || saved.with(EthosMarketsSettings::unit);
    let shown = text(move || unit().label().to_owned())
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .truncate();
    quick_select(
        "Unit",
        SELECT_WIDTH,
        shown,
        || {
            Unit::ALL
                .iter()
                .map(|unit| SelectItem::new(unit.id(), unit.label()))
                .collect()
        },
        move || SharedString::from(unit().id()),
        move |picked| {
            if let Some(unit) = Unit::from_id(picked) {
                tab.save(&saved.get_untracked().with_unit(unit));
            }
        },
    )
}

/// The strip under the table: what shows and when it is from, which takes
/// what room there is, then Ethos's credit.
fn strip(session: &Rc<EthosMarketsSession>, unit: Memo<Unit>) -> View {
    let table = session.table;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        let unit = unit.get();
        table.with(|table| {
            table
                .0
                .list
                .as_deref()
                .map(|list| summary(list, table.0.len(), unit, prefs))
                .unwrap_or_default()
        })
    };
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || SITE_URL.to_owned(),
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
        .child(source_credit(CREDIT, page).test_id(&format!("{ID}-credit")))
}
