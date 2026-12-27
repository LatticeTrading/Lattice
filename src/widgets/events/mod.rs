//! Events: what is dated, ahead and past, in one list. Economic releases and
//! the Fed's meetings, exchanges' notices of maintenance and listings, press
//! releases of the Fed's and the SEC's, networks' upgrades and votes.
//! (Lattice's own; the old app had none.) News and a calendar are one widget
//! as an announced shutdown is both: published on Wednesday, due on Sunday.
//!
//! - Its bar counts down to the next event of high importance.
//! - Its list is of what is ahead, soonest first, or of what was, newest
//!   first ([`board`]). An event that was announced and is still ahead is in
//!   both, as is one that has begun and goes on (an open vote). A press on one
//!   opens its page outside the app.
//! - A third view is of the exchanges themselves ([`status`]): whether each
//!   trades, by its own word, and which coins cannot be moved. One that
//!   publishes nothing is said to, never to be well.
//! - An event known by its date alone is shown on that date whatever the
//!   clock's offset, and never counted down to by the hour.
//!
//! Data (the widget's session, [`EventsSession`] in [`session`]): one watched
//! request of the events around now ([`crate::data::ferris::events`]), shared
//! by every Events widget that follows no coin, and asked every minute whether
//! or not the widget shows, as it may have something to tell. What moves from
//! one list to the other does so by the clock, not by a reply. How the exchanges
//! are doing is asked for only while that view shows.
//!
//! It posts notifications if asked to ([`tell`]): some minutes before an event
//! of high importance, and of what Ferris had not seen before. Each event is
//! told of once.
//!
//! Linking: linked to no color until it is asked to. A market sent to its color
//! leaves the events of that market's coin and those that name none; the bar
//! names the coin, and its × shows them all again.

mod board;
mod panel;
mod session;
mod settings;
mod status;
mod tell;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

pub(crate) use self::board::{figures_text, time_text};
use self::{session::EventsSession, settings::EventsSettings};
use crate::{
    data::{DataServices, SessionScope},
    notify::Notifications,
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// What its test ids start with.
const ID: &str = "events";

/// The Events, as the registry lists it.
pub(crate) struct Events;

impl Widget for Events {
    const ID: &'static str = ID;
    const TITLE: &'static str = "Events";
    const DESCRIPTION: &'static str =
        "See economic releases, exchanges' notices, upgrades and votes, ahead and past.";
    const CATEGORY: Category = Category::Market;

    type Settings = EventsSettings;
    type Session = EventsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<EventsSettings>,
    ) -> EventsSession {
        EventsSession::new(scope, services, settings, Notifications::try_get())
    }

    /// Its bar and its list.
    fn view(session: &Rc<EventsSession>, tab: &TabContext<EventsSettings>) -> View {
        view::events_view(session, tab)
    }

    fn panel(session: &Rc<EventsSession>, tab: &TabContext<EventsSettings>) -> Option<Overlay> {
        Some(panel::panel(session, tab))
    }

    const LINKING: Option<Linking<EventsSettings>> = Some(Linking {
        link: EventsSettings::link,
        with_link: EventsSettings::with_link,
        with_market: Some(EventsSettings::with_linked_market),
    });
}
