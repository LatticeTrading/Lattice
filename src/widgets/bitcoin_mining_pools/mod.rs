//! The Bitcoin Mining Pools: who mines Bitcoin's blocks, from mempool.space
//! through Ferris, in a table: each pool's rank, name, the blocks it found
//! over a period, its share of all of them (with a bar), how far its share
//! of the hashrate moved over three months, its empty blocks, how alike its
//! blocks are to the ones mempool.space projected (their health), and how
//! the fees it collected compare with the projected ones.
//!
//! Over the table, a bar: the blocks found and the hashrate estimated from
//! them, and the period ranked; a title orders the rows by its column, and
//! again the other way round. Under it, a strip: how many pools show and
//! when the data is from, and the credit, which opens mempool.space's own
//! ranking.
//!
//! Data (the widget's session, [`BitcoinMiningPoolsSession`] in [`session`]):
//!
//! - It watches Ferris's pool ranking of its period
//!   ([`Ferris::watch_bitcoin_pools`](crate::data::ferris::Ferris::watch_bitcoin_pools)),
//!   one request every widget ranking the same period shares, asked again
//!   every ten minutes, and the larger pools' weekly shares over three
//!   months
//!   ([`Ferris::watch_bitcoin_dominance`](crate::data::ferris::Ferris::watch_bitcoin_dominance)),
//!   at the same pace, joined by name. Ferris proxies and caches
//!   mempool.space: the app never asks it itself.
//! - While it shows, a new ranking or another order makes its table again.
//!   A hidden widget keeps its watches and does none of it.
//!
//! Settings ([`BitcoinMiningPoolsSettings`]: the period and the order) are saved
//! in its tab record; its controls are its own bar and titles, so it has
//! no settings panel.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::BitcoinMiningPoolsSession, settings::BitcoinMiningPoolsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Bitcoin Mining Pools, as the registry lists it.
pub(crate) struct BitcoinMiningPools;

impl Widget for BitcoinMiningPools {
    const ID: &'static str = "bitcoin-mining-pools";
    const TITLE: &'static str = "Bitcoin Mining Pools";
    const DESCRIPTION: &'static str = "Rank Bitcoin's mining pools by the blocks they found over a period, with their share of the network and how it moved, from mempool.space.";
    const CATEGORY: Category = Category::Market;

    type Settings = BitcoinMiningPoolsSettings;
    type Session = BitcoinMiningPoolsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BitcoinMiningPoolsSettings>,
    ) -> BitcoinMiningPoolsSession {
        BitcoinMiningPoolsSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its bar, its table and its strip, for the period and the order its
    /// tab's settings name.
    fn view(
        session: &Rc<BitcoinMiningPoolsSession>,
        tab: &TabContext<BitcoinMiningPoolsSettings>,
    ) -> View {
        view::pools_view(session, tab)
    }
}
