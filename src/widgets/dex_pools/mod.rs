//! The DEX Pools: where a coin trades on decentralized exchanges. Its
//! largest pools in a table, each with its pair, exchange and chain, what is
//! in it, what traded in it over 24 hours, its price, and how far that is
//! from the market the widget is linked to, in basis points.
//!
//! It shows where liquidity sits, and nothing to arbitrage: a small gap is
//! the pool's fee and the age of its price, which is up to five minutes old
//! beside a live one. The pools are the largest and not all of them, so
//! nothing here is a total.
//!
//! Data (the widget's session, [`DexPoolsSession`] in [`session`]):
//!
//! - One watched request a coin and least liquidity
//!   ([`crate::data::ferris::dex_pools`]), shared by every widget showing the
//!   same. Ferris is told the market by its catalog id
//!   ([`Directory::market_id`](crate::data::markets::Directory::market_id)),
//!   so a stock does not show the pools of a coin that is called the same.
//! - Ferris loads a coin's chains one after another: what is there shows,
//!   and is asked for again until all of it is.
//! - The market's price is that of its newest candle, streamed while the
//!   widget shows ([`session::Reference`]). The gap is worked out here from
//!   it, for a market priced in dollars, over how many coins one of its is.
//!
//! Settings ([`DexPoolsSettings`]: the market, the least liquidity, the order
//! and the link color) are saved in its tab record; its own bar picks the
//! first two, and its titles order the rows.
//!
//! Linking: a market sent to its color becomes the one whose coin shows. A
//! press on a row opens the pool's page.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::DexPoolsSession, settings::DexPoolsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The DEX Pools, as the registry lists it.
pub(crate) struct DexPools;

impl Widget for DexPools {
    const ID: &'static str = "dex-pools";
    const TITLE: &'static str = "DEX Pools";
    const DESCRIPTION: &'static str =
        "See a coin's largest pools on decentralized exchanges, and their price against a market.";
    const CATEGORY: Category = Category::Market;

    type Settings = DexPoolsSettings;
    type Session = DexPoolsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<DexPoolsSettings>,
    ) -> DexPoolsSession {
        DexPoolsSession::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its bar, its table and its strip, for the market its tab's settings
    /// name.
    fn view(session: &Rc<DexPoolsSession>, tab: &TabContext<DexPoolsSettings>) -> View {
        view::pools_view(session, tab)
    }

    const LINKING: Option<Linking<DexPoolsSettings>> = Some(Linking {
        link: DexPoolsSettings::link,
        with_link: DexPoolsSettings::with_link,
        with_market: Some(DexPoolsSettings::with_linked_market),
    });
}
