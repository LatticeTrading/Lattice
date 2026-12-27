//! The Market Totals' view, a column of full-width blocks:
//!
//! - its bar: what the rows are, exchanges or coins, then for coins a field
//!   that searches them;
//! - what is to be said of the list, as strips hidden while there is nothing
//!   to say: that a request failed, or that nothing was recorded lately; and
//!   the exchanges that are silent, by name;
//! - the table ([`table`], the widgets' shared one). An exchange has its logo
//!   before its name, a coin is a button that sends its largest market, and
//!   every figure says on hover what it is or why there is none;
//! - its strip: what everything recorded adds up to, of how many exchanges,
//!   and when it is from.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{self, Line, Listing, TotalsSession},
    settings::{Column, GROUP, Group, MarketTotalsSettings},
};
use crate::{
    data::ferris::market_totals::Totals,
    exchanges, format,
    shell::clock::{self, Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            LogoStyle, Shared,
            access::warning,
            bound_exchange_logo,
            choice::choice_select,
            foot_strip,
            request::warnings,
            strip_cell,
            table::{self, Extra, RowPress, Shown, Table},
        },
    },
};

/// What its test ids start with.
const ID: &str = "market-totals";
/// The list select's width in the bar.
const SELECT_WIDTH: f32 = 160.0;
/// How the table draws an exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT,
    initials_size: 6.0,
    boxed: true,
};

/// What the strip under the table says `totals` add up to, on the clock
/// `prefs` set.
pub(super) fn summary(totals: &Totals, prefs: ClockPrefs) -> String {
    let whole = &totals.whole;
    let mut said = Vec::new();
    if let Some(exchanges) = whole.exchanges {
        let exchanges = format::grouped(exchanges, 0);
        said.push(format!("{exchanges} exchanges, one side counted"));
    }
    if let Some(usd) = whole.open_interest {
        let moved = whole.open_interest_24h.map_or_else(String::new, |by| {
            format!(" ({} in 24h)", format::signed_percent(by / 100.0))
        });
        said.push(format!("OI {}{moved}", format::compact_usd(usd)));
    }
    if let Some(usd) = whole.volume_24h {
        said.push(format!("24h volume {}", format::compact_usd(usd)));
    }
    if let Some(ms) = totals.recorded_ms {
        let at = clock::format_day_time((ms / 1000.0).floor() as i64, prefs);
        said.push(format!("as of {at}"));
    }
    said.join(" · ")
}

/// What is said of the exchanges `totals` leaves out for their silence.
pub(super) fn silence(totals: &Totals) -> Option<String> {
    let names: Vec<&str> = totals
        .silent
        .iter()
        .map(|id| exchanges::display_name(id))
        .collect();
    let (last, before) = names.split_last()?;
    Some(if before.is_empty() {
        format!("{last} has sent nothing for 10 minutes and is in no total.")
    } else {
        format!(
            "{} and {last} have sent nothing for 10 minutes and are in no total.",
            before.join(", ")
        )
    })
}

/// The Market Totals of `session`, as its tab's settings say.
pub(super) fn totals_view(
    session: &Rc<TotalsSession>,
    tab: &TabContext<MarketTotalsSettings>,
) -> View {
    let (standing, saved, typed) = (session.standing, tab.settings, session.search);
    let compared = session.compared;
    let table = session.table;
    let coins = computed(move || saved.with(|settings| settings.by() == Group::Coin));
    let search = ui::text_field(typed)
        .placeholder("Search coins…")
        .label("Search coins")
        .test_id(&format!("{ID}-search"))
        .flex_1()
        .style_when(move || !coins.get(), |s| s.hidden());
    let rows = Shown {
        id: ID,
        label: "Totals",
        scrollbar: "Scroll totals",
        table,
        standing,
        says: [
            "Loading totals…",
            "Market totals are unavailable.",
            "No coins match.",
        ],
        press: Some(sends(session, tab)),
    }
    .view(
        tab,
        // The other list starts at the top, as a new search does.
        move || {
            coins.get();
            typed.with(|_| ());
        },
        |listed, column| session::cell_of(listed.row, column),
        move |column, at| match column {
            Column::Name => Extra::Around(logo(table, at), |line| {
                line.apart.as_deref().map(Into::into)
            }),
            _ => Extra::Says(Box::new(move |line| session::says_of(line, column))),
        },
    );
    let silent = move || {
        let list = table.with(|table| table.0.list.clone())?;
        silence(&list.totals)
    };

    table::frame(ID)
        .child(
            table::bar()
                .child(choice_select(tab, &GROUP, SELECT_WIDTH))
                .child(search),
        )
        .child(
            warning(move || {
                let (standing, compared) = (standing.get(), compared.get());
                let parts = [(&standing, "market totals"), (&compared, "comparison")];
                warnings(&session::WORDS, &parts)
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(warning(silent).test_id(&format!("{ID}-silent")))
        .child(rows)
        .child(strip(table))
}

/// A press on a coin sends its largest market to `tab`'s link color.
fn sends(session: &Rc<TotalsSession>, tab: &TabContext<MarketTotalsSettings>) -> RowPress<Line> {
    let (finds, session) = (session.clone(), session.clone());
    let (linked, tab) = (tab.clone(), tab.clone());
    RowPress {
        chosen: None,
        offered: Box::new(move |line| {
            linked.link_color().is_some() && finds.market(line).is_some()
        }),
        press: Box::new(move |line| {
            if let Some(market) = untracked(|| session.market(line)) {
                tab.link_market(&market);
            }
        }),
    }
}

/// The logo before the name of the exchange at `at`; no room for a coin.
fn logo(table: Signal<Shared<Table<Listing>>>, at: Position) -> View {
    let exchange = computed(move || {
        table.with(|table| {
            let line = table.0.row(at.index())?.row;
            (!line.coin).then(|| line.total.key.clone())
        })
    });
    let (logo, initials) = bound_exchange_logo(move || exchange.get(), LOGO);
    view()
        .flex_none()
        .pl(px(8.0))
        .style_when(move || exchange.with(Option::is_none), |s| s.hidden())
        .child(logo)
        .child(initials)
}

/// The strip under the table.
fn strip(table: Signal<Shared<Table<Listing>>>) -> View {
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map_or_else(String::new, |list| summary(&list.totals, prefs))
        })
    };
    // A narrow pane cuts it short: the tooltip has all of it.
    let whole = ui::hint(says);
    foot_strip(
        strip_cell(text(says).tabular_nums())
            .tooltip(whole)
            .test_id(&format!("{ID}-summary")),
    )
}
