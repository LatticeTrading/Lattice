//! The Options Chain: one coin's options on one venue, an expiry at a time:
//! a row a strike, its call at the left and its put at the right, or a plot
//! of what is open at each strike.
//!
//! From the top: a bar with the selects of the chain (`Deribit BTC`), the
//! expiry and the view; in the table's, what names the two sides, with the forward and the volatility at
//! it between them; the table; and a strip that says when the open interest
//! is from and credits the venue.
//!
//! - The columns of both sides read outward from the strike, so a side's
//!   quotes are beside it and the puts mirror the calls. Those of one side
//!   are moved and hidden with the other's.
//! - The table opens at the forward: the first strike over it is in the
//!   accent. What is in the money there is tinted.
//! - Prices are in dollars, or in the coin where the chain settles in it and
//!   the settings say so: the dollar price over the expiry's forward, which
//!   is how the venue quotes it.
//!
//! The other view ([`interest_view`]) draws the open interest or the volume
//! by strike ([`interest`]), calls up and puts down, of the expiry or of all
//! of them added up, with the forward and max pain marked. Each venue has a
//! max pain of its own, and one an expiry. A contract that does not say
//! its open interest is in no sum, and the strip says how many do not.
//!
//! Data (the widget's session, [`OptionsChainSession`] in [`session`]): the
//! list of what the venues have and the chain the settings name
//! ([`OptionsFeed`](crate::widgets::common::options::OptionsFeed)), both
//! shared requests. A hidden widget keeps them and makes nothing of them.
//!
//! Settings ([`OptionsChainSettings`]: the chain, the expiry, the view and what
//! its bars are, the columns, the prices, the link color) are saved in its tab record; the pane's gear
//! opens those the bar does not hold ([`panel`]).
//!
//! Linking: a market sent to the widget's color changes its coin. Nothing
//! here is sent: no other widget can show a contract.

mod board;
mod interest;
mod interest_view;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::OptionsChainSession, settings::OptionsChainSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Options Chain, as the registry lists it.
pub(crate) struct OptionsChain;

impl Widget for OptionsChain {
    const ID: &'static str = "options-chain";
    const TITLE: &'static str = "Options Chain";
    const DESCRIPTION: &'static str =
        "A coin's calls and puts by strike on Deribit, Bybit or Binance, one expiry at a time.";
    const CATEGORY: Category = Category::Market;

    type Settings = OptionsChainSettings;
    type Session = OptionsChainSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<OptionsChainSettings>,
    ) -> OptionsChainSession {
        OptionsChainSession::new(scope, services.ferris.clone(), settings)
    }

    fn view(session: &Rc<OptionsChainSession>, tab: &TabContext<OptionsChainSettings>) -> View {
        view::chain_view(session, tab)
    }

    fn panel(
        _session: &Rc<OptionsChainSession>,
        tab: &TabContext<OptionsChainSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    const LINKING: Option<Linking<OptionsChainSettings>> = Some(Linking {
        link: OptionsChainSettings::link,
        with_link: OptionsChainSettings::with_link,
        with_market: Some(OptionsChainSettings::with_linked_market),
    });
}
