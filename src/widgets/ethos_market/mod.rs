//! The Ethos Market: what trust (or distrust) in one person costs on
//! Ethos Network's reputation markets, over time. It is drawn with the
//! GPU plot the charts share ([`crate::widgets::common::plot`]).
//!
//! What it plots: one side's price in one market, in WHUF (between 0 and
//! 1; a market's two prices add up to one), a bar every five minutes to
//! every week ([`settings`]), as a line green above what the series began
//! at and red below it, with the area under it filled or not, or as
//! candles. Ethos's bars carry no volume, and most of the short ones are
//! one trade's price, so the line is the default. Over the plot are the
//! market's person, which opens the picker of the markets ([`picker`]),
//! the interval and the side, which open their menus; under those the
//! latest price and how far it moved over the series. Under the plot, in a
//! pane tall enough, what was bought and sold in the market or who holds
//! its shares, a tab each ([`lists`]); then a strip: what was traded in the market over the day, what it holds and
//! its person's credibility score, and Ethos's credit, which opens the
//! person's page there.
//!
//! Data (the widget's session, [`EthosMarketSession`] in [`session`]):
//!
//! - It watches its market's bars through Ferris
//!   ([`Ferris::watch_ethos_candles`](crate::data::ferris::Ferris::watch_ethos_candles)),
//!   one request every widget charting the same series shares, asked
//!   again every minute. The watch follows the settings: another series
//!   is watched before the last one is let go. A hidden widget keeps its
//!   watch, so showing it again is instant.
//! - It watches Ferris's list of every market
//!   ([`Ferris::watch_ethos_markets`](crate::data::ferris::Ferris::watch_ethos_markets)),
//!   the request the Ethos Markets shares, which names its market and
//!   fills its picker: the picker's search asks for nothing.
//! - It watches the market's trades or its holders, whichever list shows,
//!   only while it does ([`lists`]).
//! - While it shows, new bars or another style marks its plot, which
//!   makes the scene its view draws at most once a frame. A hidden widget
//!   does none of it. The viewport lives in the session.
//!
//! Settings ([`EthosMarketSettings`]) are saved in its tab record; the
//! pane's gear opens them ([`panel`]).

mod lists;
mod panel;
mod picker;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::EthosMarketSession, settings::EthosMarketSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Ethos Market, as the registry lists it.
pub(crate) struct EthosMarket;

impl Widget for EthosMarket {
    const ID: &'static str = "ethos-market";
    const TITLE: &'static str = "Ethos Market";
    const DESCRIPTION: &'static str =
        "Chart what trust in a person costs on Ethos Network's reputation markets.";
    const CATEGORY: Category = Category::Charts;

    type Settings = EthosMarketSettings;
    type Session = EthosMarketSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<EthosMarketSettings>,
    ) -> EthosMarketSession {
        EthosMarketSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its plot, its lists and its strip, for the market and the bars its tab's
    /// settings name.
    fn view(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
        view::market_view(session, tab)
    }

    fn panel(
        _session: &Rc<EthosMarketSession>,
        tab: &TabContext<EthosMarketSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }
}
