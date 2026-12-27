//! The Bitcoin Mining: the computing power securing Bitcoin, the
//! difficulty that follows it and what its miners earn, from mempool.space
//! through Ferris, on the Chart's plot. It was the Bitcoin Hashrate, whose
//! id and name in the code it keeps.
//!
//! One measure is plotted over a period: the hashrate (a point a day), the
//! difficulty (a step a retarget), what a block earns its miner, the fees
//! in it, or their share of what it earns. Over the plot, a badge each for
//! the period and the measure, which open their menus, and under them the
//! latest figure and how far it moved over the period. Under the plot, what
//! goes with the measure: the epoch (how much of its 2,016 blocks is mined,
//! on a track, and a cell each for what the next retarget is estimated to
//! change, when it is due, what the last one changed, and how far apart
//! this epoch's blocks come), or a cell each for what miners earned over
//! the last day, the fees' share of it, the fees a block, and what an EH/s
//! earned. Then a strip: the hashrate and the difficulty now, or how many
//! blocks a point averages, and when the data is from, and the credit,
//! which opens mempool.space's own chart.
//!
//! Data (the widget's session, [`BitcoinHashrateSession`] in [`session`]):
//!
//! - It watches the history its measure is read from, over its period
//!   ([`Ferris::watch_bitcoin_mining`](crate::data::ferris::Ferris::watch_bitcoin_mining)):
//!   the hashrate with the retargets, or the blocks' revenue, never both.
//!   Under the first it watches the difficulty epoch
//!   ([`Ferris::watch_bitcoin_epoch`](crate::data::ferris::Ferris::watch_bitcoin_epoch)),
//!   asked again every minute; under the second the last day's rewards
//!   ([`Ferris::watch_bitcoin_rewards`](crate::data::ferris::Ferris::watch_bitcoin_rewards))
//!   and the hashrate now
//!   ([`Ferris::watch_bitcoin_overview`](crate::data::ferris::Ferris::watch_bitcoin_overview)).
//!   All but the epoch are asked again every ten minutes, and each is one
//!   request every widget showing the same shares. Ferris proxies and
//!   caches mempool.space: the app never asks it itself.
//! - While it shows, a new reply, another period or another measure draws
//!   the plot and makes the figures again. A hidden widget keeps its
//!   watches and does none of it.
//!
//! Settings ([`BitcoinHashrateSettings`]: the period, the measure, the
//! figures under the plot and the grid) are saved in its tab record; the
//! badges set the first two, and its settings panel all of them.
//!
//! The period, the measure, the plot, its figures and the strip are the
//! shared plot of a measure over a period ([`period_plot`]), which the
//! Bitcoin Mempool is too; what is under the plot is this widget's own.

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

/// The Bitcoin Mining, as the registry lists it.
pub(crate) struct BitcoinHashrate;

impl Widget for BitcoinHashrate {
    const ID: &'static str = "bitcoin-hashrate";
    const TITLE: &'static str = "Bitcoin Mining";
    const DESCRIPTION: &'static str = "Chart Bitcoin's hashrate, difficulty, miner revenue and fees over time, with the next retarget and what miners earned in a day, from mempool.space.";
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

    /// Its plot, the figures under it and its strip, as its tab's settings
    /// say.
    fn view(
        session: &Rc<BitcoinHashrateSession>,
        tab: &TabContext<BitcoinHashrateSettings>,
    ) -> View {
        view::hashrate_view(session, tab)
    }

    /// The period, the measure, the figures under the plot, and the grid.
    fn panel(
        _session: &Rc<BitcoinHashrateSession>,
        tab: &TabContext<BitcoinHashrateSettings>,
    ) -> Option<Overlay> {
        let figures = period_plot::switch_row(
            tab,
            "Show Figures",
            BitcoinHashrateSettings::figures,
            BitcoinHashrateSettings::with_figures,
        );
        Some(period_plot::panel(tab, Self::TITLE, vec![figures]))
    }
}
