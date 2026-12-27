//! The Yields: what lending, staking and saving pay beside a perpetual's
//! funding. The linked perpetual's funding a year on top, then the rates to
//! hold against it, one a row: of its coin and of the dollar.
//!
//! - Every rate is percent a year, not compounded, as funding is
//!   ([`crate::data::ferris::yields`]); a cell's tooltip has the compounded
//!   one its source gives.
//! - "With short perp" is a rate on the coin itself and the perpetual's
//!   funding added up: what holding the coin there and shorting the perpetual
//!   pays now, before costs. Positive funding is what a short receives. A rate
//!   on dollars has none, and without funding there is none: a dash that says
//!   why.
//! - A coin nothing is listed of has the dollar rates, and is said to have
//!   none of its own. A spot market has no funding, and so no funding row.
//!
//! Data (the widget's session, [`YieldsSession`] in [`session`]): every rate
//! in one request all such widgets share, and the statistics of the market's
//! exchange, asked for the fields the Funding Arb Finder asks for, so the two
//! share them. A hidden widget keeps both and makes no table.
//!
//! Settings ([`YieldsSettings`]: the market, which rates, the order, the
//! columns and the link color) are saved in its tab record. Its own bar picks
//! the market and which rates, its titles order the rows and move the columns,
//! and the pane's gear opens the rest ([`panel`]).
//!
//! Linking: a market sent to its color becomes the one its rates are held
//! against. A row is no market, so it sends none.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::YieldsSession, settings::YieldsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Yields, as the registry lists them.
pub(crate) struct Yields;

impl Widget for Yields {
    const ID: &'static str = "yields";
    const TITLE: &'static str = "Yields";
    const DESCRIPTION: &'static str =
        "Hold a perpetual's funding against what lending, staking and saving pay.";
    const CATEGORY: Category = Category::Market;

    type Settings = YieldsSettings;
    type Session = YieldsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<YieldsSettings>,
    ) -> YieldsSession {
        YieldsSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its bar, the funding and the table, for the market its tab's settings
    /// name.
    fn view(session: &Rc<YieldsSession>, tab: &TabContext<YieldsSettings>) -> View {
        view::yields_view(session, tab)
    }

    fn panel(_session: &Rc<YieldsSession>, tab: &TabContext<YieldsSettings>) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    const LINKING: Option<Linking<YieldsSettings>> = Some(Linking {
        link: YieldsSettings::link,
        with_link: YieldsSettings::with_link,
        with_market: Some(YieldsSettings::with_linked_market),
    });
}
