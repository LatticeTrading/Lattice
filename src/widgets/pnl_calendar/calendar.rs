//! The PnL Calendar's reckoning, with no view in it: which day a trade is
//! of, what a day's trades made, and what a month of them shows.
//!
//! - A day is the clock's ([`day_of`]): it starts at midnight at the offset
//!   the Everything Bar's clock is set to (UTC+0 unless the user picked
//!   another), so a trade is on the day the Trade History writes it on.
//! - A day made what its trades closed, less the fees paid for all of them
//!   ([`DayPnl::net`]). Fees count in the quote currency only: one paid in
//!   another asset has no price here, and the day says how many were left
//!   out.
//! - The trades are the latest each exchange reports ([`Ledger`]), so they
//!   reach back only so far: days before the oldest reported trade are not
//!   known to have had none, and read as not reported.
//! - A month ([`Page`]) is six weeks of slots, Monday first, with what it
//!   comes to ([`Summary`]) and what is to be said of it ([`Note`]).

use std::collections::{BTreeMap, HashSet};

use crate::{
    data::portfolio::{Fill, Fills},
    format,
    shell::clock::{self, ClockPrefs},
    widgets::common::accounts::Tone,
};

/// A day, in milliseconds.
pub(super) const DAY_MS: f64 = 86_400_000.0;
/// The days of a week, and the slots of a row.
pub(super) const WEEK: usize = 7;
/// The slots of a page: the most weeks a month spreads over.
pub(super) const SLOTS: usize = 6 * WEEK;
/// How many depths of color a day's cell has, by how much it made or lost
/// beside the month's largest day.
pub(super) const SHADES: u8 = 4;
/// The days of the week as the columns are titled, Monday first.
pub(super) const WEEKDAYS: [&str; WEEK] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// The asset fees are counted in.
const QUOTE: &str = "USDC";
/// The months, as a page is titled.
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A day on the clock: how many days after 1970-01-01 it is.
pub(super) type Day = i64;

/// The day `time_ms` (Unix milliseconds) is of, on a clock `offset` minutes
/// east of UTC.
pub(super) fn day_of(time_ms: f64, offset: i16) -> Day {
    ((time_ms + f64::from(offset) * 60_000.0) / DAY_MS).floor() as Day
}

/// `day` as the clock writes a date: `Mar 13 2025`.
pub(super) fn date(day: Day) -> String {
    clock::format_date(day * 86_400, ClockPrefs::default())
}

/// The day that is `day` of `month` of `year` (Howard Hinnant's
/// days-from-civil algorithm, the other way of [`format::civil_date`]).
fn day_on(year: i64, month: i64, day: i64) -> Day {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, year_of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// A month of a year. Months order as they come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Month {
    pub year: i64,
    /// 1 (January) to 12.
    pub month: i64,
}

impl Month {
    /// The month `day` is in.
    pub fn of(day: Day) -> Self {
        let (year, month, _) = format::civil_date(day);
        Self { year, month }
    }

    /// Its first day.
    pub fn first(self) -> Day {
        day_on(self.year, self.month, 1)
    }

    /// The month after it.
    pub fn next(self) -> Self {
        match self.month {
            12 => Self {
                year: self.year + 1,
                month: 1,
            },
            month => Self {
                month: month + 1,
                ..self
            },
        }
    }

    /// The month before it.
    pub fn previous(self) -> Self {
        match self.month {
            1 => Self {
                year: self.year - 1,
                month: 12,
            },
            month => Self {
                month: month - 1,
                ..self
            },
        }
    }

    /// How many days it has.
    pub fn days(self) -> i64 {
        self.next().first() - self.first()
    }

    /// How many slots of its first week come before its first day: none
    /// when that is a Monday. (1970-01-01 was a Thursday.)
    pub fn leading(self) -> usize {
        (self.first() + 3).rem_euclid(7) as usize
    }

    /// How many weeks it spreads over: four to six.
    pub fn weeks(self) -> usize {
        (self.leading() + self.days() as usize).div_ceil(WEEK)
    }

    /// `March 2025`.
    pub fn title(self) -> String {
        format!("{} {}", self.name(), self.year)
    }

