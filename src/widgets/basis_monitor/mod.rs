//! The Basis Monitor: a table of perpetuals and futures, each with its
//! mark, index and last price, how far its mark stands from its index in
//! basis points, its current and its last settled funding restated per
//! year, and a countdown to its next funding.
//!
//! What it shows of a market:
//!
//! - the basis is `(mark − index) / index × 10 000`, in basis points;
//! - funding is paid at intervals that differ by venue (Hyperliquid's
//!   hourly, most others' every eight hours), so a rate is compared per
//!   year: the API-supplied annualized equivalent the Funding Rates shows,
//!   read and written out by the Funding Rates' own code
//!   ([`funding_rates::session`](super::funding_rates::session)), not
//!   worked out again here;
//! - the countdown runs to the time the statistics give for the next
//!   funding (`funding.nextPaymentTimestamp`: Bybit, Binance, Aster and
//!   others publish one), while that time is still ahead. Several venues
//!   publish none (Hyperliquid, Extended, Lighter, Perpl), and a figure
//!   not refreshed since its payment names a time already past: the
//!   countdown is then counted from how often the market pays
//!   (`paymentIntervalMs`) on the schedule venues keep, payments falling
//!   on multiples of the interval from midnight UTC. A market that says
//!   neither a time nor an interval, or an interval that does not divide
//!   a day, shows "—". One function says which
//!   ([`Funding::next_payment`](crate::data::ferris::market_stats::Funding::next_payment)),
//!   for any widget that shows a next funding.
//!
//! Data (the widget's session, [`BasisSession`] in [`session`]):
//!
//! - It watches the capabilities and, for each exchange and product with a
//!   watched market, that exchange's statistics scopes, asking for the mark,
//!   index and last prices, the funding and the last settled funding
//!   ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)):
//!   one shared request per scope. An exchange nobody watches is not polled,
//!   and a hidden widget keeps its watches.
//! - While it shows, the rows are made again whenever statistics arrive and
//!   once a second, for the countdowns. A hidden widget makes none.
//! - A market with nothing to show says why above the table: a spot market
//!   has no index or funding, an exchange may report no such statistics, a
//!   request may have failed.
//!
//! Settings ([`BasisMonitorSettings`]: the markets, the link color and a
//! switch per optional column) are saved in its tab record. The table edits
//! the markets ([`view`]); the pane's gear opens the switches ([`panel`]).
//!
//! Linking: a market sent to the widget's link color is watched first. A press on a
//! row's figures sends its market to the color; the market's own cell opens
//! the picker.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::BasisSession, settings::BasisMonitorSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Basis Monitor, as the registry lists it.
pub(crate) struct BasisMonitor;

impl Widget for BasisMonitor {
    const ID: &'static str = "basis-monitor";
    const TITLE: &'static str = "Basis Monitor";
    const DESCRIPTION: &'static str =
        "Track mark-index basis, annualized funding and the next funding across markets.";
    const CATEGORY: Category = Category::Market;

    type Settings = BasisMonitorSettings;
    type Session = BasisSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<BasisMonitorSettings>,
    ) -> BasisSession {
        BasisSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its table, for the markets and columns its tab's settings say.
    fn view(session: &Rc<BasisSession>, tab: &TabContext<BasisMonitorSettings>) -> View {
        view::basis_view(session, tab)
    }

    fn panel(
        _session: &Rc<BasisSession>,
        tab: &TabContext<BasisMonitorSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }

    const LINKING: Option<Linking<BasisMonitorSettings>> = Some(Linking {
        link: BasisMonitorSettings::link,
        with_link: BasisMonitorSettings::with_link,
        with_market: Some(BasisMonitorSettings::with_linked_market),
    });
}
