//! The Correlation Matrix: how the markets the user picks move together, as
//! a square grid with the markets down its side and across its top. Each
//! cell is the correlation of its two markets' returns over an interval and
//! a lookback, written in it and shown by its fill, on a scale from -1
//! (they move against each other) through 0 (they do not move together) to
//! +1 (they move as one).
//!
//! What a cell is ([`correlation`]): Pearson's coefficient of the two
//! markets' log returns, bar by bar. A bar's return is taken against the
//! bar one interval before it; the two markets' returns are matched by
//! their bars' open times, and a bar either lacks is left out for that
//! pair. With fewer than twenty matched returns a cell gives no figure
//! rather than one a handful of bars made.
//!
//! Data (the widget's session, [`CorrelationSession`] in [`session`]):
//!
//! - It holds one lease per market on the market's candles at the interval
//!   ([`Ferris::candles`](crate::data::ferris::Ferris::candles)): the shared
//!   feed a Chart of the same market and timeframe draws from, so a matrix
//!   beside charts of its markets asks for nothing more. A hidden matrix
//!   keeps its leases, so showing it again is instant.
//! - The feeds tell it of each change from the socket's callback; it only
//!   marks itself there. While it shows, it works the matrix out again a
//!   frame after a mark, at most once a frame. Every pair is compared over
//!   the same stretch of time: the lookback's bars up to the newest bar any
//!   market has closed. The bar still forming is left out, so the figures
//!   move when a bar closes, not with every print.
//! - A matrix compares at most [`settings::MAX_MARKETS`] markets, which
//!   bounds what it asks of the data layer (the reckoning is on that
//!   constant).
//!
//! Settings ([`CorrelationSettings`]: the markets, the interval and the
//! lookback) are saved in its tab record; the pane's gear opens its
//! settings panel ([`panel`]), and the matrix itself adds and changes
//! markets too ([`view`]).
//!
//! Linking: it has a link color to send its markets to, and takes none: a
//! link color sends one market, and it shows several.

mod controls;
mod correlation;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::CorrelationSession, settings::CorrelationSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Correlation Matrix, as the registry lists it.
pub(crate) struct CorrelationMatrix;

impl Widget for CorrelationMatrix {
    const ID: &'static str = "correlation-matrix";
    const TITLE: &'static str = "Correlation Matrix";
    const DESCRIPTION: &'static str = "Compare how the returns of several markets move together.";
    const CATEGORY: Category = Category::Charts;

    type Settings = CorrelationSettings;
    type Session = CorrelationSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<CorrelationSettings>,
    ) -> CorrelationSession {
        CorrelationSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its matrix of the markets its tab's settings compare, or the piece
    /// that adds one while there is none.
    fn view(session: &Rc<CorrelationSession>, tab: &TabContext<CorrelationSettings>) -> View {
        view::correlation_view(session, tab)
    }

    fn panel(
        session: &Rc<CorrelationSession>,
        tab: &TabContext<CorrelationSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(session, tab.clone()))
    }

    /// The color its markets are sent to; it takes none.
    const LINKING: Option<Linking<CorrelationSettings>> = Some(Linking {
        link: CorrelationSettings::link,
        with_link: CorrelationSettings::with_link,
        with_market: None,
    });
}
