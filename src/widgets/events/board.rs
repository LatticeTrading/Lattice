//! Which of the events show, in what order, as of a moment ([`Board`]), and
//! how their times read.

use std::rc::Rc;

use super::settings::EventsSettings;
use crate::{
    data::ferris::events::{DAY_MS, Event, Events, Figure, Importance, Odds, Precision},
    format,
    shell::clock::{self, ClockPrefs},
};

/// Past this much left, a countdown is of days and hours.
const LONG: f64 = 2.0 * DAY_MS;
const HOUR_MS: f64 = 3_600_000.0;
const MINUTE_MS: f64 = 60_000.0;

/// The events as of a moment.
#[derive(Clone, Debug)]
pub(super) struct Board {
    /// What is ahead or goes on, by when it next does something: begins, or
    /// ends for what has begun.
    pub upcoming: Vec<Rc<Event>>,
    /// What was published or has begun, the newest first.
    pub latest: Vec<Rc<Event>>,
    /// The next event of high importance.
    pub next: Option<Rc<Event>>,
    /// When something moves next, if nothing new comes: until then the board
    /// stays as it is.
    pub changes_at: f64,
}

/// Whether `event` has not begun by `now`.
pub(super) fn is_ahead(event: &Event, now: f64) -> bool {
    event.at.is_some_and(|at| at > now)
}

/// When `event` next does something: begins, or is over once it has begun;
/// `None` for one that is past or has no time.
pub(super) fn due(event: &Event, now: f64) -> Option<f64> {
    if is_ahead(event, now) {
        event.at
    } else {
        event.over_at().filter(|over| *over > now)
    }
}

/// When `event` became known: when it was published, else when it was.
pub(super) fn said_at(event: &Event) -> Option<f64> {
    event.published_at.or(event.at)
}

impl Board {
    /// The board of `events` as of `now`, of what `settings` show.
    pub fn of(events: &Events, settings: &EventsSettings, now: f64) -> Self {
        let by = |time: fn(&Event, f64) -> Option<f64>| {
            let shown = events.events.iter().filter(|event| settings.shows(event));
            let mut timed: Vec<(f64, Rc<Event>)> = shown
                .filter_map(|event| Some((time(event, now)?, event.clone())))
                .collect();
            timed.sort_by(|(one, _), (other, _)| one.total_cmp(other));
            timed
        };
        let events_of = |timed: Vec<(f64, Rc<Event>)>| timed.into_iter().map(|(_, event)| event);
        let upcoming = by(due);
        let mut latest = by(|event, _| said_at(event));
        // One that is known from its time alone is said by it.
        let known = latest.partition_point(|(said, _)| *said <= now);
        let unsaid = latest.get(known).map(|(said, _)| *said);
        latest.truncate(known);
        latest.reverse();
        let first = upcoming.first().map(|(due, _)| *due);
        Self {
            next: upcoming
                .iter()
                .map(|(_, event)| event)
                .find(|event| event.importance == Importance::High && is_ahead(event, now))
                .cloned(),
            changes_at: first
                .into_iter()
                .chain(unsaid)
                .fold(f64::INFINITY, f64::min),
            upcoming: events_of(upcoming).collect(),
            latest: events_of(latest).collect(),
        }
    }
}

fn seconds(ms: f64) -> i64 {
    (ms / 1000.0).floor() as i64
}

/// `at` as an event of `precision` shows it: `Dec 27 13:00` on the user's
/// clock, or `Dec 27`, the date alone, which no clock moves.
pub(crate) fn time_text(at: f64, precision: Precision, prefs: ClockPrefs) -> String {
    match precision {
        Precision::Minute => clock::format_day_time(seconds(at), prefs),
        Precision::Day => clock::format_month_day(seconds(at)),
    }
}

/// The time the row of `event` shows in what is ahead: when it begins, or
/// when it ends once it has begun (a date that is today's is still its date).
pub(super) fn ahead_text(event: &Event, now: f64, prefs: ClockPrefs) -> String {
    let time = match event.until {
        Some(until) if !is_ahead(event, now) => Some(until),
        _ => event.at,
    };
    time.map_or_else(String::new, |time| time_text(time, event.precision, prefs))
}

/// The same in what was.
pub(super) fn said_text(event: &Event, prefs: ClockPrefs) -> String {
    let (time, precision) = match event.published_at {
        Some(published) => (Some(published), Precision::Minute),
        None => (event.at, event.precision),
    };
    time.map_or_else(String::new, |time| time_text(time, precision, prefs))
}

/// `17d 5h`, `3h 20m`, `4m`: a while, to the minute above.
fn span_text(ms: f64) -> String {
    let minutes = (ms / MINUTE_MS).ceil().max(0.0) as u64;
    let (days, hours) = (minutes / 1440, minutes / 60 % 24);
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {}m", minutes % 60),
        _ => format!("{days}d {hours}h"),
    }
}

