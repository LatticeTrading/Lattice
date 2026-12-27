//! The Macro Strip: one row of cells, each the newest value of a published
//! series: the Federal Reserve's rates, Treasury yields, liquidity, the
//! dollar, and whatever else the catalog has (stablecoin supply, Fear &
//! Greed).
//!
//! A cell is a series' name, its newest value, how far that moved since a
//! week to a year before, and the day it is of: each source has its own, so
//! no two cells claim to be of the same moment. A value that did not come
//! is a dash, one whose source stopped answering keeps its day; the tooltip
//! says which, and where it is from. A pane narrower than its cells scrolls
//! them sideways.
//!
//! Data (the widget's session, [`MacroStripSession`] in [`session`]): one
//! watched request for every cell
//! ([`Ferris::series_latest_query`](crate::data::ferris::Ferris::series_latest_query)),
//! asked again only when a series is added or taken out: an order or a
//! change picked asks nothing. The panel's picker searches the catalog. A
//! hidden widget keeps its watch.
//!
//! Settings ([`MacroStripSettings`]: the cells in their order, how long ago
//! they are compared with) are saved in its tab record; the pane's gear
//! opens them ([`panel`]).

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::MacroStripSession, settings::MacroStripSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Macro Strip, as the registry lists it.
pub(crate) struct MacroStrip;

impl Widget for MacroStrip {
    const ID: &'static str = "macro-strip";
    const TITLE: &'static str = "Macro Strip";
    const DESCRIPTION: &'static str =
        "Fed rates, Treasury yields, liquidity and the dollar in one row, or any published series.";
    const CATEGORY: Category = Category::Market;

    type Settings = MacroStripSettings;
    type Session = MacroStripSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<MacroStripSettings>,
    ) -> MacroStripSession {
        MacroStripSession::new(scope, &services.ferris, settings)
    }

    fn view(session: &Rc<MacroStripSession>, tab: &TabContext<MacroStripSettings>) -> View {
        view::strip_view(session, tab)
    }

    fn panel(
        session: &Rc<MacroStripSession>,
        tab: &TabContext<MacroStripSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(session, tab))
    }
}
