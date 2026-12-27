//! The Book Imbalance: a table of markets, each with its spread and with
//! how much rests on its bids against its asks within 0.5%, 1% and 2% of
//! its mid price, as amounts, as an imbalance bar and in its quote
//! currency.
//!
//! What it shows of one market ([`imbalance`], pure arithmetic on a book):
//!
//! - the spread is the best ask less the best bid, in basis points of the
//!   price halfway between them;
//! - a band's depth adds up a side's levels from its best price to the
//!   band's edge. A feed holds a book's best levels, not every level out
//!   to a price, so where the loaded book ends before the edge the depth
//!   is a floor and is shown as one (`+` after it);
//! - an exchange that streams few levels (Hyperliquid: 20 a side) may stream
//!   them grouped by price too: past its finest levels the book goes on in
//!   those, no further than the bands on screen need
//!   ([`Coarser`](crate::widgets::common::books::Coarser)), and the group a
//!   band's edge falls in is split in proportion;
//! - the imbalance is the bids less the asks over their sum: +100% is all
//!   bids, −100% all asks.
//!
//! Data (the widget's session, [`Imbalances`] in [`session`]):
//!
//! - It holds one lease per market on the market's shared book feed at the
//!   depth its settings ask
//!   ([`Ferris::order_book`](crate::data::ferris::Ferris::order_book)), so
//!   it shares each topic and snapshot with whatever else reads it (an
//!   order book or a depth chart of the same market and depth). A market
//!   the settings drop is let go; one they keep keeps its lease. A hidden
//!   widget keeps its leases, so showing it again is instant.
//! - It watches the capabilities: a market whose exchange is known to
//!   stream no order book for its kind is not asked for, and its row says
//!   so (no book is leased until they have answered or failed, so none is
//!   asked of such an exchange meanwhile). One whose topic the server
//!   refuses says so too, and the others are not held up.
//! - Feeds tell it of each change from the socket's callback, many times a
//!   second; it only marks itself dirty there. While it shows, the rows
//!   are made again at most once per the settings' refresh interval for
//!   the books (and at once when the settings change), and only what
//!   changed is set. A hidden widget makes none.
//!
//! Settings ([`BookImbalanceSettings`]: the markets, the band of the bar,
//! the depth asked of each book, the refresh interval and the link color)
//! are saved in its tab record; the session keeps a copy the host brings
//! up to date. The table edits the markets ([`view`]); the pane's gear
//! opens the rest ([`panel`]).
//!
//! Linking: the widget has a link color ([`Widget::LINKING`]). Its first
//! row is the linked one: a market sent to its color takes that row's
//! place, and the rows under it stay
//! ([`BookImbalanceSettings::with_linked_market`]). A press on a
//! row's figures sends its market to the color; the market's own cell opens
//! the picker.

mod imbalance;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Imbalances, settings::BookImbalanceSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Book Imbalance, as the registry lists it.
pub(crate) struct BookImbalance;

impl Widget for BookImbalance {
    const ID: &'static str = "book-imbalance";
    const TITLE: &'static str = "Book Imbalance";
    const DESCRIPTION: &'static str =
        "Compare bid and ask depth near the mid price across your selected markets.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = BookImbalanceSettings;
    type Session = Imbalances;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BookImbalanceSettings>,
    ) -> Imbalances {
        Imbalances::new(scope, services.ferris.clone(), settings)
    }

    /// Its table, for the markets and the band its tab's settings say.
    fn view(session: &Rc<Imbalances>, tab: &TabContext<BookImbalanceSettings>) -> View {
        view::imbalance_view(session, tab)
    }

    fn panel(
        _session: &Rc<Imbalances>,
        tab: &TabContext<BookImbalanceSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }

    const LINKING: Option<Linking<BookImbalanceSettings>> = Some(Linking {
        link: BookImbalanceSettings::link,
        with_link: BookImbalanceSettings::with_link,
        with_market: Some(BookImbalanceSettings::with_linked_market),
    });
}