    /// `Mar 2025`.
    pub fn short(self) -> String {
        format!("{} {}", &self.name()[..3], self.year)
    }

    fn name(self) -> &'static str {
        MONTHS[(self.month - 1).clamp(0, 11) as usize]
    }
}

/// What one day's trades made.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct DayPnl {
    /// What they closed, before fees.
    pub closed: f64,
    /// The fees paid for them in the quote currency, less rebates.
    pub fees: f64,
    /// How many trades there were.
    pub trades: usize,
    /// How many of them paid a fee in another asset, which is not counted.
    pub other_fees: usize,
}

impl DayPnl {
    /// What the day made: what was closed, less the fees.
    pub fn net(&self) -> f64 {
        self.closed - self.fees
    }

    fn count(&mut self, fill: &Fill) {
        self.trades += 1;
        if let Some(closed) = fill.closed_pnl.filter(|closed| closed.is_finite()) {
            self.closed += closed;
        }
        match (
            fill.fee.filter(|fee| fee.is_finite()),
            fill.fee_asset.as_deref(),
        ) {
            (Some(fee), None | Some(QUOTE)) => self.fees += fee,
            (Some(fee), Some(_)) if fee != 0.0 => self.other_fees += 1,
            _ => {}
        }
    }
}

/// The days the accounts traded on, and how far back their trades are
/// reported.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Ledger {
    days: BTreeMap<Day, DayPnl>,
    /// The day of the oldest trade reported of any account: nothing is
    /// known of the days before it. `None` with no trade at all.
    pub first: Option<Day>,
    /// The day from which every account that traded has its trades
    /// reported: the latest of the accounts' oldest. Between [`Self::first`]
    /// and it, some accounts' trades are missing.
    pub whole_from: Option<Day>,
    /// Whether older trades of an account are still on their way: the days
    /// up to [`Self::whole_from`] may yet change.
    pub filling: bool,
}

impl Ledger {
    /// The ledger of the trades `parts` hold, an account's each, on a clock
    /// `offset` minutes east of UTC. A trade an account reports twice counts
    /// once.
    pub fn of(parts: &[&Fills], offset: i16) -> Self {
        let mut ledger = Self::default();
        for Fills(fills) in parts {
            let mut seen = HashSet::with_capacity(fills.len());
            let mut oldest: Option<Day> = None;
            for fill in fills {
                if !fill.time_ms.is_finite() || !seen.insert(fill.id.as_str()) {
                    continue;
                }
                let day = day_of(fill.time_ms, offset);
                oldest = Some(oldest.map_or(day, |oldest| oldest.min(day)));
                ledger.days.entry(day).or_default().count(fill);
            }
            if let Some(oldest) = oldest {
                ledger.first = Some(ledger.first.map_or(oldest, |first| first.min(oldest)));
                ledger.whole_from = Some(ledger.whole_from.map_or(oldest, |from| from.max(oldest)));
            }
        }
        ledger
    }

    /// What `day`'s trades made, when there were any.
    pub fn day(&self, day: Day) -> Option<&DayPnl> {
        self.days.get(&day)
    }

    /// The days of `month` with trades, in order.
    fn of_month(&self, month: Month) -> impl Iterator<Item = (Day, &DayPnl)> {
        self.days
            .range(month.first()..month.next().first())
            .map(|(day, pnl)| (*day, pnl))
    }

    /// The month to go to from `month`, which has no trades: the latest one
    /// before it that has, else the latest that has at all.
    fn nearest(&self, month: Month) -> Option<Month> {
        let before = self.days.range(..month.first()).next_back();
        before
            .or_else(|| self.days.iter().next_back())
            .map(|(day, _)| Month::of(*day))
            .filter(|found| *found != month)
    }
}

/// What a month's days come to.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Summary {
    /// What the month made; `None` with no trade in it.
    pub total: Option<f64>,
    /// How many days ended up, and how many down, to the cent.
    pub wins: usize,
    pub losses: usize,
    /// The day that made the most, and the one that made the least (the
    /// earlier of two alike).
    pub best: Option<(Day, f64)>,
    pub worst: Option<(Day, f64)>,
    /// How many days had trades.
    pub trading_days: usize,
}

