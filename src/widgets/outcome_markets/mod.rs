//! The Outcome Markets: what Hyperliquid's outcome markets make of events
//! to come. A table with a row a market ("BTC touches 55,000"): its
//! probability, how far that moved in 24 hours, how far the level is from the
//! coin's price now, when it expires, what was traded in 24 hours and the
//! shares outstanding. A question with several outcomes (the Fed's next
//! decision) has a row of its own, and its outcomes indented under it. Under
//! the table, the price of one outcome over time: of the row last pressed,
//! the first one's until then.
//!
//! Over the table, a bar: a search, the coin its rows are of while there is
//! one, and the group. Under everything a strip: how many markets show, that
//! they are thinly traded, and Hyperliquid's credit.
//!
//! Data (the widget's session, [`OutcomesSession`] in [`session`]):
//!
//! - The list ([`crate::data::ferris::outcomes`]) is one watched request,
//!   shared and asked again every minute. A search, a group and a coin pick
//!   from it and ask nothing.
//! - While the widget shows, the mark prices of the coins the markets are
//!   about, from Hyperliquid's own stream, for the distances; and the
//!   history of the outcome charted, every minute. A pane too short for both
//!   has no chart, and one that does not show is not asked for.
//!
//! Settings ([`OutcomeMarketsSettings`]: the group, the coin, the order, the
//! chart, the link color) are saved in its tab record; the bar and the titles
//! set the first three, the pane's gear the chart ([`panel`]).
//!
//! Linking, off until a color is picked: a market sent to the widget's color
//! leaves the rows of its coin, and a press on a row of a coin sends that
//! coin's perpetual on Hyperliquid.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::OutcomesSession, settings::OutcomeMarketsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Outcome Markets, as the registry lists them.
pub(crate) struct OutcomeMarkets;

impl Widget for OutcomeMarkets {
    const ID: &'static str = "outcome-markets";
    const TITLE: &'static str = "Outcome Markets";
    const DESCRIPTION: &'static str = "What Hyperliquid's outcome markets make of Fed decisions, price levels and other events, over time.";
    const CATEGORY: Category = Category::Market;

    type Settings = OutcomeMarketsSettings;
    type Session = OutcomesSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<OutcomeMarketsSettings>,
    ) -> OutcomesSession {
        OutcomesSession::new(scope, services, settings)
    }

    fn view(session: &Rc<OutcomesSession>, tab: &TabContext<OutcomeMarketsSettings>) -> View {
        view::markets_view(session, tab)
    }

    fn panel(
        _session: &Rc<OutcomesSession>,
        tab: &TabContext<OutcomeMarketsSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    const LINKING: Option<Linking<OutcomeMarketsSettings>> = Some(Linking {
        link: OutcomeMarketsSettings::link,
        with_link: OutcomeMarketsSettings::with_link,
        with_market: Some(OutcomeMarketsSettings::with_linked_market),
    });
}
