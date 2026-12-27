//! The Open Interest Tracker: a table of perpetuals and futures, each with
//! what is open on it (as its venue counts it, and what that is worth), how
//! far its open interest and its price moved over an hour and a day, and
//! what the two say together.
//!
//! The positioning tag is read from the signs of a window's price change
//! and open interest change: price up and open interest up, longs opening;
//! price down and open interest up, shorts opening; price down and open
//! interest down, longs closing; price up and open interest down, shorts
//! covering. Both are the recorder's, which end at one time; the price beside
//! them is the live candles'. Either one flat (to the hundredth of a percent shown) is no
//! tag.
//!
//! Its other view, Quadrant ([`quadrant`], picked in the settings), asks the
//! same of every market at once: a dot each, its price's change across and
//! its open interest's up, so that each corner is a tag. It needs the
//! recorder alone, and holds no statistics and no candles.
//!
//! What it can see: Ferris records the open interest of every market once a
//! minute and says how far each moved over an hour and a day
//! ([`recorder`](crate::data::ferris::recorder)), so the changes are there
//! as soon as the widget opens. The app measures none itself: where the
//! recorder is off, has stopped, does not have a market or has not run for
//! a window yet, the change is a dash that says so. Binance's and Aster's
//! open interest Ferris reads market by market, most of them every five
//! minutes: until its first reading a market's row shows a dash and says
//! that it is on its way.
//!
//! Data (the widget's session, [`Tracker`] in [`session`]):
//!
//! - It watches the capabilities and, for each exchange with a watched
//!   market, that exchange's perpetual and future statistics scopes, asking
//!   for the open interest and the mark and last prices
//!   ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)):
//!   one shared request per scope, however many widgets watch it, as the
//!   Funding Rates follows its funding scopes. An exchange nobody watches
//!   is not polled.
//! - It holds one lease per market on the market's five-minute candles
//!   ([`Ferris::candles`](crate::data::ferris::Ferris::candles)), shared
//!   with whatever else charts it, which the price's changes are measured
//!   from. Until they are there, and where they do not reach, the price's
//!   change is the recorder's.
//! - It watches what Ferris recorded of the exchanges watched, asked again
//!   once a minute
//!   ([`Ferris::recorder_query`](crate::data::ferris::Ferris::recorder_query)):
//!   one shared request for all of them together.
//! - While it shows, the rows are made again when statistics arrive and every two
//!   seconds, and set only when they changed. A hidden widget makes none.
//!
//! Settings ([`OpenInterestSettings`]: the markets, the linked market and
//! its color, the tag's window, the view and what the quadrant shows, and a
//! switch per group of columns) are
//! saved in its tab record; the session keeps a copy the host brings up to
//! date. The table edits the markets ([`view`]); the pane's gear opens the
//! rest ([`panel`]). A market sent to the widget's link color is shown
//! first, in place of the one sent before. A press on a
//! row's figures sends its market to the color; the market's own cell opens
//! the picker.

mod panel;
mod quadrant;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Tracker, settings::OpenInterestSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Open Interest Tracker, as the registry lists it.
pub(crate) struct OpenInterest;

impl Widget for OpenInterest {
    const ID: &'static str = "open-interest";
    const TITLE: &'static str = "Open Interest Tracker";
    const DESCRIPTION: &'static str =
        "Track open interest and its change against price, and who is opening or closing.";
    const CATEGORY: Category = Category::Market;

    type Settings = OpenInterestSettings;
    type Session = Tracker;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<OpenInterestSettings>,
    ) -> Tracker {
        Tracker::new(
            scope,
            services.ferris.clone(),
            services.markets.finder(),
            settings,
        )
    }

    /// Its table or its quadrant, for what its tab's settings say.
    fn view(tracker: &Rc<Tracker>, tab: &TabContext<OpenInterestSettings>) -> View {
        view::tracker_view(tracker, tab)
    }

    fn panel(tracker: &Rc<Tracker>, tab: &TabContext<OpenInterestSettings>) -> Option<Overlay> {
        Some(panel::panel(tracker, tab.clone()))
    }

    const LINKING: Option<Linking<OpenInterestSettings>> = Some(Linking {
        link: OpenInterestSettings::link,
        with_link: OpenInterestSettings::with_link,
        with_market: Some(OpenInterestSettings::with_linked_market),
    });
}
