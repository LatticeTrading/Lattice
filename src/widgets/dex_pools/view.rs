//! The DEX Pools' view, a column of full-width blocks:
//!
//! - its bar: the market whose coin's pools show, which opens the market
//!   picker, then the least a pool holds;
//! - what is to be said, as strips hidden while there is nothing to say:
//!   what is wrong, and what there is to know (chains still on their way, a
//!   coin no pools are mapped for);
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press, over a row a pool. A press on a row opens the pool's
//!   page on GeckoTerminal;
//! - its strip: that these are the top pools, the market their prices are
//!   held against and its price, and when Ferris got them, then the credit.

use std::{borrow::Cow, rc::Rc};

use nsh_core::prelude::*;

use super::{
    session::{self, DexPoolsSession, Reference},
    settings::{Column, DexPoolsSettings, LEAST},
};
use crate::{
    data::ferris::{
        MarketSelection, Operation, Requirement,
        dex_pools::{DexPools, Pool, SOURCE_URL},
    },
    format,
    shell::clock::{Clock, ClockPrefs, format_date},
    widgets::{
        TabContext,
        common::{
            MarketPicker,
            access::{Voice, strip_when, warning},
            choice::choice_select,
            credit_strip, market_named, opens_picker, request, source_credit, strip_cell,
            table::{self, Extra, RowPress, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "dex-pools";
/// The least liquidity's select's width in the bar.
const SELECT_WIDTH: f32 = 164.0;

/// What the strip under the table says of `list`, the pools of `market`'s
/// coin held against `reference`, on the clock `prefs` set.
pub(super) fn summary(
    list: &DexPools,
    market: &MarketSelection,
    reference: Reference,
    prefs: ClockPrefs,
) -> String {
    let named = session::name(market);
    let against = match reference {
        Reference::Price(price) => format!("gap to {named} at {}", format::price_text(price)),
        Reference::Foreign => format!("no gap: {named} is not priced in dollars"),
        Reference::Unpriced => format!("no gap: {named} has no price now"),
    };
    let mut says = format!("Top pools of {} · {against}", market.base);
    if let Some(at) = request::as_of(&list.credit, prefs) {
        says.push_str(" · ");
        says.push_str(&at);
    }
    says
}

/// The DEX Pools of `session`, as its tab's settings say.
pub(super) fn pools_view(
    session: &Rc<DexPoolsSession>,
    tab: &TabContext<DexPoolsSettings>,
) -> View {
    let DexPoolsSession {
        market,
        reference,
        standing,
        trouble,
        note,
        table,
    } = **session;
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
        dynamic(move || picking.get().then(|| picker(&tab, picking)))
    };
    let asked = dynamic(move || {
        market.with(|market| opens_picker(market_named(market), ID, market, picking))
    });
    let clock = use_context::<Clock>();
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let rows = Shown {
        id: ID,
        label: "Pools",
        scrollbar: "Scroll pools",
        table,
        standing,
        says: ["Loading pools…", "", "No pool holds that much."],
        press: Some(opens_page()),
    }
    .view(
        tab,
        // Another market starts at the top, as another order does.
        move || market.with(|_| ()),
        move |listed, column| {
            let multiplier =
                table.with(|table| table.0.list.as_ref().and_then(|list| list.multiplier));
            session::cell_of(listed.row, column, reference.get(), multiplier)
        },
        move |column, _| match column {
            Column::Pair => Extra::After(|row| {
                let fee = row.fee?;
                Some(Cow::Owned(format!("{}%", format::quantity(fee))))
            }),
            Column::Dex | Column::Chain => {
                Extra::Says(Box::new(move |row: &Pool| placed(row, prefs())))
            }
            _ => Extra::None,
        },
    );
    let says = move || {
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| market.with(|market| summary(list, market, reference.get(), prefs())))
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
    table::frame(ID)
        .child(
            table::bar()
                .child(asked)
                .child(choice_select(tab, &LEAST, SELECT_WIDTH)),
        )
        .child(warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(strip_when(move || note.get(), Voice::Plain).test_id(&format!("{ID}-note")))
        .child(rows)
        .child(credit_strip(
            strip_cell(text(says).tabular_nums())
                .test_id(&format!("{ID}-summary"))
                .tooltip(crate::ui::hint(says)),
            source_credit("GeckoTerminal", page).test_id(&format!("{ID}-credit")),
        ))
        .child(picker)
}

/// Where `row` is: its exchange and chain, its address, and since when.
fn placed(row: &Pool, prefs: ClockPrefs) -> String {
    let on: Vec<&str> = [&row.dex, &row.chain]
        .into_iter()
        .filter_map(Option::as_deref)
        .collect();
    let mut says = on.join(" on ");
    if let Some(address) = &row.address {
        says.push('\n');
        says.push_str(address);
    }
    if let Some(created) = row.created_ms {
        #[expect(clippy::cast_possible_truncation)]
        let day = (created / 1000.0).floor() as i64;
        says.push_str(&format!("\nMade {}", format_date(day, prefs)));
    }
    says
}

/// A press on a row opens the pool's page, where it has one.
fn opens_page() -> RowPress<Pool> {
    RowPress {
        chosen: None,
        offered: Box::new(|row| row.url.is_some()),
        press: Box::new(|row| {
            if let Some(page) = row.url.clone() {
                // Whether it opened changes nothing here.
                drop(open_url(page));
            }
        }),
    }
}

/// The market picker, offering the markets whose exchange has candles, which
/// price them; a pick is saved and closes it. With a market picked, its Clear
/// goes back to the default one.
fn picker(tab: &TabContext<DexPoolsSettings>, picking: Signal<bool>) -> View {
    let saved = tab.settings;
    let settings = saved.get_untracked();
    let pick = {
        let tab = tab.clone();
        move |picked| tab.save(&saved.get_untracked().with_market(Some(picked)))
    };
    let mut picker = MarketPicker::new(pick)
        .requires(Requirement::snapshot(Operation::FetchOhlcv))
        .current(Some(settings.market()));
    if settings.has_market() {
        let tab = tab.clone();
        picker = picker.on_clear("Show the default market", move || {
            tab.save(&saved.get_untracked().with_market(None));
        });
    }
    picker.view(move || picking.set(false))
}