/// How long until `event` begins, or ends once it has begun (`ends 3h 20m`).
/// One known by its date alone is so many dates of the user's clock away.
pub(super) fn left_text(event: &Event, now: f64, prefs: ClockPrefs) -> String {
    let ahead = is_ahead(event, now);
    let Some(due) = due(event, now) else {
        return String::new();
    };
    match (event.precision, event.at) {
        (Precision::Day, Some(at)) if event.until.is_none() => {
            let today = ((now + f64::from(prefs.offset) * MINUTE_MS) / DAY_MS).floor();
            match (at / DAY_MS).floor() - today {
                ..=0.0 => "today".to_owned(),
                1.0 => "tomorrow".to_owned(),
                days => format!("{days:.0}d"),
            }
        }
        _ if ahead => span_text(due - now),
        _ => format!("ends {}", span_text(due - now)),
    }
}

/// How long ago what the row of `event` shows was: `3h ago`.
pub(super) fn ago_text(event: &Event, now: f64) -> String {
    let Some(ago) = said_at(event).map(|said| (now - said).max(0.0)) else {
        return String::new();
    };
    match ago {
        _ if event.published_at.is_none() && event.precision == Precision::Day => String::new(),
        _ if ago >= DAY_MS => format!("{:.0}d ago", (ago / DAY_MS).floor()),
        _ if ago >= HOUR_MS => format!("{:.0}h ago", (ago / HOUR_MS).floor()),
        _ => format!("{:.0}m ago", (ago / MINUTE_MS).floor()),
    }
}

/// The countdown to `event`, which is ahead: `07:59:05`, and `17d 5h` while
/// there is long to go. One known by its date alone is on that date.
pub(super) fn countdown(event: &Event, now: f64) -> String {
    let Some(at) = event.at else {
        return String::new();
    };
    match event.precision {
        Precision::Day => clock::format_month_day(seconds(at)),
        Precision::Minute if at - now >= LONG => span_text(at - now),
        Precision::Minute => format::countdown(at - now),
    }
}

/// One of a release's figures: `0.20%`, `256K`, or a dash for one there is
/// none of.
fn figure_text(value: Option<f64>, unit: &str) -> String {
    let Some(value) = value else {
        return "—".to_owned();
    };
    match unit {
        "percent" => format!("{}%", format::grouped(value, 2)),
        "thousand" => format!("{}K", format::grouped(value, 0)),
        _ => format::quantity(value),
    }
}

/// What a release says of `figure`: `CPI, month on month 0.20%, previous
/// −0.08%`. Before it is out there is only the one before.
pub(super) fn figure_says(figure: &Figure, out: bool) -> String {
    let Figure {
        name,
        unit,
        actual,
        previous,
        revised,
    } = figure;
    let before = previous.map(|previous| {
        let revised = if *revised { " (revised)" } else { "" };
        format!("previous {}{revised}", figure_text(Some(previous), unit))
    });
    let said = (out || actual.is_some()).then(|| figure_text(*actual, unit));
    let parts: Vec<String> = said.into_iter().chain(before).collect();
    if parts.is_empty() {
        name.clone()
    } else {
        format!("{name} {}", parts.join(", "))
    }
}

/// The three ways a decision can go, each with its odds.
fn ways(odds: &Odds) -> [(&'static str, f64); 3] {
    [
        ("Hike", odds.increase),
        ("Hold", odds.hold),
        ("Cut", odds.decrease),
    ]
}

/// A share as odds are read: `89%`, and `<1%` for one that is not nothing.
fn share_text(share: f64) -> String {
    let percent = (share * 100.0).round();
    if percent == 0.0 && share > 0.0 {
        "<1%".to_owned()
    } else {
        format!("{percent:.0}%")
    }
}

/// The odds of `event`, a decision still ahead that has some.
fn odds_of(event: &Event, now: f64) -> Option<&Odds> {
    event.odds.as_ref().filter(|_| is_ahead(event, now))
}

/// The odds of `event` and whose they are: `Hike 89%  Hold 10%  Cut 1%
/// Hyperliquid`.
pub(super) fn odds_text(event: &Event, now: f64) -> Option<String> {
    let odds = odds_of(event, now)?;
    let ways = ways(odds).map(|(way, share)| format!("{way} {}", share_text(share)));
    Some(format!("{}  {}", ways.join("  "), odds.source))
}

/// The likeliest way it goes: `Hike 89%`.
pub(super) fn likeliest_text(event: &Event, now: f64) -> Option<String> {
    let ways = ways(odds_of(event, now)?).into_iter();
    let (way, share) = ways.max_by(|(_, one), (_, other)| one.total_cmp(other))?;
    Some(format!("{way} {}", share_text(share)))
}

/// What the odds of `event` are, for the hint over them.
pub(super) fn odds_says(event: &Event, now: f64) -> Option<String> {
    let source = &odds_of(event, now)?.source;
    Some(format!(
        "Implied by the price of {source}'s outcome market. The direction only, not how far, and \
         thinly traded."
    ))
}

/// What the line under `event` says of its figures; `None` without any.
pub(crate) fn figures_text(event: &Event, now: f64) -> Option<String> {
    let out = !is_ahead(event, now);
    let said: Vec<String> = event
        .figures
        .iter()
        .map(|figure| figure_says(figure, out))
        .collect();
    (!said.is_empty()).then(|| said.join(" · "))
}
