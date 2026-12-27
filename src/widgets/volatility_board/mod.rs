//! The Volatility Board: what options say a coin will move, and what it did.
//! Its bar picks the chain (a venue's options on a coin) and one of three
//! views:
//!
//! - Term structure: a volatility by expiry, days across by their square
//!   root, over a table of the expiries: days left, forward, the volatility
//!   at the money, the 25-delta risk reversal and butterfly, and one
//!   standard deviation either side of the forward. A press on the title of
//!   one of the three volatilities plots it;
//! - Smile: the volatility by strike, or by delta, a line an expiry. A
//!   strike's volatility is that of the option out of the money there, which
//!   is the one that trades. Options with less than a hundredth's delta are
//!   left out: their volatility is a formula's, and would flatten the rest;
//! - History: DVOL, Deribit's index of what options price for the next 30
//!   days, against what the coin did over the last 30, and their difference.
//!
//! A figure the venue does not give is a dash, and a gap in its line.
//!
//! Data (the widget's session, [`BoardSession`] in [`session`]): the options
//! service ([`OptionsFeed`](crate::widgets::common::options::OptionsFeed)),
//! asked for the expiries alone while the term structure shows, for every
//! contract while the smile does, and for no chain while the history does,
//! which is a request of its own then.
//!
//! Settings ([`BoardSettings`]: the chain, the view, the measure plotted, the
//! smile's expiries and axis, the history's range and the link color) are
//! saved in its tab record, each picked where it shows.
//!
//! Linking: a market sent to its color changes the coin and keeps the venue.

mod curves;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::BoardSession, settings::BoardSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Volatility Board, as the registry lists it.
pub(crate) struct VolatilityBoard;

impl Widget for VolatilityBoard {
    const ID: &'static str = "volatility-board";
    const TITLE: &'static str = "Volatility Board";
    const DESCRIPTION: &'static str =
        "Implied volatility by expiry and by strike, and against what a coin really did.";
    const CATEGORY: Category = Category::Charts;

    type Settings = BoardSettings;
    type Session = BoardSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BoardSettings>,
    ) -> BoardSession {
        BoardSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its bar, the view its tab's settings name, and its strip.
    fn view(session: &Rc<BoardSession>, tab: &TabContext<BoardSettings>) -> View {
        view::board_view(session, tab)
    }

    const LINKING: Option<Linking<BoardSettings>> = Some(Linking {
        link: BoardSettings::link,
        with_link: BoardSettings::with_link,
        with_market: Some(BoardSettings::with_linked_market),
    });
}
