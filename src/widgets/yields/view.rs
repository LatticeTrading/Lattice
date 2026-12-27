//! The Yields' view, a column of full-width blocks:
//!
//! - its bar: the market the rates are held against, which opens the market
//!   picker, then which rates show;
//! - what is to be said, as strips hidden while there is nothing to say: what
//!   is wrong, and that nothing is listed of the coin;
//! - the funding of the market a year, and who receives it, over the table
//!   and apart from its scrolling; hidden for a market that has none;
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press and move their column, over a row a rate;
//! - its strip: how many rates and when they are from, then the credit
//!   DefiLlama asks for.

use std::{borrow::Cow, rc::Rc};

use nsh_core::prelude::*;

use super::{
    panel,
    session::{self, Funding, Listing, UNAVAILABLE, WORDS, YieldsSession},
    settings::{Column, SHOW, YieldsSettings},
};
use crate::{
    data::ferris::yields::SOURCE_URL,
    format,
    shell::clock::{Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when, warning},
            choice::choice_select,
            credit_strip,
            figures::{NONE, Sign},
            market_named, opens_picker,
            request::{self, Standing},
            source_credit, strip_cell,
            table::{self, Extra, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "yields";
/// The select's width in the bar: `Show Dollars` and its padding.
const SELECT_WIDTH: f32 = 122.0;
/// The funding row's height, and its line.
const FUNDING_HEIGHT: f32 = 31.0;

/// What the strip under the table says of `list`, on the clock `prefs` set.
fn summary(list: &Listing, prefs: ClockPrefs) -> String {
    let mut said = match list.rows.len() {
        1 => "1 rate".to_owned(),
        count => format!("{} rates", format::grouped(count as f64, 0)),
    };
    if let Some(at) = request::as_of(&list.credit, prefs) {
        said.push_str(" · ");
        said.push_str(&at);
    }
    said
}

/// Who gets `funding`, and how often.
fn paid(funding: &Funding) -> String {
    let who = match session::sign_of(funding) {
        Sign::Up => "shorts receive it",
        Sign::Down => "shorts pay it",
        Sign::Flat => "nobody pays",
    };
    let mut said = format!("a year · {who} · every {}", funding.interval);
    if funding.stale {
        said.push_str(" · not up to date");
    }
    said
}

/// The Yields of `session`, as its tab's settings say.
pub(super) fn yields_view(session: &Rc<YieldsSession>, tab: &TabContext<YieldsSettings>) -> View {
    let (saved, table, standing) = (tab.settings, session.table, session.standing);
    let funding = session.funding;
    let picking = signal(false);
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().then(|| panel::picker(&tab, picking)))
    };
    let market = computed(move || saved.with(YieldsSettings::market));
    let asked = dynamic(move || {
        market.with(|market| opens_picker(market_named(market), ID, market, picking))
    });
    // Where nothing adds up, the titles say that the supply rate orders the
    // rows.
    let ordered = {
        let alone = computed(move || {
            table.with(|table| table.0.list.as_deref().is_some_and(|list| list.alone))
        });
        let settings = computed(move || saved.get().with_rates_alone(alone.get()));
        tab.clone().reading(settings)
    };
    let rows = Shown {
        id: ID,
        label: "Rates",
        scrollbar: "Scroll rates",
        table,
        standing,
        says: ["Loading rates…", "", "No rates."],
        press: None,
    }
    .view(
        &ordered,
        // Another market or other rates start at the top, as another order
        // does.
        move || {
            market.with(|_| ());
            saved.with(YieldsSettings::show);
        },
        |listed, column| session::cell_of(listed.row, column),
        move |column, _| match column {
            Column::Name => Extra::After(|row| row.rate.symbol.as_deref().map(Cow::Borrowed)),
            Column::Supply => Extra::Says(Box::new(session::supply_hint)),
            Column::WithShort => Extra::Says(Box::new(move |row| {
                funding.with(|funding| session::sum_hint(row, funding.as_ref()))
            })),
            _ => Extra::None,
        },
    );
    let without = move || {
        table.with(|table| {
            let without = table.0.list.as_deref()?.without.as_deref()?;
            Some(format!("No rates for {without}"))
        })
    };
    let trouble = move || {
        standing.with(|standing| match standing {
            Standing::Missing => Some(UNAVAILABLE.to_owned()),
            standing => standing.warning(&WORDS, "rates"),
        })
    };
    table::frame(ID)
        .child(
            table::bar()
                .child(asked)
                .child(choice_select(tab, &SHOW, SELECT_WIDTH)),
        )
        .child(warning(trouble).test_id(&format!("{ID}-warning")))
        .child(funding_row(session))
        .child(strip_when(without, Voice::Plain).test_id(&format!("{ID}-without")))
        .child(rows)
        .child(strip(session))
        .child(picker)
}

/// What the perpetual pays, over the rates to hold it against.
fn funding_row(session: &Rc<YieldsSession>) -> View {
    let funding = session.funding;
    let read = move |of: fn(&Funding) -> String, none: fn(&str) -> String| {
        funding.with(|funding| match funding {
            Some(Ok(funding)) => of(funding),
            Some(Err(why)) => none(why),
            None => String::new(),
        })
    };
    let sign = move || {
        funding.with(|funding| match funding {
            Some(Ok(funding)) => session::sign_of(funding),
            _ => Sign::Flat,
        })
    };
    view()
        .test_id(&format!("{ID}-funding"))
        .h(px(FUNDING_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::PANEL)
        .tooltip(ui::hint(|| {
            "What the perpetual pays in funding a year at its rate now, not compounded. Positive \
             funding is what a short receives"
                .to_owned()
        }))
        .style_when(move || funding.with(Option::is_none), |s| s.hidden())
        .child(
            text("Funding")
                .flex_none()
                .number_of_lines(1)
                .font_weight(FontWeight::MEDIUM),
        )
        .child(
            text(move || read(|funding| funding.written.text.clone(), |_| NONE.to_owned()))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || sign().color()),
        )
        .child(
            text(move || read(paid, str::to_owned))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT_MUTED),
        )
}

/// The strip under the table: how many rates and when they are from, then
/// DefiLlama's credit.
fn strip(session: &Rc<YieldsSession>) -> View {
    let table = session.table;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| summary(list, prefs)).unwrap_or_default()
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
    credit_strip(
        strip_cell(text(says).tabular_nums()).test_id(&format!("{ID}-summary")),
        source_credit("DefiLlama", page).test_id(&format!("{ID}-credit")),
    )
}
