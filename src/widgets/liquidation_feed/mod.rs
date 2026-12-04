//! The Liquidation Feed: the forced closes of the markets its settings
//! watch, newest first, with the position each closed, what it was worth,
//! and running totals for each side and each market over a window.
//!
//! What it can see: a liquidation is a print Ferris marks among a market's
//! trades ([`Trade::liquidation`](crate::data::ferris::Trade::liquidation)).
//! There is no feed of every market's liquidations, so the widget shows
//! them for the markets it watches only, from when it started watching
//! (and what each market's snapshot of recent prints holds), and a market
//! whose exchange does not mark them stays quiet. It says so wherever it
//! shows nothing.
//!
//! What it shows of one:
//!
//! - the position closed is read from the print's side: a forced sell
//!   closed a long, a forced buy a short;
//! - what it was worth is its price times its amount, in its market's
//!   quote currency. The totals add those up across markets as they are,
//!   which is dollars near enough while the markets are quoted in dollar
//!   stablecoins.
//!
//! Data (the widget's session, [`Liquidations`] in [`session`]):
//!
//! - It holds one lease per market on the market's shared trade feed
//!   ([`Ferris::trades`](crate::data::ferris::Ferris::trades)), so it
//!   shares each topic and snapshot with whatever else reads it (a Trade
//!   Stream, a chart in fast mode). A market the settings drop is let go,
//!   with its liquidations; one they keep keeps its lease.
//! - A feed holds its newest prints only, so the session reads the new
//!   ones as each change arrives, hidden or not, and keeps the liquidations
//!   among them: the last day's, at most 5,000. A change of the minimum
//!   size or of the window is answered from those.
//! - While it shows, the rows and the totals are made again at most once a
//!   frame after a change, and once a second for what left the window; only
//!   what changed is set. A hidden feed makes none.
//!
//! Settings ([`LiquidationFeedSettings`]: the markets, the minimum size,
//! the totals' window) are saved in its tab record; the session keeps a
//! copy the host brings up to date. The pane's gear opens its settings
//! panel ([`panel`]), whose markets come from the market picker.

mod panel;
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
    widgets::{Category, TabContext, host::Widget},
};

/// The Liquidation Feed, as the registry lists it.
pub(crate) struct LiquidationFeed;

impl Widget for LiquidationFeed {
    const ID: &'static str = "liquidation-feed";
    const TITLE: &'static str = "Liquidation Feed";
    const DESCRIPTION: &'static str =
        "Watch forced closes on your selected markets, with totals for longs and shorts.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = LiquidationFeedSettings;
    type Session = Liquidations;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<LiquidationFeedSettings>,
    ) -> Liquidations {
        Liquidations::new(scope, services.ferris.clone(), settings)
    }

    /// Its totals and its liquidations, for the markets its tab's settings
    /// watch.
    fn view(feed: &Rc<Liquidations>, tab: &TabContext<LiquidationFeedSettings>) -> View {
        view::feed_view(feed, tab)
    }

    fn panel(
        _feed: &Rc<Liquidations>,
        tab: &TabContext<LiquidationFeedSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }
}
