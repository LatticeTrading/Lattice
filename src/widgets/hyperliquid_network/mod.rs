//! The Hyperliquid Network: how Hyperliquid itself is doing, in a grid of
//! figures. The HYPE its Assistance Fund holds and what a coin of it cost,
//! what the fund bought in 24 hours, the revenue of the last full day and of
//! 30 days, the HYPE staked and what that yields, the circulating supply,
//! and the auctions for listing a perpetual and a spot token, with their
//! price and the time left. Under them, a strip: when the figures are from,
//! and the credits of Hyperliquid and of DefiLlama, which counts the
//! revenue.
//!
//! Data (the widget's session, [`HyperliquidNetworkSession`] in
//! [`session`]): one watched request
//! ([`Ferris::watch_hyperliquid_network`](crate::data::ferris::Ferris::watch_hyperliquid_network)),
//! shared by every widget showing it and asked again every two minutes. A
//! part whose source did not answer shows dashes with the reason in their
//! tooltips, and the others stay. The time left of an auction is counted
//! down here. A hidden widget keeps its watch and makes nothing.
//!
//! It has no settings.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::HyperliquidNetworkSession, settings::HyperliquidNetworkSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Hyperliquid Network, as the registry lists it.
pub(crate) struct HyperliquidNetwork;

impl Widget for HyperliquidNetwork {
    const ID: &'static str = "hyperliquid-network";
    const TITLE: &'static str = "Hyperliquid Network";
    const DESCRIPTION: &'static str = "HYPE's buybacks, staking and supply, Hyperliquid's revenue, and the price and time left of its listing auctions.";
    const CATEGORY: Category = Category::Market;

    type Settings = HyperliquidNetworkSettings;
    type Session = HyperliquidNetworkSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        _settings: Signal<HyperliquidNetworkSettings>,
    ) -> HyperliquidNetworkSession {
        HyperliquidNetworkSession::new(scope, &services.ferris)
    }

    fn view(
        session: &Rc<HyperliquidNetworkSession>,
        _tab: &TabContext<HyperliquidNetworkSettings>,
    ) -> View {
        view::network_view(session)
    }
}
