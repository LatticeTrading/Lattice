//! The Liquidation Feed: the forced closes of the markets and exchanges
//! its settings watch, newest first, with the position each closed, what
//! it was worth, and running totals for each side over a window.
//!
//! What it can see is each exchange's to say, in the capabilities
//! ([`Capabilities::liquidations`](crate::data::ferris::Capabilities::liquidations)),
//! and the feed reads one source per exchange ([`session::plan`]):
//!
//! - Ferris's `liquidations` channel where the exchange advertises it
//!   ([`Ferris::liquidations`](crate::data::ferris::Ferris::liquidations)).
//!   Binance's is one stream of every market's (USD-M contracts, at most
//!   one liquidation per market per second, so its rows and totals
//!   undercount): the feed can watch the exchange whole, and a market of
//!   it is read from that stream. Bybit's, Extended's and Lighter's are a
//!   topic per market, so each market watched takes a subscription, and a
//!   connection allows 200 between every widget: a feed watches at most
//!   [`session::MAX_TOPICS`] such markets and says which it does not.
//!   Lighter and Extended also mark the same prints among their trades;
//!   the feed reads the channel alone, so nothing shows twice whichever
//!   frame comes first.
//! - Nothing where the exchange publishes none (Hyperliquid and the
//!   others; Phoenix too, whose prints are marked in its REST history
//!   alone, never live), or where the capabilities say nothing of the
//!   channel: the feed says so, with the backend's reason where it gives
//!   one. A market's trades are never read for the prints marked forced
//!   ([`Trade::forced`](crate::data::ferris::Trade::forced)): the channel
//!   is the one source, and nothing is watched until the capabilities
//!   have answered.
//!
//! What was before a source is watched, and while its stream was cut, is
//! asked for where the backend records the exchange ([`recorded`]): the last
//! day, joined to the live rows with none twice. The totals say since when
//! they are where that is not all of their window. Of another exchange there
//! is what the backend still holds (up to 100 rows where someone else was
//! watching) and what happens from then on. The feed says what it can see, and each source's limits
//! as the capabilities state them, wherever it shows nothing and in its
//! settings panel.
//!
//! What it shows of one:
//!
//! - the position closed is the row's own (a forced sell closed a long, a
//!   forced buy a short); a deleverage closed no one side and reads `ADL`;
//! - its price where its exchange gives one (Lighter's deleverages have
//!   none), marked `BKR` where it is the bankruptcy price of the position
//!   and not what anything traded at (Bybit);
//! - what it was worth is the notional its row carries, in its market's
//!   quote currency, and nothing is worked out where it carries none
//!   (Bybit's inverse contracts, a market the backend's catalog does not
//!   hold yet): such a liquidation is in no total, a deleverage in
//!   neither side's, and the feed says how many. The totals add the rest
//!   up across markets as they are, which is dollars near enough while the
//!   markets are quoted in dollar stablecoins.
//!
//! Data (the widget's session, [`Liquidations`] in [`session`]):
//!
//! - It watches the capabilities and holds one lease per source: a
//!   market's liquidations or an exchange's, each a shared feed of the
//!   data layer, so two feeds on one market are one topic. What the
//!   settings drop is let go, with its liquidations; what they keep keeps
//!   its lease.
//! - A feed holds its newest rows only, so the session reads the new ones
//!   as each change arrives, hidden or not, and keeps the liquidations
//!   among them: the last day's, at most 20,000. A change of the minimum
//!   size or of the window is answered from those.
//! - While it shows, the rows and the totals are made again at most once a
//!   frame after a change, and once a second for what left the window; only
//!   what changed is set. A hidden feed makes none.
//!
//! Settings ([`LiquidationFeedSettings`]: the markets, the exchanges
//! watched whole, the minimum size, the totals' window) are saved in its
//! tab record; the session keeps a copy the host brings up to date. The
//! pane's gear opens its settings panel ([`panel`]), whose markets come
//! from the market picker.
//!
//! Linking: a liquidation pressed sends its market to the link color, and so
//! does a market's line of the totals; an exchange watched whole is no one
//! market. One of an exchange's stream is looked up in the app's market
//! directory ([`Event::sent`](session::Event::sent)).

mod panel;
mod recorded;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Liquidations, settings::LiquidationFeedSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Liquidation Feed, as the registry lists it.
pub(crate) struct LiquidationFeed;

impl Widget for LiquidationFeed {
    const ID: &'static str = "liquidation-feed";
    const TITLE: &'static str = "Liquidation Feed";
    const DESCRIPTION: &'static str = "Watch forced closes on your selected markets and exchanges, with totals for longs and \
         shorts.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = LiquidationFeedSettings;
    type Session = Liquidations;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<LiquidationFeedSettings>,
    ) -> Liquidations {
        Liquidations::new(
            scope,
            services.ferris.clone(),
            services.markets.finder(),
            settings,
        )
    }

    /// Its totals and its liquidations, for what its tab's settings watch.
    fn view(feed: &Rc<Liquidations>, tab: &TabContext<LiquidationFeedSettings>) -> View {
        view::feed_view(feed, tab)
    }

    fn panel(
        feed: &Rc<Liquidations>,
        tab: &TabContext<LiquidationFeedSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(feed, tab.clone()))
    }

    /// The color its markets are sent to; it takes none.
    const LINKING: Option<Linking<LiquidationFeedSettings>> = Some(Linking {
        link: LiquidationFeedSettings::link,
        with_link: LiquidationFeedSettings::with_link,
        with_market: None,
    });
}
