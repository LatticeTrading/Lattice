//! The Open Orders: the orders that rest or wait for a price of the
//! connected wallet's account, on every exchange it has enabled trading on,
//! and of any account followed by its address, in one table: a row each with
//! its market, whose it is, its side, kind, price, size, the price it waits
//! for and the exits placed with it. The wallet's own have a cell that
//! cancels each, and one over the table that cancels them all; the others
//! are only ever read.
//!
//! Data (the widget's session, [`OpenOrdersSession`] in [`session`]):
//!
//! - Whose orders, first: the account of the wallet connected in the Everything
//!   Bar ([`Wallet`](crate::data::Wallet)), on each exchange that account
//!   has enabled trading on ([`Trading`](crate::data::Trading)). With no
//!   wallet, or trading enabled nowhere, the widget shows the rows that do
//!   both, the wallet panel's own, and asks no exchange anything. Trading
//!   enabled in an earlier run is taken up again when the account connects,
//!   so connecting is then all there is to do. An exchange the account has
//!   not enabled is not asked: its cell in the bar says it is off. A
//!   setting leaves the wallet out.
//! - And of every account the settings name, as anybody may see them
//!   ([`Portfolio::watch_open_orders`](crate::data::Portfolio::watch_open_orders)):
//!   polled, with no wallet needed, and on the exchanges others run on one
//!   too (Hyperliquid's builders). An exchange that tells them to the
//!   account alone is said to not report them. An account named that is the
//!   wallet's own, listed already, is listed once.
//! - The wallet's orders on others' exchanges, which trading does not reach,
//!   come from the same request: the rows of those markets alone, since the
//!   rest of it is older than what trading says. They are read only too.
//! - **Only what trading itself lists can be cancelled**
//!   ([`Row::cancels`](session::Row::cancels)): it alone has a cell for it,
//!   is counted by `Cancel all` and is sent by it.
//! - An exit of a whole position has no size of its own: it is said at its
//!   position's, for which the positions of an account that has such orders
//!   are watched.
//! - It watches each of those accounts' open orders
//!   ([`Trading::watch_open_orders`](crate::data::Trading::watch_open_orders)),
//!   the request every widget watching the account shares (the Trade
//!   Panel's list, the Positions' exits), and lists an exchange's orders as
//!   soon as its own arrive, none waiting for another.
//! - While it lists an account's orders it follows that account live
//!   ([`Trading::follow`](crate::data::Trading::follow)): an order placed,
//!   filled or cancelled anywhere shows as its exchange says it, with no
//!   request made. The polls go on underneath, and are all there is on an
//!   exchange with no stream. A hidden widget keeps both, so showing it
//!   again is instant.
//! - While it shows, each report makes the rows again: an exchange after
//!   another in trading's order, each one's orders the newest first. A
//!   hidden widget makes none.
//! - Cancelling is asked of trading
//!   ([`Trading::cancel`](crate::data::Trading::cancel)), which asks the
//!   exchange, for the connected account and no other. Every order listed
//!   when it was confirmed, and none placed since, is cancelled in the
//!   table's order, an exchange's together where it takes them so
//!   ([`Trading::cancel_several`](crate::data::Trading::cancel_several));
//!   one the exchange refuses (filled meanwhile) does not keep the rest,
//!   and another account in the wallet stops what is left. What came of
//!   either is said over the table, an order no answer came about as one
//!   that may still be open. What is being cancelled and the question asked before all are
//!   live in the session, so another tab or page leaves them as they were.
//!
//! Settings ([`OpenOrdersSettings`]: the accounts followed, whether the
//! wallet's own orders show, and whether cancelling every order is asked for
//! again) are saved in its tab record; the pane's gear opens
//! them.
//!
//! Linking: a press on a row's market sends it to the link color, found
//! among the markets the app's directory lists by what its exchange calls it
//! ([`Finder`](crate::data::markets::Finder)); one it cannot tell for sure is
//! no button.
//!
//! It knows no exchange: what it shows and sends is trading's
//! ([`crate::data::trading`]), and the rows that connect a wallet and
//! enable an exchange are every trading widget's
//! ([`crate::widgets::common::access`]).
//!
//! Not shown, because trading's [`OpenOrder`](crate::data::trading::OpenOrder)
//! does not say them: how much of an order has filled (it has what is left,
//! not what was placed) and when it was placed.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::OpenOrdersSession, settings::OpenOrdersSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{
        Category, Linking, TabContext,
        common::accounts::AccountSettings,
        host::{Widget, WithAccount},
    },
};

/// The Open Orders, as the registry lists it.
pub(crate) struct OpenOrders;

impl Widget for OpenOrders {
    const ID: &'static str = "open-orders";
    const TITLE: &'static str = "Open Orders";
    const DESCRIPTION: &'static str =
        "List the open orders of your wallet and of any address, and cancel your own.";
    const CATEGORY: Category = Category::Trading;

    type Settings = OpenOrdersSettings;
    type Session = OpenOrdersSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<OpenOrdersSettings>,
    ) -> OpenOrdersSession {
        OpenOrdersSession::new(
            scope,
            services.portfolio.clone(),
            services.trading.clone(),
            services.wallet.clone(),
            services.markets.finder(),
            settings,
        )
    }

    /// Its table, for the connected wallet's account and those followed.
    fn view(session: &Rc<OpenOrdersSession>, tab: &TabContext<OpenOrdersSettings>) -> View {
        view::orders_view(session, tab)
    }

    fn panel(
        session: &Rc<OpenOrdersSession>,
        tab: &TabContext<OpenOrdersSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab, &session.portfolio))
    }

    /// Beside the connected wallet's own, whose orders it cancels.
    const WITH_ACCOUNT: Option<WithAccount<OpenOrdersSettings>> =
        Some(OpenOrdersSettings::with_account);

    /// The color its markets are sent to; it takes none.
    const LINKING: Option<Linking<OpenOrdersSettings>> = Some(Linking {
        link: OpenOrdersSettings::link,
        with_link: OpenOrdersSettings::with_link,
        with_market: None,
    });
}
