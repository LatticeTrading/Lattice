//! The Market Data: one market as a tile. Its price, large; how far that is
//! from where it was 24 hours ago; the low and the high of those 24 hours,
//! with where the price sits between them; its 24h volume; and for a
//! derivative its funding rate, open interest, mark and index price.
//!
//! Data (the widget's session, [`MarketDataSession`] in [`session`]):
//!
//! - The price is the exchange's own stream where the app has one
//!   ([`Prices`](crate::data::Prices): the middle of the best bid and offer
//!   of a perpetual on Hyperliquid or Lighter), followed while the widget
//!   shows; else the close of the market's newest candle, which Ferris
//!   streams; else the last price of its statistics.
//! - The last 24 hours are read from the market's hourly candles
//!   ([`Ferris::candles`](crate::data::ferris::Ferris::candles), the feed a
//!   1h chart of the market shares): Ferris's statistics carry no change,
//!   high or low. The window starts with the candle that holds the moment
//!   24 hours ago, so it is exact to the hour.
//! - The statistics are the market's row in its exchange's statistics
//!   ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)),
//!   one shared request per scope of the exchange's product, asked for
//!   every field, as the Market Screener asks: a screener in the workspace
//!   and this widget poll once between them. A statistic the exchange does
//!   not publish (open interest in bulk on Binance), did not send or marks
//!   unavailable reads as absent, with why in its tooltip; never as zero.
//! - A hidden widget keeps its candles and its statistics, so showing it
//!   again is instant; while it shows, the figures are made again a frame
//!   after a price arrives and once a second ([`figures`], which is where
//!   every figure is worked out).
//!
//! Settings ([`MarketDataSettings`]: the market and the link color) are
//! saved in its tab record. It is linkable: it shows the market sent to its
//! link color from the Everything Bar's search. Its own bar and its
//! settings panel ([`panel`]) both open the market picker.

mod figures;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::MarketDataSession, settings::MarketDataSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Market Data, as the registry lists it.
pub(crate) struct MarketData;

impl Widget for MarketData {
    const ID: &'static str = "market-data";
    const TITLE: &'static str = "Market Data";
    const DESCRIPTION: &'static str =
        "Watch one market's price, 24h range, volume and derivative statistics.";
    const CATEGORY: Category = Category::Market;

    type Settings = MarketDataSettings;
    type Session = MarketDataSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<MarketDataSettings>,
    ) -> MarketDataSession {
        MarketDataSession::new(
            scope,
            services.ferris.clone(),
            services.prices.clone(),
            settings,
        )
    }

    /// Its tile, for the market its tab's settings name.
    fn view(session: &Rc<MarketDataSession>, tab: &TabContext<MarketDataSettings>) -> View {
        view::market_view(session, tab)
    }

    fn panel(
        _session: &Rc<MarketDataSession>,
        tab: &TabContext<MarketDataSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }

    const LINKING: Option<Linking<MarketDataSettings>> = Some(Linking {
        link: MarketDataSettings::link,
        with_link: MarketDataSettings::with_link,
        with_market: MarketDataSettings::with_linked_market,
    });
}
