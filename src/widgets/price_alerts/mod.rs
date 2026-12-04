//! The Price Alerts: alerts the user sets on markets, each with how far
//! its market is from firing it and how it stands, and a notification in
//! the app's notification center when one fires. New in Lattice: the old
//! app had none.
//!
//! An alert waits for one of ([`settings::Kind`]):
//!
//! - its market's price at a level or over it, or at one or under it;
//! - its price a percentage over its lowest of a window (a rise), or under
//!   its highest (a fall);
//! - for a perpetual, its funding rate (as its exchange restates it per
//!   eight hours) at a level or over it, or at one or under it.
//!
//! It fires when its market crosses its level, once, and is armed again
//! when the market has come back ([`trigger`]): never again and again
//! while the market stays past the level, and not at all for a level the
//! market was already past when the alert was first read.
//!
//! Data (the widget's session, [`Watcher`] in [`session`]):
//!
//! - **Statistics.** For each exchange and product a running alert's
//!   market is of, it watches that scope's market statistics
//!   ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)),
//!   asking for the last price, the mark price and, while an alert reads
//!   it, funding: one shared request per scope, polled at the exchange's
//!   own interval. A market is found in them by its exchange and catalog
//!   id; a figure the statistics call stale is not read.
//! - **Live prices.** A perpetual on an exchange the app prices itself
//!   ([`Prices`](crate::data::Prices), asked by the market's exchange id:
//!   Hyperliquid today) is also read from that exchange's own stream, by
//!   its coin, which is faster than any poll. The coin is how the Trade
//!   Panel names the instrument of a market sent to it; an exchange that
//!   knows no such instrument says nothing, and where both prices are
//!   known and disagree widely the statistics are believed.
//! - **No history.** A move is measured against the prices the session
//!   itself has read since the alert was armed. Nothing is asked of the
//!   past, and nothing in the backend changed for this widget.
//!
//! **What an alert cannot do.** The session lives while the widget is
//! anywhere in the workspace (another tab of its pane, another page), and
//! fires its alerts there; it does not live without the widget, or while
//! Lattice is closed. Whether an alert has fired is not saved either:
//! every alert starts over with the app. The view says the first of these
//! under its list.
//!
//! Settings ([`AlertSettings`]: the alerts) are saved in its tab record;
//! the session keeps a copy the host brings up to date, so what it watches
//! follows them while no view shows it. The view edits them ([`view`]):
//! the widget has no settings panel.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod trigger;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Watcher, settings::AlertSettings};
use crate::{
    data::{DataServices, SessionScope},
    notify::Notifications,
    widgets::{Category, TabContext, host::Widget},
};

/// The Price Alerts, as the registry lists it.
pub(crate) struct PriceAlerts;

impl Widget for PriceAlerts {
    const ID: &'static str = "price-alerts";
    const TITLE: &'static str = "Price Alerts";
    const DESCRIPTION: &'static str =
        "Get notified when a market crosses a price, moves or its funding changes.";
    const CATEGORY: Category = Category::Tools;

    type Settings = AlertSettings;
    type Session = Watcher;

    /// Its session, which tells the app's notification center of each
    /// alert that fires: it is the one place that knows of one, once,
    /// whatever shows the widget.
    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<AlertSettings>,
    ) -> Watcher {
        Watcher::new(
            scope,
            services.ferris.clone(),
            services.prices.clone(),
            Notifications::try_get(),
            settings,
        )
    }

    /// The form that sets an alert, over the alerts its tab's settings
    /// keep.
    fn view(watcher: &Rc<Watcher>, tab: &TabContext<AlertSettings>) -> View {
        view::alerts_view(watcher, tab)
    }
}
