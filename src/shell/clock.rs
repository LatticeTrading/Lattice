//! The Everything Bar's clock and its Settings: 24- or 12-hour time, at a
//! fixed UTC offset (UTC+0 unless the user picks another).
//!
//! The time is read from NSH's wall clock (`nsh_core::time::unix_ms`), which
//! works on desktop and in WebAssembly alike, and shifted by the chosen
//! offset. Offsets are fixed, so they do not follow daylight saving time.

use std::time::Duration;

use nsh_core::{element::timer, prelude::*, time::unix_ms};

use crate::storage::{self, StoredClock};

/// The offsets Settings offers, in minutes east of UTC: every whole hour
/// from UTC-12 to UTC+14, plus the half- and quarter-hour zones in use.
pub(crate) const OFFSETS: &[i16] = &[
    -720, -660, -600, -570, -540, -480, -420, -360, -300, -240, -210, -180, -120, -60, 0, 60, 120,
    180, 210, 240, 270, 300, 330, 345, 360, 390, 420, 480, 525, 540, 570, 600, 630, 660, 720, 765,
    780, 840,
];

/// How the clock reads. The default is 24-hour UTC+0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ClockPrefs {
    pub hour12: bool,
    /// Minutes east of UTC; always one of [`OFFSETS`].
    pub offset: i16,
}

impl ClockPrefs {
    fn from_stored(stored: &StoredClock) -> Self {
        Self {
            hour12: stored.hour12,
            offset: if OFFSETS.contains(&stored.utc_offset_minutes) {
                stored.utc_offset_minutes
            } else {
                0
            },
        }
    }
}

/// The clock's preferences, which Settings changes and the bar reads.
#[derive(Clone, Copy)]
pub(crate) struct Clock(Signal<ClockPrefs>);

impl Clock {
    /// The saved preferences, or the default when none (or an offset no
    /// longer offered) is saved.
    pub(crate) fn restore() -> Self {
        Self(signal(ClockPrefs::from_stored(
            &storage::load_settings().clock,
        )))
    }

    /// The preferences now (tracked).
    pub(crate) fn get(self) -> ClockPrefs {
        self.0.get()
    }

    /// Changes the preferences and saves them.
    pub(crate) fn update(self, change: impl FnOnce(&mut ClockPrefs)) {
        let mut prefs = self.0.get_untracked();
        change(&mut prefs);
        if prefs == self.0.get_untracked() {
            return;
        }
        self.0.set(prefs);
        let mut settings = storage::load_settings();
        settings.clock = StoredClock {
            hour12: prefs.hour12,
            utc_offset_minutes: prefs.offset,
        };
        if let Err(error) = storage::save_settings(&settings) {
            log::warn!("Lattice: unable to save settings: {error}");
        }
    }
}

/// Whole seconds since the Unix epoch, on the wall clock.
fn now_secs() -> i64 {
    (unix_ms() / 1000.0).floor() as i64
}

/// A signal holding the current second, which ticks as each second starts
/// for as long as the current owner lives.
pub(crate) fn ticking_seconds() -> Signal<i64> {
    let now = signal(now_secs());
    spawn(async move {
        loop {
            let into_second = unix_ms().rem_euclid(1000.0);
            // A hair past the boundary, so the read lands in the new second.
            timer(Duration::from_millis((1000.0 - into_second) as u64 + 5)).await;
            now.set(now_secs());
        }
    });
    now
}

/// `secs` (since the Unix epoch) as the clock shows it: `14:05:09`, or
/// `02:05:09 PM` in 12-hour time.
pub(crate) fn format_time(secs: i64, prefs: ClockPrefs) -> String {
    let local = (secs + i64::from(prefs.offset) * 60).rem_euclid(86_400);
    let (hour, minute, second) = (local / 3600, local / 60 % 60, local % 60);
    if prefs.hour12 {
        let suffix = if hour < 12 { "AM" } else { "PM" };
        let hour = match hour % 12 {
            0 => 12,
            hour => hour,
        };
        format!("{hour:02}:{minute:02}:{second:02} {suffix}")
    } else {
        format!("{hour:02}:{minute:02}:{second:02}")
    }
}

/// The months as a chart's time axis names them.
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `secs` (since the Unix epoch) as a day and a time of day on the clock,
/// without seconds: `Nov 14 14:05`, or `Nov 14 02:05 PM` in 12-hour time
/// (a chart's time axis).
pub(crate) fn format_day_time(secs: i64, prefs: ClockPrefs) -> String {
    let local = secs + i64::from(prefs.offset) * 60;
    let (_, month, day) = crate::format::civil_date(local.div_euclid(86_400));
    let month = MONTHS[(month - 1).clamp(0, 11) as usize];
    format!("{month} {day} {}", format_minute(secs, prefs))
}