impl Summary {
    /// The summary of a month nothing is known of.
    pub const NONE: Self = Self {
        total: None,
        wins: 0,
        losses: 0,
        best: None,
        worst: None,
        trading_days: 0,
    };

    /// What `month` comes to in `ledger`.
    pub fn of(ledger: &Ledger, month: Month) -> Self {
        let mut summary = Self::NONE;
        for (day, pnl) in ledger.of_month(month) {
            let net = pnl.net();
            summary.trading_days += 1;
            summary.total = Some(summary.total.unwrap_or(0.0) + net);
            match Tone::of(net) {
                Tone::Gain => summary.wins += 1,
                Tone::Loss => summary.losses += 1,
                Tone::Flat => {}
            }
            if summary.best.is_none_or(|(_, best)| net > best) {
                summary.best = Some((day, net));
            }
            if summary.worst.is_none_or(|(_, worst)| net < worst) {
                summary.worst = Some((day, net));
            }
        }
        summary
    }

    /// The share of the days that ended up among those that ended up or
    /// down; `None` when none did either.
    pub fn win_rate(&self) -> Option<f64> {
        let decided = self.wins + self.losses;
        (decided > 0).then(|| self.wins as f64 / decided as f64)
    }
}

/// What is known of a day of the month shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum What {
    /// It is yet to come.
    Ahead,
    /// It is before the oldest trade any account's exchange reports.
    Unreported,
    /// No trade is reported on it.
    Quiet,
    /// What its trades made: which way, and how deep its cell is colored
    /// (1 to [`SHADES`]; 0 for a day that made nothing either way).
    Traded { pnl: DayPnl, tone: Tone, shade: u8 },
}

/// A day of the month shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DayCell {
    pub day: Day,
    /// Its number in the month, from 1.
    pub number: i64,
    pub today: bool,
    pub what: What,
}

/// One of a page's slots: a day of the month, or nothing where the month's
/// first week begins before it and its last ends after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Slot {
    Blank,
    Day(DayCell),
}

/// What a page says over its days.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Note {
    pub text: String,
    /// The month with trades to go to, when the one shown has none.
    pub jump: Option<Month>,
}

/// A month as the calendar shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Page {
    pub month: Month,
    /// How many of its six rows of slots the month uses.
    pub weeks: usize,
    /// Its [`SLOTS`] slots, a week a row, Monday first.
    pub slots: Vec<Slot>,
    pub summary: Summary,
    pub note: Option<Note>,
    /// Whether there is a month before it with trades reported, and one
    /// after it that has begun.
    pub earlier: bool,
    pub later: bool,
    /// Whether it is the month `today` is in.
    pub current: bool,
}

/// How deep the cell of a day that made `net` is colored, beside the
/// `largest` gain or loss of its month.
fn shade(net: f64, largest: f64) -> u8 {
    if Tone::of(net) == Tone::Flat || largest <= 0.0 {
        return 0;
    }
    let depth = (net.abs() / largest * f64::from(SHADES)).ceil();
    depth.clamp(1.0, f64::from(SHADES)) as u8
}

impl Page {
    /// `month` as it shows on `today`. `ledger` is the trades that have
    /// arrived (`None` before any has), `settled` whether no account's are
    /// still on their way, and `several` whether they are of more accounts
    /// than one.
    pub fn of(
        ledger: Option<&Ledger>,
        settled: bool,
        month: Month,
        today: Day,
        several: bool,
    ) -> Self {
        let (first, days, leading) = (month.first(), month.days(), month.leading());
        let largest = ledger.map_or(0.0, |ledger| {
            ledger
                .of_month(month)
                .map(|(_, pnl)| pnl.net().abs())
                .fold(0.0, f64::max)
        });
        let reported_from = ledger.and_then(|ledger| ledger.first);
        let slots = (0..SLOTS)
            .map(|slot| {
                let number = slot as i64 - leading as i64 + 1;
                if !(1..=days).contains(&number) {
                    return Slot::Blank;
                }
                let day = first + number - 1;
                let traded = ledger.and_then(|ledger| ledger.day(day));
                let what = match traded {
                    Some(pnl) => What::Traded {
                        pnl: *pnl,
                        tone: Tone::of(pnl.net()),
                        shade: shade(pnl.net(), largest),
                    },
                    None if day > today => What::Ahead,
                    None if reported_from.is_some_and(|from| day < from) => What::Unreported,
                    None => What::Quiet,
                };
                Slot::Day(DayCell {
                    day,
                    number,
                    today: day == today,
                    what,
                })
            })
            .collect();
        Self {
            month,
            weeks: month.weeks(),
            slots,
            summary: ledger.map_or(Summary::NONE, |ledger| Summary::of(ledger, month)),
            note: ledger.and_then(|ledger| note(ledger, settled, month, several)),
            earlier: reported_from.is_some_and(|from| Month::of(from) < month),
            later: month < Month::of(today),
            current: month == Month::of(today),
        }
    }
}

