//! The Running TWAPs: who is working a large order on Hyperliquid right now.
//! A TWAP trades a size in slices over a time its owner set, so what is left
//! of it is flow still to come. A row per order, the one with the most left
//! first: its market and side, its wallet, what it is worth, what is left,
//! how much is filled, its average price and the time it has left. A line
//! over the rows sums what is left to buy and to sell.
//!
//! - What is left is what is not filled, at the last price. An order whose
//!   fills Ferris has not read yet has a dash there, stands last and is in
//!   neither sum, whose tooltip says how many are not.
//! - An order is behind schedule when the share of it filled lags the share
//!   of its time gone by ten points or more, both as they were when Ferris
//!   made the list.
//! - The list knows the orders that traded since Ferris began to watch,
//!   which its strip says.
//!
//! Data (the widget's session, [`TwapsSession`] in [`session`]): the list
//! ([`crate::data::ferris::twaps`]) every fifteen seconds while the widget
//! shows, and not at all while it does not. The rows are made again when it
//! arrives and once a second, for the time left; one whose time is up goes.
//!
//! Settings ([`RunningTwapsSettings`]: the least an order is worth, the side,
//! the link color) are saved in its tab record; the pane's gear opens the
//! first two ([`panel`]).
//!
//! Linking: a press on a row's market sends it to the widget's link color;
//! the widget itself takes none. A press on its wallet opens the wallet's
//! card.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::TwapsSession, settings::RunningTwapsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Running TWAPs, as the registry lists it.
pub(crate) struct RunningTwaps;

impl Widget for RunningTwaps {
    const ID: &'static str = "running-twaps";
    const TITLE: &'static str = "Running TWAPs";
    const DESCRIPTION: &'static str =
        "See the large TWAP orders in progress on Hyperliquid, whose they are and what is left.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = RunningTwapsSettings;
    type Session = TwapsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<RunningTwapsSettings>,
    ) -> TwapsSession {
        TwapsSession::new(
            scope,
            services.ferris.clone(),
            services.markets.finder(),
            settings,
        )
    }

    /// Its sums, its table and its strip, for the orders its tab's settings
    /// ask for.
    fn view(session: &Rc<TwapsSession>, tab: &TabContext<RunningTwapsSettings>) -> View {
        view::twaps_view(session, tab)
    }

    fn panel(
        _session: &Rc<TwapsSession>,
        tab: &TabContext<RunningTwapsSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    const LINKING: Option<Linking<RunningTwapsSettings>> = Some(Linking {
        link: RunningTwapsSettings::link,
        with_link: RunningTwapsSettings::with_link,
        with_market: None,
    });
}
