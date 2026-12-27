//! The Market Totals: every perpetual and future Ferris records, added up
//! by exchange or by coin, in a table: open interest and its share, how it
//! moved in a day, the day's volume and its share, the funding weighted by
//! open interest, and how many markets that is. The exchanges are compared, too:
//! volume over open interest, the spread and the depth within 10 basis points
//! on one coin, and how each one's volume moves with the largest's, minute by
//! minute.
//!
//! Its bar has the one choice, exchanges or coins, and with coins a field
//! that searches them; a title orders the rows by its column, and again the
//! other way round, and dragged it moves its column. Under the table, a
//! strip: what everything recorded adds up to, and of how many exchanges,
//! since it is never the whole market. Open interest counts each contract
//! once; the volumes are those the exchanges publish.
//!
//! Data (the widget's session, [`TotalsSession`] in [`session`]):
//!
//! - It watches the one list its settings name
//!   ([`Ferris::market_totals_query`](crate::data::ferris::Ferris::market_totals_query)),
//!   a request every widget showing it shares, asked again every minute,
//!   which is how often Ferris adds them up. A search is over the coins it
//!   has, and asks nothing.
//! - The comparison is a request of its own
//!   ([`Ferris::exchange_comparison_query`](crate::data::ferris::Ferris::exchange_comparison_query)),
//!   asked only while exchanges and one of its columns show, and joined to
//!   the list by the exchange's id.
//! - While it shows, a new list, another search or another order makes its
//!   table again. A hidden widget keeps its watch and does none of it.
//!
//! Settings ([`MarketTotalsSettings`]: the list, the order, the columns shown
//! and their places, the coin the exchanges are compared by, and the link
//! color) are saved in its tab record; the
//! pane's gear opens the columns and that coin ([`panel`]).
//!
//! Linking: a coin pressed sends its largest market to the link color, found
//! in the app's market directory; an exchange is no market to send.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::TotalsSession, settings::MarketTotalsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Market Totals, as the registry lists it.
pub(crate) struct MarketTotals;

impl Widget for MarketTotals {
    const ID: &'static str = "market-totals";
    const TITLE: &'static str = "Market Totals";
    const DESCRIPTION: &'static str =
        "Add up open interest, volume and funding by exchange or by coin.";
    const CATEGORY: Category = Category::Market;

    type Settings = MarketTotalsSettings;
    type Session = TotalsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<MarketTotalsSettings>,
    ) -> TotalsSession {
        TotalsSession::new(
            scope,
            services.ferris.clone(),
            services.markets.finder(),
            settings,
        )
    }

    /// Its bar, its table and its strip, for the list its tab's settings
    /// name.
    fn view(session: &Rc<TotalsSession>, tab: &TabContext<MarketTotalsSettings>) -> View {
        view::totals_view(session, tab)
    }

    fn panel(
        _session: &Rc<TotalsSession>,
        tab: &TabContext<MarketTotalsSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }

    /// The color its coins' markets are sent to; it takes none.
    const LINKING: Option<Linking<MarketTotalsSettings>> = Some(Linking {
        link: MarketTotalsSettings::link,
        with_link: MarketTotalsSettings::with_link,
        with_market: None,
    });
}
