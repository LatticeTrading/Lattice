//! What the Events tells of in notifications ([`Teller`]), each event once:
//! that one of high importance is so many minutes away, and that Ferris has
//! one it had not seen before.

use std::{collections::HashSet, rc::Rc};

use super::{
    board::{is_ahead, left_text, time_text},
    settings::{Before, EventsSettings},
};
use crate::{
    data::ferris::events::{Event, Events, Importance, Precision},
    exchanges,
    notify::{Level, Notice},
    shell::clock::ClockPrefs,
};

/// Who the notifications are from.
const ORIGIN: &str = "Events";

/// What was told of so far.
#[derive(Default)]
pub(super) struct Teller {
    /// The events said to be near.
    near: HashSet<String>,
    /// When Ferris first had the newest event read so far; `None` before the
    /// first reply. What comes with that is never news.
    newest: Option<f64>,
}

impl Teller {
    /// Another list of events is read from now on: its first reply is no news.
    pub fn restart(&mut self) {
        self.newest = None;
    }

    /// The events of `events` that come within `before` of `now` and were not
    /// told of. One known by its date alone has no minute to be near to.
    pub fn near(
        &mut self,
        events: &Events,
        settings: &EventsSettings,
        now: f64,
        prefs: ClockPrefs,
    ) -> Vec<Notice> {
        let Some(before) = Before::ms(settings.before()) else {
            return Vec::new();
        };
        let mut told = Vec::new();
        for event in &events.events {
            let near = event.importance == Importance::High
                && event.precision == Precision::Minute
                && is_ahead(event, now)
                && event.at.is_some_and(|at| at - now <= before)
                && settings.allows(event);
            if near && self.near.insert(event.id.clone()) {
                let title = format!("{} in {}", event.title, left_text(event, now, prefs));
                told.push(notice(event, Level::Warning, title, prefs));
            }
        }
        told
    }

    /// What of the newly arrived `events` Ferris had not seen when the ones
    /// before them came, the oldest first; nothing while the settings do not
    /// ask for it, though it is no longer new after.
    pub fn news(
        &mut self,
        events: &Events,
        settings: &EventsSettings,
        prefs: ClockPrefs,
    ) -> Vec<Notice> {
        let seen = |event: &Rc<Event>| event.seen_at;
        let newest = events.events.iter().filter_map(seen).fold(0.0, f64::max);
        let Some(before) = self.newest.replace(newest.max(self.newest.unwrap_or(0.0))) else {
            return Vec::new();
        };
        if !settings.news() {
            return Vec::new();
        }
        let is_new = |event: &&Rc<Event>| event.seen_at.is_some_and(|seen| seen > before);
        let mut new: Vec<&Rc<Event>> = events
            .events
            .iter()
            .filter(is_new)
            .filter(|event| settings.shows(event))
            .collect();
        new.sort_by(|one, other| {
            one.seen_at
                .unwrap_or(0.0)
                .total_cmp(&other.seen_at.unwrap_or(0.0))
        });
        new.into_iter()
            .map(|event| notice(event, Level::Info, event.title.clone(), prefs))
            .collect()
    }
}

/// The notification that says `title` of `event`: with the exchange or the
/// coins it is about, what it says and when it is.
fn notice(event: &Event, level: Level, title: String, prefs: ClockPrefs) -> Notice {
    let exchange = event.exchange.as_deref().map(exchanges::display_name);
    let coins = (!event.assets.is_empty()).then(|| event.assets.join(", "));
    let at = event.at.map(|at| time_text(at, event.precision, prefs));
    let body: Vec<String> = exchange
        .map(str::to_owned)
        .into_iter()
        .chain(coins)
        .chain(at)
        .chain(event.detail.clone())
        .collect();
    let notice = Notice::new(level, title).origin(ORIGIN);
    if body.is_empty() {
        notice
    } else {
        notice.body(body.join(" · "))
    }
}