/// What there is to say of `month` in `ledger`: that nothing was traded,
/// in it or at all, and how far back the trades are reported (or loaded so
/// far), when the month reaches further.
fn note(ledger: &Ledger, settled: bool, month: Month, several: bool) -> Option<Note> {
    let Some(first) = ledger.first else {
        // Accounts still on their way may have some.
        return settled.then(|| Note {
            text: format!(
                "No trades are reported for {}.",
                if several {
                    "these accounts"
                } else {
                    "this account"
                }
            ),
            jump: None,
        });
    };
    let empty = ledger.of_month(month).next().is_none();
    let mut said = Vec::new();
    let loading = ledger
        .whole_from
        .filter(|from| ledger.filling && month.first() <= *from);
    if empty && loading.is_none() {
        said.push(format!("No trades in {}.", month.title()));
    }
    if let Some(whole_from) = loading {
        said.push(format!(
            "Older trades are still loading: {} and the days before it are not complete.",
            date(whole_from)
        ));
    } else if month <= Month::of(first) {
        // An exchange returns an account's latest trades, not all of them.
        said.push(format!(
            "No trades are reported before {}: an exchange returns only an account's latest.",
            date(first)
        ));
    } else if let Some(whole_from) = ledger.whole_from.filter(|from| month.first() < *from) {
        said.push(format!(
            "Before {} not every account's trades are reported.",
            date(whole_from)
        ));
    }
    (!said.is_empty()).then(|| Note {
        text: said.join(" "),
        jump: empty.then(|| ledger.nearest(month)).flatten(),
    })
}

/// The sizes [`short`] counts in above a thousand, and their letters.
const UNITS: [(f64, &str); 4] = [(1e3, "K"), (1e6, "M"), (1e9, "B"), (1e12, "T")];

/// A gain or loss in six characters at most, for a cell too narrow for it
/// to the cent: `+12.50`, `-950`, `+1.23K`, `-45.6K`, `+120K`, `+1.20M`,
/// and `0` for nothing either way. `symbol` goes after the sign (`$`).
fn shortened(amount: f64, symbol: &str) -> String {
    if !amount.is_finite() {
        return "--".to_owned();
    }
    let sign = match Tone::of(amount) {
        Tone::Gain => "+",
        Tone::Loss => "-",
        Tone::Flat => return format!("{symbol}0"),
    };
    let size = amount.abs();
    if size < 99.995 {
        return format!("{sign}{symbol}{size:.2}");
    }
    if size < 999.5 {
        return format!("{sign}{symbol}{size:.0}");
    }
    for (at, (unit, letter)) in UNITS.iter().enumerate() {
        let scaled = size / unit;
        // `999.6K` rounds up into the next size.
        if scaled >= 999.5 && at + 1 < UNITS.len() {
            continue;
        }
        let places = match scaled {
            scaled if scaled < 9.995 => 2,
            scaled if scaled < 99.95 => 1,
            _ => 0,
        };
        return format!("{sign}{symbol}{scaled:.places$}{letter}");
    }
    "--".to_owned()
}

/// [`shortened`] with no currency sign, for a day's cell: `+1.23K`.
pub(super) fn short(amount: f64) -> String {
    shortened(amount, "")
}

/// [`shortened`] in dollars, for a figure of the summary: `+$1.23K`.
pub(super) fn short_usd(amount: f64) -> String {
    shortened(amount, "$")
}
