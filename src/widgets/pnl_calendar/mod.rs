//! The PnL Calendar: a month of an account's days (or of several accounts'
//! together, on one exchange or on several), each day a cell colored by
//! what its trades made or lost with the figure written in it; over them,
//! the month to step through and what it comes to (its total, how many of
//! its days ended up, its best and worst day, and how many days traded).
//!
//! Data (the widget's session, [`PnlCalendarSession`] in [`session`]):
//!
//! - A day's figure is summed from the account's trades
//!   ([`Portfolio::watch_fills`](crate::data::Portfolio::watch_fills), the
//!   request the Trade History shares, every five minutes): what they
//!   closed, less the fees paid for them ([`calendar::DayPnl`]). It is not
//!   read from the account's history
//!   ([`Performance`](crate::data::portfolio::Performance)): TxFlow
//!   publishes none (two points a period), Hyperliquid's month is sampled
//!   16 to 26 hours apart at times that are no day's start and its whole
//!   history a week apart, and only Lighter's is a sample a day; a history
//!   also counts open positions and funding, so a day read from it and one
//!   summed from trades would not be the same kind of figure in one
//!   calendar. Every exchange reports each trade with its time, what it
//!   closed and its fee, so every day is reckoned one way. Funding is in
//!   no trade and is not counted.
//! - The trades are the latest an exchange returns: 2,000 on Hyperliquid
//!   (an order's fills at one time counted once) and on TxFlow, 100 an
//!   account on Lighter. So the calendar reaches back to the oldest of
//!   them, which it says ([`calendar::Note`]); days before it show as not
//!   reported, not as days without trades, and there is no stepping to a
//!   month before it.
//! - Days are the clock's ([`calendar::day_of`]): they start at midnight at
//!   the offset the Everything Bar's clock is set to (UTC+0 by default),
//!   which the month's bar names.
//! - While it shows, each report, a step to another month and each
//!   midnight make the page again. A hidden widget makes none and keeps
//!   its watches.
//!
//! Settings ([`PnlCalendarSettings`]: the accounts) are saved in its tab
//! record; the month shown is the session's and starts at today's. The
//! pane's gear opens the settings, and so does the accounts' strip; with no
//! account the widget asks for one itself ([`view`]).
//!
//! It knows no exchange: what it shows is the portfolio's
//! ([`crate::data::portfolio`]), and what every account widget shares is
//! in [`crate::widgets::common::accounts`].

mod calendar;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::PnlCalendarSession, settings::PnlCalendarSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{
        Category, TabContext,
        common::accounts::{AccountSettings, account_panel},
        host::{Widget, WithAccount},
    },
};

/// The PnL Calendar, as the registry lists it.
pub(crate) struct PnlCalendar;

impl Widget for PnlCalendar {
    const ID: &'static str = "pnl-calendar";
    const TITLE: &'static str = "PnL Calendar";
    const DESCRIPTION: &'static str =
        "See what an account's trades made or lost each day of a month.";
    const CATEGORY: Category = Category::Portfolio;

    type Settings = PnlCalendarSettings;
    type Session = PnlCalendarSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<PnlCalendarSettings>,
    ) -> PnlCalendarSession {
        PnlCalendarSession::new(scope, services.portfolio.clone(), settings)
    }

    /// Its month, for the accounts its tab's settings name.
    fn view(session: &Rc<PnlCalendarSession>, tab: &TabContext<PnlCalendarSettings>) -> View {
        view::calendar_view(session, tab)
    }

    fn panel(
        session: &Rc<PnlCalendarSession>,
        tab: &TabContext<PnlCalendarSettings>,
    ) -> Option<Overlay> {
        Some(account_panel(
            tab,
            &session.portfolio,
            "PnL Calendar settings",
            [],
        ))
    }

    const WITH_ACCOUNT: Option<WithAccount<PnlCalendarSettings>> =
        Some(PnlCalendarSettings::with_account);
}
