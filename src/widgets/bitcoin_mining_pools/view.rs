//! The Bitcoin Mining Pools' view. From the top:
//!
//! - its bar: the blocks found over the period and the hashrate estimated
//!   from them, then the period ranked, which opens the list of them;
//! - a strip that warns while a request failed or Ferris serves its last
//!   good copy;
//! - the table ([`table`], the widgets' shared one): its titles, which
//!   order the rows on a press, over the rows. A share has a bar under its
//!   figure, as long as the pool's share is of the largest one's;
//! - its strip: how many pools show and when the data is from, then the
//!   credit mempool.space is given, which opens its own ranking.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{self, BitcoinMiningPoolsSession, EMPTY, LOADING, Ranking},
    settings::{BitcoinMiningPoolsSettings, Column, PERIOD},
};
use crate::{
    data::ferris::bitcoin::Pools,
    shell::clock::{Clock, ClockPrefs},
    theme,
    widgets::{
        TabContext,
        common::{
            Shared, access,
            bitcoin::{self as common, counted, hashrate},
            choice::choice_select,
            request,
            table::{self, Extra, Shown, Table},
        },
    },
};

/// What its test ids start with.
const ID: &str = "bitcoin-mining-pools";
/// The period select's width, and a share's bar's thickness.
const SELECT_WIDTH: f32 = 120.0;
const BAR: f32 = 2.0;

/// What the bar says of `ranking`: the blocks found over the period, and
/// the hashrate estimated from them.
pub(super) fn totals(ranking: &Pools) -> String {
    [
        ranking
            .block_count
            .map(|blocks| counted(blocks, "block", "blocks")),
        ranking
            .estimated_hashrate
            .map(|hashes| format!("est. {}", hashrate(hashes))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// What the strip under the table says of `ranking`: how many pools show,
/// and when Ferris got them, on the clock `prefs` set.
pub(super) fn summary(ranking: &Pools, prefs: ClockPrefs) -> String {
    let pools = counted(ranking.pools.len() as f64, "pool", "pools");
    match request::as_of(&ranking.credit, prefs) {
        Some(at) => format!("{pools} · {at}"),
        None => pools,
    }
}

/// The Bitcoin Mining Pools of `session`, as its tab's settings say.
pub(super) fn pools_view(
    session: &Rc<BitcoinMiningPoolsSession>,
    tab: &TabContext<BitcoinMiningPoolsSettings>,
) -> View {
    let (table, standing, saved) = (session.table, session.standing, tab.settings);
    let shares = session.shares_standing;
    let said = move || {
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| totals(&list.reply)).unwrap_or_default()
        })
    };
    let bar = table::bar()
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(theme::TEXT_MUTED)
                .test_id(&format!("{ID}-totals"))
                .child(text(said).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(choice_select(tab, &PERIOD, SELECT_WIDTH));
    let largest = computed(move || {
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map_or(0.0, |list| session::largest(&list.reply))
        })
    });
    let rows = Shown {
        id: ID,
        label: "Mining pools",
        scrollbar: "Scroll mining pools",
        table,
        standing,
        says: [LOADING, "", EMPTY],
        press: None,
    }
    .view(
        tab,
        // Another period starts at the top, as another order does.
        move || saved.with(|_| ()),
        |listed, column| session::cell_of(listed.row, column),
        move |column, at| match column {
            Column::Share => Extra::Mark(share_bar(table, largest, at)),
            _ => Extra::None,
        },
    );

    table::frame(ID)
        .child(bar)
        .child(
            access::warning(move || {
                request::warnings(
                    &common::WORDS,
                    &[
                        (&standing.get(), "mining pools"),
                        (&shares.get(), "3M change"),
                    ],
                )
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(rows)
        .child(strip(session))
}

/// The bar along the bottom edge of the share's cell of the row at `at`:
/// as long as the pool's share is of the `largest`.
fn share_bar(table: Signal<Shared<Table<Ranking>>>, largest: Memo<f64>, at: Position) -> View {
    let length = move || {
        table.with(|table| {
            table
                .0
                .row(at.index())
                .map_or(0.0, |listed| session::bar(&listed.row.pool, largest.get()))
        })
    };
    view()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(0.0))
        .h(px(BAR))
        .flex_row()
        .child(view().h_full().flex_grow(length).bg(theme::ACCENT))
        .child(view().h_full().flex_grow(move || 1.0 - length()))
}

/// The strip under the table: how many pools show and when they are from,
/// then mempool.space's credit.
fn strip(session: &Rc<BitcoinMiningPoolsSession>) -> View {
    let table = session.table;
    let reply =
        move |table: &Shared<Table<Ranking>>| table.0.list.as_ref().map(|list| list.reply.clone());
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table
            .with(reply)
            .map(|ranking| summary(&ranking, prefs))
            .unwrap_or_default()
    };
    let page = move || {
        table
            .with_untracked(reply)
            .map(|ranking| ranking.credit.source_url.clone())
    };
    common::strip(ID, says, page)
}
