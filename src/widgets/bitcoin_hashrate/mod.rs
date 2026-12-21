//! The Bitcoin Hashrate: the computing power securing Bitcoin and the
//! difficulty that follows it, from mempool.space through Ferris, on the
//! Chart's plot, with the difficulty epoch under way.
//!
//! The hashrate (a point a day) or the difficulty (a step a retarget) is
//! plotted over a period. Over the plot, a badge each for the period and
//! the measure, which open their menus, and under them the latest figure
//! and how far it moved over the period. Under the plot, the epoch: how
//! much of its 2,016 blocks is mined, on a track, and a cell each for what
//! the next retarget is estimated to change, when it is due, what the last
//! one changed, and how far apart this epoch's blocks come. Then a strip:
//! the hashrate and the difficulty now and when the data is from, and the
//! credit, which opens mempool.space's own chart.
//!
//! Data (the widget's session, [`BitcoinHashrateSession`] in [`session`]):
//!
//! - It watches Ferris's hashrate of its period
//!   ([`Ferris::watch_bitcoin_hashrate`](crate::data::ferris::Ferris::watch_bitcoin_hashrate)),
//!   asked again every ten minutes, and its difficulty epoch
//!   ([`Ferris::watch_bitcoin_epoch`](crate::data::ferris::Ferris::watch_bitcoin_epoch)),
//!   asked again every minute; each is one request every widget showing
//!   the same shares. One reply carries the hashrate and the retargets.
//!   Ferris proxies and caches mempool.space: the app never asks it
//!   itself.
//! - While it shows, a new reply, another period or another measure draws
//!   the plot and makes the epoch's figures again. A hidden widget keeps
//!   its watches and does none of it.
//!
//! Settings ([`BitcoinHashrateSettings`]: the period, the measure, the
//! epoch's figures and the grid) are saved in its tab record; the badges
//! set the first two, and its settings panel all of them.
//!
//! The period, the measure, the plot, its figures and the strip are the
//! shared plot of a measure over a period ([`period_plot`]), which the
//! Bitcoin Mempool is too; the epoch is this widget's own.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::BitcoinHashrateSession, settings::BitcoinHashrateSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, common::bitcoin::period_plot, host::Widget},
};

/// The Bitcoin Hashrate, as the registry lists it.
pub(crate) struct BitcoinHashrate;

impl Widget for BitcoinHashrate {
    const ID: &'static str = "bitcoin-hashrate";
    const TITLE: &'static str = "Bitcoin Hashrate";
    const DESCRIPTION: &'static str = "Chart Bitcoin's hashrate and difficulty over time, with the progress of the difficulty epoch and the next retarget, from mempool.space.";
    const CATEGORY: Category = Category::Charts;

    type Settings = BitcoinHashrateSettings;
    type Session = BitcoinHashrateSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BitcoinHashrateSettings>,
    ) -> BitcoinHashrateSession {
        BitcoinHashrateSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its plot, the epoch and its strip, as its tab's settings say.
    fn view(
        session: &Rc<BitcoinHashrateSession>,
        tab: &TabContext<BitcoinHashrateSettings>,
    ) -> View {
        view::hashrate_view(session, tab)
    }

    /// The period, the measure, the epoch's figures under the plot, and
    /// the grid.
    fn panel(
        _session: &Rc<BitcoinHashrateSession>,
        tab: &TabContext<BitcoinHashrateSettings>,
    ) -> Option<Overlay> {
        let epoch = period_plot::switch_row(
            tab,
            "Difficulty Epoch",
            BitcoinHashrateSettings::epoch,
            BitcoinHashrateSettings::with_epoch,
        );
        Some(period_plot::panel(tab, Self::TITLE, vec![epoch]))
    }
}
