//! The Top Traders' view, a column of full-width blocks:
//!
//! - its bar: the search field, which fills it, then the List and Period
//!   selects;
//! - what is to be said of the list, as strips hidden while there is
//!   nothing to say: that it is on its way, in muted text; that Hyperliquid
//!   is not answering, or that the server has no such list, as a warning;
//! - the table of the list shown ([`table`], the widgets' shared one):
//!   titles that ask for another order on a press, over a row a wallet. A
//!   name's tooltip has the whole address, and says when the wallet chose
//!   the name itself. A press on a row opens the wallet's card;
//! - its strip: how many rows show of how many match and when they are
//!   from, then the credit, which opens Hyperliquid's own page of them.

use std::rc::Rc;

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    session::{self, Board, Listing, TopTradersSession},
    settings::{LIST, List, PERIOD, TopTradersSettings, TraderColumn, VaultColumn},
};
use crate::{
    data::{
        ferris::rankings::{Head, SOURCE_URL, Trader, VENUE, Vault},
        portfolio::Account,
    },
    format,
    shell::clock::{Clock, ClockPrefs},
    ui,
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when, warning},
            accounts::{WalletCard, WalletNames},
            choice::choice_select,
            credit_strip, request,
            request::Standing,
            source_credit, strip_cell,
            table::{self, Extra, RowPress, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "top-traders";
/// The widths of the bar's selects.
const LIST_WIDTH: f32 = 110.0;
const PERIOD_WIDTH: f32 = 104.0;

/// What the strip under the table says of a list of `shown` rows: how many
/// there are of how many match, how many were left out because they hold
/// rather than trade, and when Ferris got them, on the clock `prefs` set.
/// `of` is one row's name and several's.
pub(super) fn summary(shown: usize, head: &Head, of: [&str; 2], prefs: ClockPrefs) -> String {
    let count = |count: usize| format::grouped(count as f64, 0);
    let [one, several] = of;
    let mut summary = match (shown, head.total) {
        (1, 1) => format!("1 {one}"),
        (shown, total) if total > shown => {
            format!("{} of {} {several}", count(shown), count(total))
        }
        (shown, _) => format!("{} {several}", count(shown)),
    };
    let holders = match head.holders_left_out {
        0 => None,
        1 => Some("1 holder left out".to_owned()),
        several => Some(format!("{} holders left out", count(several))),
    };
    let as_of = request::as_of(&head.credit, prefs);
    for said in [holders, as_of].into_iter().flatten() {
        summary.push_str(" · ");
        summary.push_str(&said);
    }
    summary
}

/// The Top Traders of `session`, as its tab's settings say.
pub(super) fn ranking_view(
    session: &Rc<TopTradersSession>,
    tab: &TabContext<TopTradersSettings>,
) -> View {
    let saved = tab.settings;
    let search = ui::text_field(session.search)
        .placeholder("Search a name or an address…")
        .label("Search names and addresses")
        .test_id(&format!("{ID}-search"))
        .flex_1();
    let listed = computed(move || saved.with(TopTradersSettings::list));
    let list = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || {
            Some(match listed.get() {
                List::Traders => traders(&session, &tab),
                List::Vaults => vaults(&session, &tab),
            })
        })
    };
    table::frame(ID)
        .child(
            table::bar()
                .child(search)
                .child(choice_select(tab, &LIST, LIST_WIDTH))
                .child(choice_select(tab, &PERIOD, PERIOD_WIDTH)),
        )
        .child(list)
}

/// The wallets, in their order.
fn traders(session: &Rc<TopTradersSession>, tab: &TabContext<TopTradersSettings>) -> View {
    let names = WalletNames::get();
    let order = tab.project(
        TopTradersSettings::traders,
        TopTradersSettings::with_traders,
    );
    let rows = Shown {
        id: ID,
        label: "Traders",
        scrollbar: "Scroll traders",
        table: session.traders.table,
        standing: session.traders.standing,
        says: ["", "", "No traders match."],
        press: opens(|row: &Trader| &row.address),
    }
    .view(
        &order,
        anew(session, tab),
        move |listed, column| session::trader_cell(listed.rank, listed.row, column, names),
        |column, _| match column {
            TraderColumn::Name => Extra::Says(Box::new(|row: &Trader| {
                spelled(&row.address, row.name.as_deref())
            })),
            _ => Extra::None,
        },
    );
    board(
        &session.traders,
        ["trader", "traders"],
        "Loading traders…",
        rows,
    )
}

