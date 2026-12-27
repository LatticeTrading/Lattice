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
//!   streams ([`Ferris::live_candles`](crate::data::ferris::Ferris::live_candles):
//!   the bar forming, with no history asked for); else the last price of
//!   its statistics.
//! - The last 24 hours (the change, the high and the low) are the
//!   exchange's own, from the statistics the widget polls anyway
//!   (`priceChange24h`, where the capabilities advertise it): the venue's
//!   24h percentage, or its mark price against the day's opening price
//!   where the venue publishes that and no percentage (Hyperliquid). A
//!   figure that is stale or unavailable reads as absent, with why in its
//!   tooltip.
//! - A figure the statistics do not carry is read from the market's
//!   hourly candles, whose history is asked for only then
//!   ([`Ferris::candles`](crate::data::ferris::Ferris::candles), the feed a
//!   1h chart of the market shares): all three on a backend or a venue
//!   without the statistic (Variational, TxFlow), the high and
//!   the low on Hyperliquid, Phoenix and Nado, the change on Bybit's
//!   options. That window starts with the candle that holds the moment 24
//!   hours ago, so it is exact to the hour.
//! - The statistics are the market's row in its exchange's statistics
//!   ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)),
//!   one shared request per scope of the exchange's product, asked for
//!   every field, as the Market Screener asks: a screener in the workspace
//!   and this widget poll once between them. A statistic the exchange does
//!   not publish, did not send or marks unavailable (Binance's open
//!   interest, until Ferris has read this market's) reads as absent, with
//!   why in its tooltip; never as zero.
//! - A hidden widget keeps its candles and its statistics, so showing it
//!   again is instant; while it shows, the figures are made again a frame
//!   after a price arrives and once a second ([`figures`], which is where
//!   every figure is worked out).
//!
//! Under the statistics it can show what the exchange says of the contract
//! ([`details`]: its facts, its leverage tiers, its index and a liquidation
//! calculator), each block where its settings ask for it: until one does,
//! nothing of it is asked.
//!
//! Settings ([`MarketDataSettings`]: the market, the link color and the
//! details shown) are saved in its tab record. It is linkable: it shows the market sent to its
//! link color from the Everything Bar's search. Its own bar and its
//! settings panel ([`panel`]) both open the market picker.

mod details;
pub(in crate::widgets) mod figures;
mod panel;
pub(in crate::widgets) mod session;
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
            services.markets.clone(),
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
        with_market: Some(MarketDataSettings::with_linked_market),
    });
}
