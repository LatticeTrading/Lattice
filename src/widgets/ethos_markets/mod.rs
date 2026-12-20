//! The Ethos Markets: Ethos Network's reputation markets, where trust and
//! distrust in a person are bought and sold, in a table: each one's rank
//! by what was traded in it over the last day, its person and their
//! handle, what trust and distrust in them cost, how the trust price moved
//! over the day, what was traded over the day and ever, what the market
//! holds, and the person's credibility score and its level.
//!
//! Over the table are a search field, which narrows the rows to the people
//! it names, and the unit amounts are counted in (WHUF, as the markets are
//! traded, or US dollars at Ethos's rate); a title orders the rows by its
//! column, and again the other way round. Under it, a strip: how many
//! markets show, what they hold and traded together and when the data is
//! from, and Ethos's credit, which opens its markets' page. Prices are
//! always in WHUF: a market's two add up to one.
//!
//! Data (the widget's session, [`EthosMarketsSession`] in [`session`]):
//!
//! - It watches Ferris's list of every market
//!   ([`Ferris::watch_ethos_markets`](crate::data::ferris::Ferris::watch_ethos_markets)),
//!   one request every widget showing the markets shares, asked again
//!   every minute. Ferris proxies and caches Ethos: the app never asks
//!   Ethos itself. One reply holds every market, so the search and the
//!   order ask for nothing.
//! - While it shows, a new list, another search or another order makes its
//!   table again. A hidden widget keeps its watch and does none of it.
//!
//! Settings ([`EthosMarketsSettings`]: the order and the unit) are saved
//! in its tab record; its controls are its own bar and titles, so it has
//! no settings panel.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::EthosMarketsSession, settings::EthosMarketsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Ethos Markets, as the registry lists it.
pub(crate) struct EthosMarkets;

impl Widget for EthosMarkets {
    const ID: &'static str = "ethos-markets";
    const TITLE: &'static str = "Ethos Markets";
    const DESCRIPTION: &'static str =
        "Rank Ethos Network's reputation markets by price, volume and credibility score.";
    const CATEGORY: Category = Category::Market;

    type Settings = EthosMarketsSettings;
    type Session = EthosMarketsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<EthosMarketsSettings>,
    ) -> EthosMarketsSession {
        EthosMarketsSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its bar, its table and its strip, for the order and the unit its
    /// tab's settings name.
    fn view(session: &Rc<EthosMarketsSession>, tab: &TabContext<EthosMarketsSettings>) -> View {
        view::markets_view(session, tab)
    }
}
