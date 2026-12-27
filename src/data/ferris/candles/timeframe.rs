//! A bar's length ([`Timeframe`]): a count of a unit, and when its bars
//! open.
//!
//! Every bar opens on one grid, whichever exchange it is of, so the bars of
//! two of them agree: seconds, minutes and hours count from midnight UTC and
//! begin again each day (a 7m or a 5h day ends in a shorter bar), days count
//! from 1970-01-01, weeks open on Mondays and months on their first day.

use std::fmt;

use crate::format::{civil_date, civil_days};

/// A day, an hour and a minute, in seconds.
const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;
const MINUTE: i64 = 60;
const WEEK: i64 = 7 * DAY;
/// The first Monday since 1970-01-01 (a Thursday), which weeks count from.
const MONDAY: i64 = 4 * DAY;
/// A twelfth of a mean year, in seconds.
const MONTH: i64 = 2_629_746;
/// The longest bar, in months, and the most digits a count has.
const MOST_MONTHS: u16 = 12;
const MOST_DIGITS: usize = 3;

/// What a [`Timeframe`] counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
}

impl Unit {
    /// Its letter: a month's is upper case, a minute's lower.
    const fn letter(self) -> char {
        match self {
            Self::Second => 's',
            Self::Minute => 'm',
            Self::Hour => 'h',
            Self::Day => 'd',
            Self::Week => 'w',
            Self::Month => 'M',
        }
    }

    const fn seconds(self) -> i64 {
        match self {
            Self::Second => 1,
            Self::Minute => MINUTE,
            Self::Hour => HOUR,
            Self::Day => DAY,
            Self::Week => WEEK,
            Self::Month => MONTH,
        }
    }
}

/// A bar's length: so many of a unit, the largest one that counts it whole
/// (60m is 1h, 7d is 1w).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Timeframe {
    count: u16,
    unit: Unit,
}

impl Timeframe {
    pub const M1: Self = Self::new(1, Unit::Minute);
    pub const M5: Self = Self::new(5, Unit::Minute);
    pub const M15: Self = Self::new(15, Unit::Minute);
    pub const H1: Self = Self::new(1, Unit::Hour);
    pub const H4: Self = Self::new(4, Unit::Hour);
    pub const D1: Self = Self::new(1, Unit::Day);
    pub const W1: Self = Self::new(1, Unit::Week);

    /// The seven every exchange is taken to have until it says which it does,
    /// and the ones a widget that compares markets offers.
    pub const ALL: [Self; 7] = [
        Self::M1,
        Self::M5,
        Self::M15,
        Self::H1,
        Self::H4,
        Self::D1,
        Self::W1,
    ];

    /// `count` of `unit`, which no larger unit counts whole.
    pub const fn new(count: u16, unit: Unit) -> Self {
        Self { count, unit }
    }

    /// The timeframe `name` says (`45m`, `10s`, `1M`), as [`Self::to_string`]
    /// writes it or with a capital letter: only of a month (`M`) and a minute
    /// (`m`) does the case tell them apart. `None` for anything else, for
    /// hours that neither fit in a day nor are whole days (their bars would
    /// have no place on the grid), and for more than a year.
    pub fn parse(name: &str) -> Option<Self> {
        let unit = match name.chars().next_back()? {
            's' | 'S' => Unit::Second,
            'm' => Unit::Minute,
            'h' | 'H' => Unit::Hour,
            'd' | 'D' => Unit::Day,
            'w' | 'W' => Unit::Week,
            'M' => Unit::Month,
            _ => return None,
        };
        let digits = &name[..name.len() - 1];
        if digits.len() > MOST_DIGITS || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        let (mut count, mut unit) = (digits.parse::<u16>().ok()?, unit);
        while let Some((of, larger)) = match unit {
            Unit::Second => Some((60, Unit::Minute)),
            Unit::Minute => Some((60, Unit::Hour)),
            Unit::Hour => Some((24, Unit::Day)),
            Unit::Day => Some((7, Unit::Week)),
            Unit::Week | Unit::Month => None,
        }
        .filter(|(of, _)| count % of == 0)
        {
            (count, unit) = (count / of, larger);
        }
        let timeframe = Self { count, unit };
        let fits = match unit {
            Unit::Month => count <= MOST_MONTHS,
            Unit::Day | Unit::Week => timeframe.length() <= i64::from(MOST_MONTHS) * MONTH,
            Unit::Second | Unit::Minute | Unit::Hour => timeframe.length() < DAY,
        };
        (count > 0 && fits).then_some(timeframe)
    }

    /// What it counts.
    pub fn unit(self) -> Unit {
        self.unit
    }

    const fn length(self) -> i64 {
        self.count as i64 * self.unit.seconds()
    }

    /// A bar's length in seconds; a mean one's for months.
    pub fn seconds(self) -> f64 {
        self.length() as f64
    }

    /// When the bar `time` (Unix seconds) is in opened.
    pub fn opens(self, time: f64) -> f64 {
        let (time, length) = (time.floor() as i64, self.length());
        let counted = |from: i64| from + (time - from).div_euclid(length) * length;
        let opened = match self.unit {
            Unit::Second | Unit::Minute | Unit::Hour => counted(time.div_euclid(DAY) * DAY),
            Unit::Day => counted(0),
            Unit::Week => counted(MONDAY),
            Unit::Month => self.month(time, 0),
        };
        opened as f64
    }

