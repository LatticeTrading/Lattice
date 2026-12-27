//! The Market Heatmap: the markets of one exchange as a treemap, each tile
//! as large as the market's 24h volume or open interest and colored by how
//! far its price moved in 24 hours (Lattice's own; the old app had none).
//!
//! Data (the widget's session, [`Heatmap`] in [`session`]):
//!
//! - It watches the capabilities and the statistics scopes of the exchange
//!   and product its settings choose: the very requests the Market Screener
//!   polls ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query),
//!   every field), so a screener in the workspace and the map share them.
//!   A hidden map keeps its watches, so showing it again is instant.
//! - While it shows, each new snapshot builds a
//!   [`Universe`](crate::data::ferris::universe::Universe), whose markets
//!   are sized in US dollars and ranked into the [`Board`](board::Board)
//!   the view lays out. A market without the measure is left out and
//!   counted, and one whose open interest Ferris has yet to read is said to
//!   be on its way; an exchange that publishes no open interest is sized by
//!   volume, and the widget says so.
//! - A tile's change is its statistics' own (`priceChange24h`, where the
//!   capabilities advertise it for the product): the venue's 24h
//!   percentage, or for a venue that publishes the day's opening price
//!   and no percentage (Hyperliquid, Phoenix) its mark price against that
//!   open. It rides the request the map already polls, so a map of such
//!   an exchange asks for nothing per market. A change that is stale or
//!   unavailable is not shown, and a strip says why.
//! - Only where the statistics carry no change (an older backend;
//!   Variational and TxFlow, which publish none) has each market
//!   shown its hourly candles of the last day asked for ([`change`]): what
//!   it traded at 24 hours ago, against what its statistics say it trades
//!   at now. Those requests are shared and started a few at a time.
//! - A tile's market is found in the app's market directory by the catalog
//!   id its statistics carry: that is how its candles are asked for. One
//!   shown that the directory does not list yet has its exchange's catalogs
//!   asked again ([`Markets::seek`](crate::data::Markets::seek)).
//! - Grouped by sector (`groupBy`, off as new), the same markets are laid
//!   out in a block per sector. Which market is in which is Ferris's to say
//!   ([`Ferris::sectors_query`](crate::data::ferris::Ferris::sectors_query)),
//!   asked for only while the map is grouped; without it the map shows
//!   ungrouped, and a strip says so.
//!
//! [`treemap`] is the layout alone, [`view`] draws the tiles and the
//! readout, and the pane's gear opens the settings ([`panel`]:
//! [`HeatmapSettings`], saved in the tab record).
//!
//! Linking: the widget has a link color ([`Widget::LINKING`]), which its
//! pane header and its settings choose. It takes no market sent to that
//! color: a map shows an exchange's markets, not one of them. A press reads
//! the tile out and sends its market.

mod board;
mod change;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod treemap;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Heatmap, settings::HeatmapSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Market Heatmap, as the registry lists it.
pub(crate) struct MarketHeatmap;

impl Widget for MarketHeatmap {
    const ID: &'static str = "market-heatmap";
    const TITLE: &'static str = "Market Heatmap";
    const DESCRIPTION: &'static str =
        "See an exchange's markets as a treemap, sized by volume or open interest.";
    const CATEGORY: Category = Category::Market;

    type Settings = HeatmapSettings;
    type Session = Heatmap;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<HeatmapSettings>,
    ) -> Heatmap {
        Heatmap::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its map, of the exchange and product its tab's settings choose.
    fn view(heatmap: &Rc<Heatmap>, tab: &TabContext<HeatmapSettings>) -> View {
        view::heatmap_view(heatmap, tab)
    }

    fn panel(heatmap: &Rc<Heatmap>, tab: &TabContext<HeatmapSettings>) -> Option<Overlay> {
        Some(panel::panel(heatmap, tab.clone()))
    }

    const LINKING: Option<Linking<HeatmapSettings>> = Some(Linking {
        link: HeatmapSettings::link,
        with_link: HeatmapSettings::with_link,
        with_market: None,
    });
}
