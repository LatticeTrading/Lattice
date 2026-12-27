//! The Data Chart: up to four lines on one time axis, published figures
//! (what a protocol earns, stablecoins in circulation, Treasury yields) and
//! the price of one market, to hold one against another. It took the place of
//! the Protocol TVL, whose saved tabs open as the same chart
//! ([`of_protocol_tvl`]).
//!
//! - Lines ([`settings::ChartLine`]): the market's price, any series Ferris
//!   lists by its id, or one of the market's coin by its pattern
//!   (`asset.*.revenue`), which is another coin's once the market is another.
//!   The `+` over the plot adds one ([`picker`]); the settings panel
//!   ([`panel`]) orders them, averages them over days, moves one to the other
//!   axis and takes them out.
//! - The plot ([`view`]) is the one the charts share
//!   ([`crate::widgets::common::plot`]): the first line there is something to
//!   draw of gives the slots and the start, and what is read on the right;
//!   lines in another unit are read on the left, on a scale of their own. [`chart`] works all of that out of the lines' points.
//! - A line alone is green above its baseline (what the range began at, or
//!   what the series says) and red below it; with more, each has a color.
//!
//! Data (the widget's session, [`DataChartSession`] in [`session`]):
//!
//! - One watched request a series, shared by every widget showing it
//!   ([`crate::data::ferris::series`]), its whole past in one reply, so
//!   another range asks for nothing. The price is the market's daily candles.
//! - Which coin the market is of is Ferris's to say, by the market's catalog
//!   id: asked only while a line follows it, or the picker is open. A coin a
//!   series is not known of has a row that says so, and the other lines stay.
//! - A hidden widget keeps its watches and works nothing out. While it shows,
//!   the chart is made again when a line changed, at most once a frame, and
//!   framed as the plot moves.
//!
//! Linking: a market sent to its color becomes its market. Lines of another
//! coin, or of none, stay.

mod chart;
mod panel;
mod picker;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

pub(crate) use self::settings::of_protocol_tvl;
use self::{session::DataChartSession, settings::DataChartSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// What its test ids start with.
const ID: &str = "data-chart";

/// The Data Chart, as the registry lists it.
pub(crate) struct DataChart;

impl Widget for DataChart {
    const ID: &'static str = ID;
    const TITLE: &'static str = "Data Chart";
    const DESCRIPTION: &'static str = "Chart published figures (revenue, TVL, stablecoins, \
                                       yields) against each other and a market's price.";
    const CATEGORY: Category = Category::Charts;

    type Settings = DataChartSettings;
    type Session = DataChartSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<DataChartSettings>,
    ) -> DataChartSession {
        DataChartSession::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its plot and its strip, for the lines its tab's settings name.
    fn view(session: &Rc<DataChartSession>, tab: &TabContext<DataChartSettings>) -> View {
        view::chart_view(session, tab)
    }

    fn panel(
        session: &Rc<DataChartSession>,
        tab: &TabContext<DataChartSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(session, tab))
    }

    const LINKING: Option<Linking<DataChartSettings>> = Some(Linking {
        link: DataChartSettings::link,
        with_link: DataChartSettings::with_link,
        with_market: Some(DataChartSettings::with_linked_market),
    });
}
