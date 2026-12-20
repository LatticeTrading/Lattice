//! The Fear & Greed Index: how fearful or greedy the crypto market is, as
//! alternative.me scores it once a day from 0 (extreme fear) to 100
//! (extreme greed), now and over a month, a quarter, a year or all of its
//! history since 2018.
//!
//! What it shows, either part alone or both ([`settings`]):
//!
//! - the gauge ([`gauge`]): a dial of the index's five classes with the
//!   latest reading marked on it, the reading and what it is called, and
//!   the readings of a day, a week and a month before it;
//! - the history: the daily readings of one range at a time as a line on
//!   the GPU plot the charts share ([`crate::widgets::common::plot`]),
//!   over the five classes as bands across the plot, each in its color and
//!   named. Over the plot are the range, which opens the menu of them, the
//!   latest reading (the one under the pointer while it is over the plot)
//!   and how far the index moved over the range.
//!
//! Under them, in every layout, a strip: when the next reading is due, and
//! the credit alternative.me requires beside its data, which opens the
//! index's page there.
//!
//! Data (the widget's session, [`FearGreedSession`] in [`session`]):
//!
//! - It watches the index through Ferris
//!   ([`Ferris::watch_fear_greed`](crate::data::ferris::Ferris::watch_fear_greed)),
//!   one request every widget showing the index shares, asked again every
//!   ten minutes. One reply holds the whole history, so another range asks
//!   for nothing. A hidden widget keeps its watch, so showing it again is
//!   instant.
//! - While it shows, new data or another range marks its plot, which makes
//!   the scene its view draws at most once a frame; none is made while the
//!   history is not shown. A hidden widget does none of it. The viewport
//!   lives in the session.
//!
//! Settings ([`FearGreedSettings`]) are saved in its tab record; the
//! pane's gear opens them ([`panel`]).

mod gauge;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::FearGreedSession, settings::FearGreedSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Fear & Greed Index, as the registry lists it.
pub(crate) struct FearGreed;

impl Widget for FearGreed {
    const ID: &'static str = "fear-greed";
    const TITLE: &'static str = "Fear & Greed Index";
    const DESCRIPTION: &'static str =
        "Gauge the crypto market's mood and chart its history, from alternative.me.";
    const CATEGORY: Category = Category::Market;

    type Settings = FearGreedSettings;
    type Session = FearGreedSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<FearGreedSettings>,
    ) -> FearGreedSession {
        FearGreedSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its gauge, its plot and its strip, as its tab's settings say.
    fn view(session: &Rc<FearGreedSession>, tab: &TabContext<FearGreedSettings>) -> View {
        view::index_view(session, tab)
    }

    fn panel(
        _session: &Rc<FearGreedSession>,
        tab: &TabContext<FearGreedSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }
}
