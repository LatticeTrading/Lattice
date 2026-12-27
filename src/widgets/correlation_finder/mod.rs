//! The Correlation Finder: which of an exchange's large perpetuals moved
//! with one market, and how far. A table of them, the most alike first, each
//! with the correlation of its daily returns with the market's, its beta to
//! it (1.4 moved 1.4% when the market moved 1%) and how many days both have.
//!
//! Where the Correlation Matrix compares up to eight markets the user names,
//! on any exchange and interval, this finds them: Ferris works the figures
//! out of the closes of an exchange's 150 largest perpetuals
//! ([`crate::data::ferris::correlations`]).
//!
//! Data (the widget's session, [`CorrelationFinderSession`] in [`session`]):
//!
//! - One watched request a market and stretch of days, shared by every
//!   widget showing the same. Ferris names a market by its catalog id, which
//!   a selection saved without one is given by the app's market directory
//!   ([`Directory::market_id`](crate::data::markets::Directory::market_id)).
//! - The first widget to ask about an exchange has Ferris load its closes:
//!   what is there shows, and is asked for again until all of it is.
//! - A hidden widget keeps its watch, and neither asks again nor makes its
//!   table.
//!
//! Settings ([`CorrelationFinderSettings`]: the market, the days, the order,
//! the columns and the link color) are saved in its tab record. Its own bar
//! picks the market and the days, its titles order the rows and move the
//! columns, and the pane's gear opens the rest ([`panel`]).
//!
//! Linking: a market sent to its color becomes the one asked about, and a
//! press on a row sends that row's.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::CorrelationFinderSession, settings::CorrelationFinderSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Correlation Finder, as the registry lists it.
pub(crate) struct CorrelationFinder;

impl Widget for CorrelationFinder {
    const ID: &'static str = "correlation-finder";
    const TITLE: &'static str = "Correlation Finder";
    const DESCRIPTION: &'static str =
        "Find the markets of an exchange that moved with one of them, and how far.";
    const CATEGORY: Category = Category::Charts;

    type Settings = CorrelationFinderSettings;
    type Session = CorrelationFinderSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<CorrelationFinderSettings>,
    ) -> CorrelationFinderSession {
        CorrelationFinderSession::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its bar and its table, for the market and the days its tab's settings
    /// name.
    fn view(
        session: &Rc<CorrelationFinderSession>,
        tab: &TabContext<CorrelationFinderSettings>,
    ) -> View {
        view::finder_view(session, tab)
    }

    fn panel(
        _session: &Rc<CorrelationFinderSession>,
        tab: &TabContext<CorrelationFinderSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    const LINKING: Option<Linking<CorrelationFinderSettings>> = Some(Linking {
        link: CorrelationFinderSettings::link,
        with_link: CorrelationFinderSettings::with_link,
        with_market: Some(CorrelationFinderSettings::with_linked_market),
    });
}
