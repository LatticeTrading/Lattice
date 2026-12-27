//! The Funding Heatmap: the funding of many coins at once, as a grid with
//! the coins down its side, each cell a rate in percent a year, written in
//! it and shown by its color. Its columns are stretches of time on one
//! exchange (a day each for 30 days, or eight hours each for 7), or the
//! exchanges, now or on average over 7 or 30 days. (Lattice's own; the old
//! app had none.)
//!
//! Data (the widget's session, [`Heat`] in [`session`]):
//!
//! - It watches the capabilities and the perpetuals' statistics of the
//!   exchange its settings name, or of every exchange that serves funding:
//!   funding, mark price and 24h volume, the very requests the Funding Arb
//!   Finder polls ([`FIELDS`](crate::widgets::funding_arb::session::FIELDS)).
//!   They say which coins trade most, and what each pays now.
//! - What was paid comes from Ferris's record of settled rates
//!   ([`crate::data::ferris::funding_history`]): one request for the grid of
//!   an exchange over time, and one per exchange for the averages by
//!   exchange. The rates of now ask for neither, so they show on a server
//!   that has no such record; the rest then says so.
//! - A coin is one row whatever its exchanges call it (`1000PEPE`, `kPEPE`),
//!   and its cell on an exchange is its market that trades most there. Two
//!   things of one ticker, told apart by their prices, are two rows
//!   ([`board`]).
//! - A cell without a figure stays empty, never nothing, and says why where
//!   the strip reads it out. One of a rate of zero is filled and says so.
//!
//! [`board`] works the grid out, [`view`] draws it, and the pane's gear
//! opens the settings ([`panel`]: [`HeatSettings`], saved in the tab
//! record).
//!
//! Linking: a press on a cell sends its market to the widget's link color,
//! and one on a coin's name its market that trades most. It takes none: it
//! shows many.

mod board;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Heat, settings::HeatSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Funding Heatmap, as the registry lists it.
pub(crate) struct FundingHeatmap;

impl Widget for FundingHeatmap {
    const ID: &'static str = "funding-heatmap";
    const TITLE: &'static str = "Funding Heatmap";
    const DESCRIPTION: &'static str =
        "See the funding of many coins at once, over time or on every exchange.";
    const CATEGORY: Category = Category::Market;

    type Settings = HeatSettings;
    type Session = Heat;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<HeatSettings>,
    ) -> Heat {
        Heat::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its grid, of what its tab's settings choose.
    fn view(heat: &Rc<Heat>, tab: &TabContext<HeatSettings>) -> View {
        view::heatmap_view(heat, tab)
    }

    fn panel(heat: &Rc<Heat>, tab: &TabContext<HeatSettings>) -> Option<Overlay> {
        Some(panel::panel(heat, tab.clone()))
    }

    const LINKING: Option<Linking<HeatSettings>> = Some(Linking {
        link: HeatSettings::link,
        with_link: HeatSettings::with_link,
        with_market: None,
    });
}
