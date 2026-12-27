//! The Liquidation Map: at which prices the large positions that are open
//! now would be forced out. The price runs across with the mark in the
//! middle: longs that would be liquidated below it on the left, shorts above
//! it on the right, a bar a step of the price with what they are worth, and
//! a line that adds them up from the mark outward.
//!
//! Where the Liquidation Feed lists forced closes that have happened, this
//! shows what is waiting. It is no forecast, and it is seldom all there is:
//! the strip under the plot always says what part of the open interest is on
//! it.
//!
//! Data (the widget's session, [`MapSession`] in [`session`]):
//!
//! - Ferris's census of the exchanges whose accounts are public
//!   ([`crate::data::ferris::census`]): which markets there are and how much
//!   of each is known, and the positions of the coin the settings name on
//!   each exchange shown. Each is asked again once a minute, and shared by
//!   every widget showing the same.
//! - The connected wallet's own margin reports, the requests the Positions
//!   and the Risk Monitor share, for where its own positions are liquidated.
//!   Those two are the place for the user's own risk: the map only marks the
//!   price.
//!
//! How positions become bars is in [`tally`], as plain functions. The
//! exchanges stand on each other by how far a price is from each one's own
//! mark, in percent; the axis has the first one's prices.
//!
//! Jupiter is offered beside the two shown at first, where Ferris counts it.
//! It trades against a pool: closing a position there moves no price.
//!
//! A press on a price pins a move there: the bars it takes out stay filled,
//! and a line an exchange says what closing them would do to the price, by
//! the exchange's order book, and whom that would force out next
//! ([`cascade`]). The pin is the session's and is not saved. Escape, a second
//! press on it or another coin takes it away, and only while there is one are
//! the books followed.
//!
//! Settings ([`LiquidationMapSettings`]) are saved in its tab record. Its own
//! bar picks the coin and the range, and the pane's gear opens the rest
//! ([`panel`]).
//!
//! Linking: a market sent to its color is mapped by its coin, whichever
//! exchange it is on.

mod cascade;
mod panel;
pub(in crate::widgets) mod session;
pub(in crate::widgets) mod settings;
mod tally;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::MapSession, settings::LiquidationMapSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Liquidation Map, as the registry lists it.
pub(crate) struct LiquidationMap;

impl Widget for LiquidationMap {
    const ID: &'static str = "liquidation-map";
    const TITLE: &'static str = "Liquidation Map";
    const DESCRIPTION: &'static str = "See at which prices a coin's large open positions would be liquidated. Press a price to \
         see what a move there would set off.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = LiquidationMapSettings;
    type Session = MapSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<LiquidationMapSettings>,
    ) -> MapSession {
        MapSession::new(scope, services, settings)
    }

    /// Its bar, its plot and what part of the open interest that is.
    fn view(session: &Rc<MapSession>, tab: &TabContext<LiquidationMapSettings>) -> View {
        view::map_view(session, tab)
    }

    fn panel(
        session: &Rc<MapSession>,
        tab: &TabContext<LiquidationMapSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(session, tab))
    }

    const LINKING: Option<Linking<LiquidationMapSettings>> = Some(Linking {
        link: LiquidationMapSettings::link,
        with_link: LiquidationMapSettings::with_link,
        with_market: Some(LiquidationMapSettings::with_linked_market),
    });
}
