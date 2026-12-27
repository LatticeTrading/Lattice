//! The newest values of published series
//! ([`Ferris::series_latest_query`](crate::data::ferris::Ferris::series_latest_query))
//! as the widgets that show several at once write them: how far back one is
//! compared ([`Since`]), what it reads ([`value_of`]), how far it moved
//! ([`change_of`]) and the day it is of ([`day_of`]).

use super::{
    choice::Choice,
    figures::Sign,
    request::{Standing, State},
    units,
};
use crate::{
    data::ferris::series::{LatestSeries, SeriesPoint, SeriesUnit, is_unserved},
    format,
    shell::clock::{self, ClockPrefs},
};

/// How long before its newest value a series is compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Since {
    Week,
    Month,
    Quarter,
    Year,
}

impl Since {
    pub const DEFAULT: Self = Self::Month;

    /// The days before the newest value every one of them asks for: one
    /// request whichever is picked.
    pub const DAYS: [u32; 4] = [
        Self::Week.days(),
        Self::Month.days(),
        Self::Quarter.days(),
        Self::Year.days(),
    ];

    pub const fn days(self) -> u32 {
        match self {
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            Self::Year => 365,
        }
    }
}

impl Choice for Since {
    const ALL: &'static [Self] = &[Self::Week, Self::Month, Self::Quarter, Self::Year];

    fn id(self) -> &'static str {
        match self {
            Self::Week => "7d",
            Self::Month => "30d",
            Self::Quarter => "90d",
            Self::Year => "365d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Week => "1 week ago",
            Self::Month => "1 month ago",
            Self::Quarter => "3 months ago",
            Self::Year => "1 year ago",
        }
    }
}

/// How a request for newest values stands: [`Standing::Missing`] with a
/// server from before it had any, and stale while one of them is.
pub(crate) fn standing(state: State<Vec<LatestSeries>>) -> Standing {
    Standing::read_or_missing(
        state,
        |latest| latest.iter().any(|series| series.stale),
        |error| is_unserved(error).then_some(Standing::Missing),
    )
}

/// The series `id` names among `latest`.
pub(crate) fn find<'a>(latest: &'a [LatestSeries], id: &str) -> Option<&'a LatestSeries> {
    latest.iter().find(|series| series.id == id)
}

/// Whether `id` names a difference between two rates, which is said in basis
/// points though it is published in percent.
fn is_spread(id: &str) -> bool {
    id.starts_with("us.spread.") || id == "us.sofr-effr"
}

/// What `series` reads now: its own words where one number does not say it.
pub(crate) fn value_of(series: &LatestSeries) -> Option<String> {
    let value = series.point?.value;
    Some(match &series.text {
        Some(text) => text.clone(),
        None => written(series, value),
    })
}

/// How a `value` of `series` is written.
pub(crate) fn written(series: &LatestSeries, value: f64) -> String {
    if series.unit == SeriesUnit::Yield && is_spread(&series.id) {
        format!("{} bp", format::grouped(value * 100.0, 0))
    } else {
        units::written(series.unit)(value)
    }
}

/// How far `series` moved `since`; none where it was not published then.
pub(crate) fn change_of(series: &LatestSeries, since: Since) -> Option<(String, Sign)> {
    let (now, then) = (series.point?, series.before(since.days())?);
    Some(units::moved(series.unit, false, then.value, now.value))
}

/// The day `point` is of, as its source counts them, whatever clock is set:
/// `Dec 24 2026`.
pub(crate) fn day_of(point: SeriesPoint) -> String {
    clock::format_date(
        (point.time_ms / 1000.0).floor() as i64,
        ClockPrefs::default(),
    )
}
