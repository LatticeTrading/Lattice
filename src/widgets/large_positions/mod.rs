//! The Large Positions: what the large wallets of the exchanges with public
//! accounts hold, and how that changed. A strip says which way they lean, all
//! of them and those that made money over the last 30 days, and what part of
//! the open interest they are. Under it a table, of the positions (the
//! largest first) or of the changes of the last day (the newest first), of
//! one coin or of all.
//!
//! Where the Liquidation Map shows at which prices the same positions would
//! be closed, this shows whose they are. It says what was read, and nothing
//! of what will come.
//!
//! Data (the widget's session, [`LargeSession`] in [`session`]):
//!
//! - Ferris's census ([`crate::data::ferris::census`]): the count of every
//!   exchange, which has the leans, the markets and their marks, and for each
//!   exchange shown the positions or the changes, whichever the table is of.
//!   Each is asked again once a minute, and shared by every widget showing
//!   the same.
//! - The leans are Ferris's, over every wallet followed: the positions listed
//!   are the large ones alone.
//! - Whose a numbered Lighter account is comes as on the Whale Tape
//!   ([`crate::widgets::whale_tape::traders`]).
//!
//! Settings ([`LargePositionsSettings`]) are saved in its tab record: its bar
//! picks the coin and the table, its titles order and move the columns, and
//! the pane's gear opens the rest ([`panel`]).
//!
//! Linking: a press on a row sends its market to the widget's link color, and
//! one on its wallet opens the wallet's card. It takes no market: it shows
//! many.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::LargeSession, settings::LargePositionsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Large Positions, as the registry lists it.
pub(crate) struct LargePositions;

impl Widget for LargePositions {
    const ID: &'static str = "large-positions";
    const TITLE: &'static str = "Large Positions";
    const DESCRIPTION: &'static str =
        "See what large wallets hold, which way they lean and what they changed.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = LargePositionsSettings;
    type Session = LargeSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<LargePositionsSettings>,
    ) -> LargeSession {
        LargeSession::new(scope, services, settings)
    }

    /// Its bar, its lean and its table.
    fn view(session: &Rc<LargeSession>, tab: &TabContext<LargePositionsSettings>) -> View {
        view::large_view(session, tab)
    }

    fn panel(
        session: &Rc<LargeSession>,
        tab: &TabContext<LargePositionsSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(session, tab))
    }

    const LINKING: Option<Linking<LargePositionsSettings>> = Some(Linking {
        link: LargePositionsSettings::link,
        with_link: LargePositionsSettings::with_link,
        with_market: None,
    });
}
