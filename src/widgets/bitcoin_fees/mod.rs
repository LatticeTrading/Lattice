//! The Bitcoin Fees: what a Bitcoin transaction pays to confirm now, from
//! mempool.space through Ferris.
//!
//! From the top: the fee rates mempool.space recommends, a cell each
//! (fastest, within half an hour, within an hour, economy, and the
//! minimum nodes relay), in sat/vB with their fractions kept; what waits
//! (how many transactions, their size and how many blocks that fills, the
//! fees they pay, and what the next block collects); and the blocks
//! mempool.space projects from the queue, a row each: when it is due, its
//! median rate, the rates through it, its fees, its transactions and its
//! size, the last one standing for all the rest of a deep queue; and the
//! 15 blocks mined last, a row each: its height, the pool that found it,
//! its median rate, its fees, its transactions and its age. A rate's
//! tooltip says how much waits at that rate or more. Under them, a strip:
//! when the data is from, and the credit, which opens mempool.space.
//!
//! Data (the widget's session, [`BitcoinFeesSession`] in [`session`]):
//!
//! - It watches Ferris's fee rates and projected blocks
//!   ([`Ferris::watch_bitcoin_fees`](crate::data::ferris::Ferris::watch_bitcoin_fees))
//!   its mempool
//!   ([`Ferris::watch_bitcoin_mempool`](crate::data::ferris::Ferris::watch_bitcoin_mempool))
//!   and, while they show, the mined blocks
//!   ([`Ferris::watch_bitcoin_blocks`](crate::data::ferris::Ferris::watch_bitcoin_blocks)),
//!   each one request every widget showing it shares, asked again every 30
//!   seconds. Ferris proxies and caches mempool.space: the app never asks
//!   it itself.
//! - While it shows, a new reply makes what it reads again. A hidden
//!   widget keeps its watches and does none of it.
//!
//! Settings ([`BitcoinFeesSettings`]: whether the projected and the mined
//! blocks show) are saved in its tab record and set in its settings panel
//! ([`panel`]).

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::BitcoinFeesSession, settings::BitcoinFeesSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Bitcoin Fees, as the registry lists it.
pub(crate) struct BitcoinFees;

impl Widget for BitcoinFees {
    const ID: &'static str = "bitcoin-fees";
    const TITLE: &'static str = "Bitcoin Fees";
    const DESCRIPTION: &'static str = "See what a Bitcoin transaction pays to confirm now: recommended fee rates, the backlog, the next blocks and the last ones mined, from mempool.space.";
    const CATEGORY: Category = Category::Market;

    type Settings = BitcoinFeesSettings;
    type Session = BitcoinFeesSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BitcoinFeesSettings>,
    ) -> BitcoinFeesSession {
        BitcoinFeesSession::new(scope, services.ferris.clone(), settings)
    }

    /// The rates, the backlog, and the projected and the mined blocks, over
    /// its strip.
    fn view(session: &Rc<BitcoinFeesSession>, tab: &TabContext<BitcoinFeesSettings>) -> View {
        view::fees_view(session, tab)
    }

    fn panel(
        _session: &Rc<BitcoinFeesSession>,
        tab: &TabContext<BitcoinFeesSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }
}