    /// When the bar `time` (Unix seconds) is in closes: the next one opens.
    pub fn closes(self, time: f64) -> f64 {
        let opened = self.opens(time);
        match self.unit {
            // The day's last is cut short by the next day.
            Unit::Second | Unit::Minute | Unit::Hour => {
                let day = (opened as i64).div_euclid(DAY) * DAY;
                (opened as i64 + self.length()).min(day + DAY) as f64
            }
            Unit::Day | Unit::Week => opened + self.seconds(),
            Unit::Month => self.month(time.floor() as i64, 1) as f64,
        }
    }

    /// When the bar of months `after` the one `time` is in opens.
    fn month(self, time: i64, after: i64) -> i64 {
        let (year, month, _) = civil_date(time.div_euclid(DAY));
        let count = i64::from(self.count);
        let since = (year - 1970) * 12 + month - 1;
        let first = (since.div_euclid(count) + after) * count;
        civil_days(1970 + first.div_euclid(12), first.rem_euclid(12) + 1, 1) * DAY
    }

    /// Whether its bars are whole ones of `base` put together: no longer than
    /// a day, for a week or a month opens where no longer one has to.
    pub(super) fn made_of(self, base: Self) -> bool {
        let (length, smaller) = (self.length(), base.length());
        base != self
            && DAY % smaller == 0
            && (length >= DAY || (smaller < length && length % smaller == 0))
    }

    /// The bars of history a new feed asks for (the old chart's
    /// `lookbackBars`).
    pub fn lookback(self) -> u32 {
        match self.length() {
            ..300 => 1_600,
            300..900 => 1_500,
            900..HOUR => 1_400,
            HOUR..14_400 => 1_200,
            14_400..DAY => 1_000,
            DAY..WEEK => 720,
            _ => 520,
        }
    }
}

/// Ferris's name for it (`1m`, `1M`), also what settings save.
impl fmt::Display for Timeframe {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}{}", self.count, self.unit.letter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(name: &str) -> Timeframe {
        Timeframe::parse(name).unwrap_or_else(|| panic!("{name}"))
    }

    /// Unix seconds of a day and a time of it.
    fn at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> f64 {
        (civil_days(year, month, day) * DAY + hour * HOUR + minute * MINUTE) as f64
    }

    #[test]
    fn names_read_as_the_largest_unit_and_tell_a_month_from_a_minute() {
        for name in [
            "1m", "7m", "45m", "90m", "10s", "5h", "3d", "1w", "1M", "3M",
        ] {
            assert_eq!(of(name).to_string(), name);
        }
        assert_ne!(of("1M"), of("1m"));
        for (name, as_saved) in [
            ("60m", "1h"),
            ("24h", "1d"),
            ("48H", "2d"),
            ("7D", "1w"),
            ("120s", "2m"),
        ] {
            assert_eq!(of(name).to_string(), as_saved);
        }
        for name in [
            "", "m", "0m", "-5m", "+5m", "1.5h", "25h", "1000m", "13M", "500d", "5", "5x", "5 m",
            "é",
        ] {
            assert_eq!(Timeframe::parse(name), None, "{name}");
        }
        for timeframe in Timeframe::ALL {
            assert_eq!(of(&timeframe.to_string()), timeframe);
        }
    }

    #[test]
    fn bars_open_on_the_grid_of_the_day_the_week_and_the_month() {
        // 2026-12-27, a Sunday.
        let noon = at(2026, 12, 27, 12, 34);
        assert_eq!(of("3m").opens(noon), at(2026, 12, 27, 12, 33));
        // 107 bars of 7m since midnight, and a last one of 5 minutes.
        assert_eq!(of("7m").opens(noon), at(2026, 12, 27, 12, 29));
        let late = at(2026, 12, 27, 23, 57);
        assert_eq!(of("7m").opens(late), at(2026, 12, 27, 23, 55));
        assert_eq!(of("7m").closes(late), at(2026, 12, 28, 0, 0));
        assert_eq!(of("5h").opens(late), at(2026, 12, 27, 20, 0));
        assert_eq!(of("5h").closes(late), at(2026, 12, 28, 0, 0));

        assert_eq!(Timeframe::W1.opens(noon), at(2026, 12, 21, 0, 0));
        assert_eq!(Timeframe::W1.closes(noon), at(2026, 12, 28, 0, 0));
        assert_eq!(of("1M").opens(noon), at(2026, 12, 1, 0, 0));
        assert_eq!(of("1M").closes(noon), at(2027, 1, 1, 0, 0));
        assert_eq!(of("3M").opens(noon), at(2026, 10, 1, 0, 0));
        let leap = at(2028, 2, 29, 23, 0);
        assert_eq!(of("1M").closes(leap), at(2028, 3, 1, 0, 0));
        // Days count from 1970, whatever the month.
        assert_eq!(of("3d").opens(noon) % (3.0 * 86_400.0), 0.0);
        // A bar's own open is in it, and its close is not.
        for name in ["7m", "5h", "3d", "1w", "2w", "1M"] {
            let (opened, closed) = (of(name).opens(noon), of(name).closes(noon));
            assert_eq!(of(name).opens(opened), opened, "{name}");
            assert_eq!(of(name).opens(closed), closed, "{name}");
            assert_eq!(of(name).opens(closed - 1.0), opened, "{name}");
        }
    }

    #[test]
    fn bars_are_made_of_whole_smaller_ones() {
        let made = |name: &str, base: &str| of(name).made_of(of(base));
        assert!(made("45m", "15m") && made("7m", "1m") && made("2h", "30m"));
        assert!(!made("7m", "5m") && !made("45m", "30m") && !made("90m", "1h"));
        assert!(!made("5m", "5m") && !made("5m", "15m"));
        assert!(made("1w", "1d") && made("1M", "1d") && made("1M", "4h"));
        assert!(!made("1M", "1w") && !made("6d", "3d") && !made("2w", "1w"));
    }
}
