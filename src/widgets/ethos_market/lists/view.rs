//! The lists' view: a bar with a tab a list, and beside them what the
//! figures are in, or that more rows are on their way; under it the table
//! of the list that shows. It takes half the room the widget's strips
//! leave, the plot the other half.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    Paged, Row, Rows,
    columns::{HolderColumn, TradeColumn, holder_cell, trade_cell},
};
use crate::{
    data::ferris::ethos::Person,
    shell::clock::Clock,
    theme, ui,
    widgets::{
        TabContext,
        common::{
            choice::Choice,
            table::{Column, Extra, RowPress, Shown, Tone},
        },
        ethos_market::{
            session::EthosMarketSession,
            settings::{Below, EthosMarketSettings},
        },
    },
};

/// What its test ids start with.
const ID: &str = "ethos-market-lists";
/// The bar's height: 28 and its line.
const BAR_HEIGHT: f32 = 29.0;

/// The lists of `session`, hidden while nothing is to be under the plot.
pub(in crate::widgets::ethos_market) fn lists(
    session: &Rc<EthosMarketSession>,
    tab: &TabContext<EthosMarketSettings>,
) -> View {
    let shown = session.lists.shown;
    let table = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || match shown.get() {
            Below::Trades => Some(trades(&session, &tab)),
            Below::Holders => Some(holders(&session, &tab)),
            Below::Nothing => None,
        })
    };
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .border_t_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .style_when(move || shown.get() == Below::Nothing, |s| s.hidden())
        .child(bar(session, tab))
        .child(table)
}

/// The tabs, and what there is to say of the list that shows.
fn bar(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
    let (shown, trades, holders) = (
        session.lists.shown,
        session.lists.trades.loading_more,
        session.lists.holders.loading_more,
    );
    let note = move || {
        match shown.get() {
            Below::Trades if trades.get() => "Loading more trades…",
            Below::Holders if holders.get() => "Loading more holders…",
            Below::Trades => "Amounts and prices in WHUF",
            Below::Holders => "Value at the current price, in WHUF",
            Below::Nothing => "",
        }
        .to_owned()
    };
    let hint = move || {
        match shown.get() {
            Below::Holders => {
                "Selling moves the price, so shares would bring less than they are worth at the \
                 current one."
            }
            _ => "WHUF is what shares are bought and sold for on Ethos.",
        }
        .to_owned()
    };
    view()
        .h(px(BAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .child(
            view()
                .h_full()
                .flex_none()
                .flex_row()
                .role(AccessibilityRole::Tablist)
                .label("Under the plot")
                .children([Below::Trades, Below::Holders].map(|list| tab_cell(list, tab))),
        )
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .justify_end()
                .px(px(10.0))
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT)
                .test_id(&format!("{ID}-note"))
                .tooltip(ui::hint(hint))
                .child(text(note).min_w(px(0.0)).truncate()),
        )
}

/// The tab of `list`, which a press shows under the plot.
fn tab_cell(list: Below, tab: &TabContext<EthosMarketSettings>) -> View {
    let (tab, saved) = (tab.clone(), tab.settings);
    let open = move || saved.with(|settings| settings.below() == list);
    view()
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .px(px(12.0))
        .border_r_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Tab)
        .label(list.label())
        .accessibility_state(move || AccessibilityState {
            selected: open(),
            ..Default::default()
        })
        .test_id(&format!("{ID}-tab-{}", list.id()))
        .hover(|s| s.bg(theme::PANEL).text_color(theme::TEXT))
        .active(|s| s.bg(theme::BORDER))
        .style_when(open, |s| s.bg(theme::BACKGROUND).text_color(theme::TEXT))
        .on_press(move || {
            let settings = saved.get_untracked();
            if settings.below() != list {
                tab.save(&settings.with_below(list));
            }
        })
        .child(text(list.label()).number_of_lines(1))
}

fn trades(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
    let clock = use_context::<Clock>();
    table(
        Shown {
            id: "ethos-market-trades",
            label: "Trades",
            scrollbar: "Scroll trades",
            table: session.lists.trades.table,
            standing: session.lists.trades.standing,
            says: [
                "Loading trades…",
                "Trades are unavailable.",
                "No trades yet.",
            ],
            press: Some(opens(|trade| trade.trader.as_ref())),
        },
        &session.lists.trades,
        tab,
        move |trade, column: TradeColumn| {
            trade_cell(trade, column, clock.map(Clock::get).unwrap_or_default())
        },
    )
}

fn holders(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
    let (saved, markets) = (tab.settings, session.markets);
    table(
        Shown {
            id: "ethos-market-holders",
            label: "Holders",
            scrollbar: "Scroll holders",
            table: session.lists.holders.table,
            standing: session.lists.holders.standing,
            says: [
                "Loading holders…",
                "Holders are unavailable.",
                "No holders yet.",
            ],
            press: Some(opens(|holder| holder.person.as_ref())),
        },
        &session.lists.holders,
        tab,
        move |holder, column: HolderColumn| {
            let id = saved.with(EthosMarketSettings::market);
            markets.with(|markets| {
                let market = markets.as_ref().and_then(|markets| markets.0.market(id));
                holder_cell(holder, column, market)
            })
        },
    )
}

/// The table of `list`, which asks for its next page at its end. Another
/// market starts it at the top.
fn table<R: Row, C: Column<Row = R>>(
    shown: Shown<Rows<R>>,
    list: &Rc<Paged<R>>,
    tab: &TabContext<EthosMarketSettings>,
    read: impl Fn(&R, C) -> (String, Tone) + 'static,
) -> View {
    let (list, saved) = (list.clone(), tab.settings);
    let market = computed(move || saved.with(EthosMarketSettings::market));
    shown.paged(
        move || {
            market.get();
        },
        move || list.more(),
        move |listed, column| read(listed.row, column),
        |_, _| Extra::None,
    )
}

/// A press on a row opens the Ethos page of who `person` says it names;
/// nothing for a wallet of nobody Ethos knows.
fn opens<R: 'static>(person: fn(&R) -> Option<&Person>) -> RowPress<R> {
    let page = move |row: &R| person(row).and_then(|person| person.profile_url.clone());
    RowPress {
        chosen: None,
        offered: Box::new(move |row| page(row).is_some()),
        press: Box::new(move |row| {
            if let Some(page) = page(row) {
                // Whether it opened changes nothing here.
                drop(open_url(page));
            }
        }),
    }
}
