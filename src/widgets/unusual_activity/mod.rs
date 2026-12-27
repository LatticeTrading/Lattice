//! The Unusual Activity: what is far from a market's own last 30 days now, in
//! a table: since when, the market, what (`OI +18.4% in 1h`), its usual large
//! move (`±2.1%`), how many times that it is, and the market's open interest.
//! Where the Price Alerts watch levels a user set, nobody sets one here: a
//! market is held against itself.
//!
//! Data (the widget's session, [`UnusualSession`] in [`session`]):
//!
//! - One request, asked again once a minute, which is how often Ferris works
//!   it out ([`crate::data::ferris::unusual`]); every such widget shares it. A
//!   hidden widget has no watch, unless it is to notify.
//! - What the recorder last said minutes ago is not shown for now, and an
//!   older server, or one that records nothing, is said to have none.
//! - Until a market has been recorded for a week it is only learned, and the
//!   widget says how many of those days there are.
//!
//! Notifications ([`notices`]): with "Notify from" set, each row that comes to
//! be that many times its usual is told of once, shown or not. What there was
//! when the widget began to notify, or when its filters changed, is not new.
//!
//! Settings ([`UnusualSettings`]: the exchange, the least open interest, the
//! measures, from when to notify, the order, the columns' places and the link
//! color) are saved in its tab record; the pane's gear opens them ([`panel`]).
//!
//! Linking: a press on a row sends its market to the link color, found in the
//! app's market directory. It takes none.

mod notices;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::UnusualSession, settings::UnusualSettings};
use crate::{
    data::{DataServices, SessionScope},
    notify::Notifications,
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Unusual Activity, as the registry lists it.
pub(crate) struct UnusualActivity;

impl Widget for UnusualActivity {
    const ID: &'static str = "unusual-activity";
    const TITLE: &'static str = "Unusual Activity";
    const DESCRIPTION: &'static str =
        "Markets whose open interest, price, funding or volume is far from their own usual.";
    const CATEGORY: Category = Category::Market;

    type Settings = UnusualSettings;
    type Session = UnusualSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<UnusualSettings>,
    ) -> UnusualSession {
        UnusualSession::new(
            scope,
            services.ferris.clone(),
            services.markets.finder(),
            Notifications::try_get(),
            settings,
        )
    }

    /// Its table and its strips, as its tab's settings say.
    fn view(session: &Rc<UnusualSession>, tab: &TabContext<UnusualSettings>) -> View {
        view::unusual_view(session, tab)
    }

    fn panel(_session: &Rc<UnusualSession>, tab: &TabContext<UnusualSettings>) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    /// The color its rows' markets are sent to; it takes none.
    const LINKING: Option<Linking<UnusualSettings>> = Some(Linking {
        link: UnusualSettings::link,
        with_link: UnusualSettings::with_link,
        with_market: None,
    });
}