/// `secs` (since the Unix epoch) as its date in UTC: `Nov 14` (something known
/// by its date alone, which no clock's offset moves).
pub(crate) fn format_month_day(secs: i64) -> String {
    let (_, month, day) = crate::format::civil_date(secs.div_euclid(86_400));
    format!("{} {day}", MONTHS[(month - 1).clamp(0, 11) as usize])
}

/// The stretch `from` a time `to` another (both since the Unix epoch) on the
/// clock, which is up to `now` where it has no end: `since Dec 27`,
/// `Dec 20 to Dec 27`, with times of day where it is under two days long.
pub(crate) fn format_stretch(from: i64, to: Option<i64>, now: i64, prefs: ClockPrefs) -> String {
    let short = to.unwrap_or(now) - from < 2 * 86_400;
    let time = |secs: i64| match short {
        true => format_day_time(secs, prefs),
        false => format_month_day(secs + i64::from(prefs.offset) * 60),
    };
    match to {
        Some(to) => format!("{} to {}", time(from), time(to)),
        None => format!("since {}", time(from)),
    }
}

/// `secs` (since the Unix epoch) as a day of a year and a time of day on
/// the clock, without seconds: `Nov 14 2026 14:05` (an indicator's
/// anchor).
pub(crate) fn format_date_time(secs: i64, prefs: ClockPrefs) -> String {
    format!(
        "{} {}",
        format_date(secs, prefs),
        format_minute(secs, prefs)
    )
}

/// `secs` as a time of day on the clock, without seconds: `14:05`, or
/// `02:05 PM` in 12-hour time.
pub(crate) fn format_minute(secs: i64, prefs: ClockPrefs) -> String {
    let time = format_time(secs, prefs);
    // `14:05:09` or `02:05:09 PM`, less its seconds.
    let (clock, suffix) = time.split_at(8.min(time.len()));
    format!("{}{suffix}", &clock[..5.min(clock.len())])
}

/// `secs` (since the Unix epoch) as a day of a year on the clock: `Nov 14
/// 2026` (the time axis of a chart over months or years).
pub(crate) fn format_date(secs: i64, prefs: ClockPrefs) -> String {
    let local = secs + i64::from(prefs.offset) * 60;
    let (year, month, day) = crate::format::civil_date(local.div_euclid(86_400));
    let month = MONTHS[(month - 1).clamp(0, 11) as usize];
    format!("{month} {day} {year}")
}

/// An offset's name: `UTC+0`, `UTC-6`, `UTC+5:30`.
pub(crate) fn offset_label(offset: i16) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let (hours, minutes) = (offset.abs() / 60, offset.abs() % 60);
    if minutes == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{minutes:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_says_its_times_where_it_is_short() {
        let (day, prefs) = (86_400, ClockPrefs::default());
        // 27 December 2026.
        let from = 1_798_329_600;
        let said = |to, now| format_stretch(from, to, now, prefs);
        assert_eq!(said(None, from + 3 * day), "since Dec 27");
        assert_eq!(said(None, from + day), "since Dec 27 00:00");
        assert_eq!(said(Some(from + 4 * day), from), "Dec 27 to Dec 31");
        assert_eq!(
            said(Some(from + 3_600), from + 9 * day),
            "Dec 27 00:00 to Dec 27 01:00"
        );
    }

    #[test]
    fn a_chart_s_days_are_the_clock_s() {
        // 2025-03-13T17:23:50Z.
        const AT: i64 = 1_741_886_630;
        let utc = ClockPrefs::default();
        assert_eq!(format_day_time(AT, utc), "Mar 13 17:23");
        assert_eq!(format_date(AT, utc), "Mar 13 2025");
        // The clock's offset moves the day, and the year with it.
        let ahead = ClockPrefs {
            offset: 8 * 60,
            ..utc
        };
        assert_eq!(format_day_time(AT, ahead), "Mar 14 01:23");
        assert_eq!(format_date(AT, ahead), "Mar 14 2025");
        let new_year = 1_767_225_600 - 1;
        assert_eq!(format_date(new_year, utc), "Dec 31 2025");
        assert_eq!(format_date(new_year, ahead), "Jan 1 2026");
    }

    #[test]
    fn a_date_time_is_the_date_then_the_minute() {
        // 2025-03-13T17:23:50Z.
        const AT: i64 = 1_741_886_630;
        let utc = ClockPrefs::default();
        assert_eq!(format_date_time(AT, utc), "Mar 13 2025 17:23");
        let twelve = ClockPrefs {
            hour12: true,
            offset: 8 * 60,
        };
        assert_eq!(format_date_time(AT, twelve), "Mar 14 2025 01:23 AM");
    }
}
