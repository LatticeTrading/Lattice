//! The Bitcoin Mempool: what waits to confirm on Bitcoin over time, from
//! mempool.space through Ferris, on the Chart's plot.
//!
//! One measure of the mempool is plotted over a period: the backlog (the
//! virtual size of everything waiting), the transactions waiting, what
//! comes in (virtual bytes a second), or the lowest fee rate the node
//! accepts. Over the plot, a badge each for the period and the measure,
//! which open their menus, and under them the latest figure and how far it
//! moved over the period. Under the plot, a strip: how many points show
//! and when they are from, and the credit, which opens mempool.space's
//! own chart.
//!
//! Data (the widget's session, [`BitcoinMempoolSession`] in [`session`]):
//!
//! - It watches Ferris's mempool history of its period
//!   ([`Ferris::watch_bitcoin_mempool_history`](crate::data::ferris::Ferris::watch_bitcoin_mempool_history)),
//!   one request every widget plotting the same period shares, asked again
//!   every minute over two hours or a day and every ten minutes over
//!   longer. One reply carries every measure. Ferris proxies and caches
//!   mempool.space: the app never asks it itself.
//! - While it shows, a new reply, another period or another measure draws
//!   the plot again. A hidden widget keeps its watch and draws nothing.
//!
//! Settings ([`BitcoinMempoolSettings`]: the period, the measure and the
//! grid) are saved in its tab record; the badges set the first two, and
//! its settings panel all of them.
//!
//! All of it but its measures and what its strip says is the shared plot
//! of a measure over a period ([`period_plot`]), which the Bitcoin
//! Hashrate is too.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::BitcoinMempoolSession, settings::BitcoinMempoolSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{
        Category, TabContext,
        common::bitcoin::period_plot::{self, PeriodPlot},
        host::Widget,
    },
};

/// The Bitcoin Mempool, as the registry lists it.
pub(crate) struct BitcoinMempool;

impl Widget for BitcoinMempool {
    const ID: &'static str = "bitcoin-mempool";
    const TITLE: &'static str = "Bitcoin Mempool";
    const DESCRIPTION: &'static str =
        "Chart Bitcoin's backlog of unconfirmed transactions over time, from mempool.space.";
    const CATEGORY: Category = Category::Charts;

    type Settings = BitcoinMempoolSettings;
    type Session = BitcoinMempoolSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BitcoinMempoolSettings>,
    ) -> BitcoinMempoolSession {
        PeriodPlot::new(scope, services.ferris.clone(), settings)
    }

    /// Its plot and its strip, for the period and the measure its tab's
    /// settings name.
    fn view(session: &Rc<BitcoinMempoolSession>, tab: &TabContext<BitcoinMempoolSettings>) -> View {
        view::mempool_view(session, tab)
    }

    /// The period, the measure and the grid.
    fn panel(
        _session: &Rc<BitcoinMempoolSession>,
        tab: &TabContext<BitcoinMempoolSettings>,
    ) -> Option<Overlay> {
        Some(period_plot::panel(tab, Self::TITLE, Vec::new()))
    }
}
