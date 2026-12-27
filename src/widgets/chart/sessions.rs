//! When the days and the big cash markets' sessions begin ([`opens`]): UTC
//! midnight, and on weekdays the opens of Tokyo (09:00), London (08:00) and
//! New York (09:30), each by its own clock. No holidays are known: a
//! weekday the exchange is closed on is marked as any other.
//!
//! No time zone library is linked, so the clocks' changes are written here.
//! Japan has none. British summer time is from the last Sunday of March to
//! the last of October, American daylight time from the second Sunday of
//! March to the first of November. All change on a Sunday before any of the
//! opens, so the day alone says which clock an open is by.

use super::marks::Mark;
use crate::{format::civil_date, widgets::chart::indicators::DAY};

const HOUR: f64 = 3_600.0;
/// 1970-01-01, day 0, was a Thursday: the fourth day after a Sunday.
const FIRST_WEEKDAY: i64 = 4;

/// What day of the week `day` (days after 1970-01-01) is: 0 for Sunday.
fn weekday(day: i64) -> i64 {
    (day + FIRST_WEEKDAY).rem_euclid(7)
}

/// The day of the month the first Sunday on or after its day `from` is, in
/// the month `day` (its day `date`) is in.
fn sunday(day: i64, date: i64, from: i64) -> i64 {
    let first = day - date + from;
    from + (7 - weekday(first)).rem_euclid(7)
}

/// Whether London is on summer time by its open on `day`.
fn british_summer(day: i64) -> bool {
    let (_, month, date) = civil_date(day);
    // Both months have 31 days: their last Sunday is the 25th or later.
    match month {
        3 => date >= sunday(day, date, 25),
        10 => date < sunday(day, date, 25),
        month => (4..10).contains(&month),
    }
}

/// Whether New York is on daylight time by its open on `day`.
fn american_summer(day: i64) -> bool {
    let (_, month, date) = civil_date(day);
    match month {
        3 => date >= sunday(day, date, 8),
        11 => date < sunday(day, date, 1),
        month => (4..11).contains(&month),
    }
}

/// When Tokyo, London and New York open on `day`, in hours after its UTC
/// midnight.
fn hours(day: i64) -> [f64; 3] {
    let london = if british_summer(day) { 7.0 } else { 8.0 };
    let new_york = if american_summer(day) { 13.5 } else { 14.5 };
    [0.0, london, new_york]
}

/// The days and the opens from `from` to `to` (Unix seconds), and of a day
/// either side, in time order: each UTC midnight, then those of New York,
/// London and Tokyo, the ones more trade follows first.
pub(super) fn opens(from: f64, to: f64) -> [Vec<Mark>; 4] {
    let days = (from / DAY).floor() as i64 - 1..=(to / DAY).floor() as i64 + 1;
    let midnight = |day: i64| day as f64 * DAY;
    let of = |name: &'static str, number: usize| -> Vec<Mark> {
        let weekdays = days.clone().filter(|day| (1..6).contains(&weekday(*day)));
        let marks = weekdays.map(|day| Mark {
            name,
            time: midnight(day) + hours(day)[number] * HOUR,
        });
        marks.collect()
    };
    let midnights = days.clone().map(|day| Mark {
        name: "D",
        time: midnight(day),
    });
    [midnights.collect(), of("NY", 2), of("LDN", 1), of("TYO", 0)]
}
