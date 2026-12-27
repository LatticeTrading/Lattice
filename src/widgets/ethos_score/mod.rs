//! The Ethos Score: one person's credibility score on Ethos Network over
//! a month, a quarter, a year or all of its history, as a line over time.
//! It is drawn with the GPU plot the charts share
//! ([`crate::widgets::common::plot`]).
//!
//! What it plots: the person's score (0 to 2,800), a point a day or a
//! week as Ethos keeps it, one span of it at a time ([`settings`]), as a
//! line green above what the span began at and red below it, with the
//! area under it filled or not. Across the plot are the scores where a
//! level begins (Known from 1,400, Established from 1,600), each named at
//! its line, and the plot makes room for the ones on either side of the
//! score. Over the plot are the person, which opens the picker of them
//! ([`picker`]), and the span, which opens the menu of them; under those
//! the score now with its level, and how many points it moved over the
//! span. Under the plot, a strip: the person's handle and the reviews
//! they received, and Ethos's credit, which opens their page there. For a
//! person nobody reviewed it says so in place of the level, which says
//! nothing of them.
//!
//! Linked to a color ([`Widget::LINKING`]; to none until told so), it
//! charts an account of the coin of each market the color is sent
//! ([`coin`]): the project's, or a founder's once one was picked. The
//! picker then lists the coin's accounts first, and the strip names the
//! others. A coin nobody is known of says so on the plot.
//!
//! Data (the widget's session, [`EthosScoreSession`] in [`session`]):
//!
//! - It watches the person's score over the span through Ferris
//!   ([`Ferris::watch_ethos_score`](crate::data::ferris::Ferris::watch_ethos_score)),
//!   and the person
//!   ([`Ferris::watch_ethos_user`](crate::data::ferris::Ferris::watch_ethos_user)),
//!   who names the widget and fills its strip: one request each, which
//!   every widget charting the same shares, asked again every ten
//!   minutes (Ferris keeps both that long). The watches follow the
//!   settings: another person's or span's is watched before the last one
//!   is let go. A hidden widget keeps its watches, so showing it again is
//!   instant.
//! - While it follows a coin it watches the coin's accounts
//!   ([`Ferris::watch_ethos_token`](crate::data::ferris::Ferris::watch_ethos_token)),
//!   asked for by the market's catalog id.
//! - The picker's search asks Ferris for the people a text finds once
//!   typing has stopped, from two characters on; before anything is typed
//!   it offers the people Ethos has a market on, from the list the Ethos
//!   Markets shares.
//! - While it shows, new data or another style marks its plot, which
//!   makes the scene its view draws at most once a frame. A hidden widget
//!   does none of it. The viewport lives in the session.
//!
//! Settings ([`EthosScoreSettings`]) are saved in its tab record; the
//! pane's gear opens them ([`panel`]).

mod coin;
mod panel;
mod picker;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::EthosScoreSession, settings::EthosScoreSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{
        Category, TabContext,
        host::{Linking, Widget},
    },
};

/// The Ethos Score, as the registry lists it.
pub(crate) struct EthosScore;

impl Widget for EthosScore {
    const ID: &'static str = "ethos-score";
    const TITLE: &'static str = "Ethos Score";
    const DESCRIPTION: &'static str =
        "Chart a person's Ethos Network credibility score and its levels over time.";
    const CATEGORY: Category = Category::Charts;

    type Settings = EthosScoreSettings;
    type Session = EthosScoreSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<EthosScoreSettings>,
    ) -> EthosScoreSession {
        EthosScoreSession::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its plot and its strip, for the person and the span its tab's
    /// settings name.
    fn view(session: &Rc<EthosScoreSession>, tab: &TabContext<EthosScoreSettings>) -> View {
        view::score_view(session, tab)
    }

    fn panel(
        _session: &Rc<EthosScoreSession>,
        tab: &TabContext<EthosScoreSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }

    const LINKING: Option<Linking<EthosScoreSettings>> = Some(Linking {
        link: EthosScoreSettings::link,
        with_link: EthosScoreSettings::with_link,
        with_market: Some(EthosScoreSettings::with_linked_market),
    });
}