/// The vaults, in theirs.
fn vaults(session: &Rc<TopTradersSession>, tab: &TabContext<TopTradersSettings>) -> View {
    let names = WalletNames::get();
    let order = tab.project(TopTradersSettings::vaults, TopTradersSettings::with_vaults);
    let rows = Shown {
        id: ID,
        label: "Vaults",
        scrollbar: "Scroll vaults",
        table: session.vaults.table,
        standing: session.vaults.standing,
        says: ["", "", "No vaults match."],
        press: opens(|row: &Vault| &row.address),
    }
    .view(
        &order,
        anew(session, tab),
        move |listed, column| {
            session::vault_cell(listed.rank, listed.row, column, unix_ms(), names)
        },
        move |column, _| match column {
            VaultColumn::Name => Extra::Says(Box::new(vault_spelled)),
            VaultColumn::Leader => Extra::Says(Box::new(move |row: &Vault| match &row.leader {
                Some(leader) => names.spelled(leader),
                None => "Hyperliquid does not say who runs it".to_owned(),
            })),
            _ => Extra::None,
        },
    );
    board(
        &session.vaults,
        ["vault", "vaults"],
        "Loading vaults…",
        rows,
    )
}

/// What a wallet's tooltip reads: its whole address, and that the name it
/// `chose` is its own word.
pub(super) fn spelled(address: &str, chose: Option<&str>) -> String {
    match chose {
        Some(name) => format!("{address}\nCalls itself {name} on Hyperliquid"),
        None => address.to_owned(),
    }
}

/// And a vault's.
fn vault_spelled(row: &Vault) -> String {
    let spelled = match &row.name {
        Some(name) => format!("{}\n{name}, as its leader named it", row.address),
        None => row.address.clone(),
    };
    if row.child {
        format!("{spelled}\nPart of another vault, whose TVL counts what is in it")
    } else {
        spelled
    }
}

/// What starts the rows at the top again besides their order: another
/// search, or another setting.
fn anew(
    session: &Rc<TopTradersSession>,
    tab: &TabContext<TopTradersSettings>,
) -> impl Fn() + 'static {
    let (typed, saved) = (session.search, tab.settings);
    move || {
        saved.with(|_| ());
        typed.with(|_| ());
    }
}

/// A press on a row opens the card of the wallet at its `address`.
fn opens<R: 'static>(address: fn(&R) -> &String) -> Option<RowPress<R>> {
    let card = WalletCard::try_get()?;
    Some(RowPress {
        chosen: None,
        offered: Box::new(|_| true),
        press: Box::new(move |row| {
            card.open(Account {
                venue: VENUE.to_owned(),
                address: address(row).clone(),
            });
        }),
    })
}

/// A list under what is to be said of it, over its strip. `of` is one row's
/// name and several's.
fn board<L: Listing>(
    board: &Board<L>,
    of: [&'static str; 2],
    loading: &'static str,
    rows: View,
) -> View {
    let (table, standing, trouble) = (board.table, board.standing, board.trouble);
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| summary(list.rows().len(), list.head(), of, prefs))
                .unwrap_or_default()
        })
    };
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || SOURCE_URL.to_owned(),
                |list| list.head().credit.source_url.clone(),
            )
        })
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(strip_when(
            move || (standing.get() == Standing::Loading).then(|| loading.to_owned()),
            Voice::Plain,
        ))
        .child(warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(rows)
        .child(credit_strip(
            strip_cell(text(says).tabular_nums()).test_id(&format!("{ID}-summary")),
            source_credit("Hyperliquid", page).test_id(&format!("{ID}-credit")),
        ))
}
