//! The Futures Curve: one coin's dated futures by when they expire. On the
//! plot, days to expiry across and the basis a year up, a line per exchange
//! and margin type; under it a row a contract.
//!
//! What it shows of a contract ([`curve`]):
//!
//! - its basis is how far its mark is from its index, in percent of the
//!   index, and that a year is the basis over the days it has left, times
//!   365: simple, not compounded;
//! - a contract close to its expiry is in the table and not on its line
//!   (under 14 days until the settings say otherwise): what little basis it
//!   has left is many times itself a year, and moves with every tick;
//! - one nothing was traded of in 24 hours is faint: its mark is a formula's,
//!   not a price anybody paid.
//!
//! The strip between them reads what the same coin's perpetual pays in
//! funding a year on the same exchange and margin type, which is what a
//! basis is held against, and names the lines by their color.
//!
//! Data (the widget's session, [`CurveSession`] in [`session`]):
//!
//! - It watches the capabilities and, of each exchange with statistics of
//!   dated futures that the settings do not leave out (Binance, Bybit and
//!   KuCoin have them), the statistics of its futures and of its perpetuals'
//!   funding: shared requests, one a scope. A hidden widget keeps them.
//! - A contract's expiry is what Ferris says, else the day in its name
//!   ([`expires_at`](crate::data::ferris::expires_at)). One named by its
//!   month alone (`XBTMH27`) has no day until Ferris says it: it is left
//!   out, and the widget says so.
//! - The market a row or a dot sends is found in the app's market directory.
//!
//! Settings ([`CurveSettings`]: the coin, the fewest days, the margin type,
//! the exchanges left out, the table's order and columns, the link color)
//! are saved in its tab record. The badge over the plot picks the coin, the
//! table's titles order its rows, and the pane's gear opens the rest
//! ([`panel`]).
//!
//! Linking: a market sent to the widget's color picks its coin, and a press
//! on a contract, in the table or on the plot, sends it.

mod curve;
mod panel;
mod picker;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::CurveSession, settings::CurveSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Futures Curve, as the registry lists it.
pub(crate) struct FuturesCurve;

impl Widget for FuturesCurve {
    const ID: &'static str = "futures-curve";
    const TITLE: &'static str = "Futures Curve";
    const DESCRIPTION: &'static str =
        "A coin's dated futures by expiry: their basis a year, beside perpetual funding.";
    const CATEGORY: Category = Category::Market;

    type Settings = CurveSettings;
    type Session = CurveSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<CurveSettings>,
    ) -> CurveSession {
        CurveSession::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its plot and its table, of the coin its tab's settings name.
    fn view(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> View {
        view::curve_view(session, tab)
    }

    fn panel(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> Option<Overlay> {
        Some(panel::panel(session, tab))
    }

    const LINKING: Option<Linking<CurveSettings>> = Some(Linking {
        link: CurveSettings::link,
        with_link: CurveSettings::with_link,
        with_market: Some(CurveSettings::with_linked_market),
    });
}
