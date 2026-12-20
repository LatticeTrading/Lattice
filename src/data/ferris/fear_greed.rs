//! The Crypto Fear & Greed Index through Ferris: how fearful or greedy the
//! crypto market is, as alternative.me scores it.
//!
//! Ferris proxies alternative.me's free API behind one cached `GET` route;
//! the app never asks alternative.me itself.
//!
//! - `GET /v1/fear-greed` ([`Ferris::fear_greed_query`]): one value a UTC
//!   day from 0 (extreme fear) to 100 (extreme greed): the latest reading
//!   (`current`), the ones a day, a week and a month before it
//!   (`yesterday`, `lastWeek`, `lastMonth`; `null` where the history does
//!   not reach), when the next one is due (`nextUpdateAt`), and every
//!   reading since 2018-02-01 (`history`, a `[time, value]` pair a day in
//!   milliseconds, oldest first). `days` and `since` cut the history; the
//!   app asks for all of it, once, and cuts every range from that.
//!
//! The reply carries `source`, `sourceUrl`, `fetchedAt` and `stale` (`true`
//! while Ferris serves its last good copy because alternative.me did not
//! answer). alternative.me allows the index to be shown only with its
//! source named beside it: a view of this data says [`SOURCE`] wherever it
//! shows a reading and opens [`FearGreed::source_url`].
//!
//! The value changes once a day and Ferris keeps a reply for an hour, so a
//! watched request is asked again every ten minutes ([`REFRESH`]) and
//! never sooner. alternative.me skipped a few days (2018-04-14 to 16,
//! 2024-10-26): the history has no point for them, and none is made up.
//!
//! A reading's class ([`Band`]) is told from its value by the bounds
//! alternative.me publishes, so a value and what it is called never
//! disagree. The reply is read leniently, member by member: a value that
//! is no number from 0 to 100 is no reading, a point that is no such pair
//! or no later than the one before is left out, and only a reply with no
//! reading at all fails.

use std::time::Duration;

use serde_json::Value;

use super::Ferris;
use crate::data::net::{ApiError, QuerySpec, Subject, Watch};

/// How often a watched request is asked again.
pub const REFRESH: Duration = Duration::from_secs(10 * 60);
/// Who the index is credited to, as a view names it.
pub const SOURCE: &str = "alternative.me";
/// The index's page there, where a view sends its reader when a reply
/// names no page of its own.
pub const SOURCE_URL: &str = "https://alternative.me/crypto/fear-and-greed-index/";
/// The site a credited page must be on.
const SITE: &str = "https://alternative.me/";
/// The index's lowest and highest value.
pub const LOWEST: f64 = 0.0;
pub const HIGHEST: f64 = 100.0;

/// What alternative.me calls a value: the five classes of the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    /// 0 to 25.
    ExtremeFear,
    /// 26 to 46.
    Fear,
    /// 47 to 54.
    Neutral,
    /// 55 to 75.
    Greed,
    /// 76 to 100.
    ExtremeGreed,
}

impl Band {
    /// Every band, from fear to greed.
    pub const ALL: [Self; 5] = [
        Self::ExtremeFear,
        Self::Fear,
        Self::Neutral,
        Self::Greed,
        Self::ExtremeGreed,
    ];

    /// The highest whole value in it.
    const fn top(self) -> f64 {
        match self {
            Self::ExtremeFear => 25.0,
            Self::Fear => 46.0,
            Self::Neutral => 54.0,
            Self::Greed => 75.0,
            Self::ExtremeGreed => HIGHEST,
        }
    }

    /// The band `value` is in, to the nearest whole value (the index is
    /// whole numbers).
    pub fn of(value: f64) -> Self {
        let value = value.round();
        Self::ALL
            .into_iter()
            .find(|band| value <= band.top())
            .unwrap_or(Self::ExtremeGreed)
    }

    /// alternative.me's name for it.
    pub fn label(self) -> &'static str {
        match self {
            Self::ExtremeFear => "Extreme Fear",
            Self::Fear => "Fear",
            Self::Neutral => "Neutral",
            Self::Greed => "Greed",
            Self::ExtremeGreed => "Extreme Greed",
        }
    }

    /// What ids name it.
    pub fn id(self) -> &'static str {
        match self {
            Self::ExtremeFear => "extreme-fear",
            Self::Fear => "fear",
            Self::Neutral => "neutral",
            Self::Greed => "greed",
            Self::ExtremeGreed => "extreme-greed",
        }
    }

    /// Where it starts and ends on a scale drawn from [`LOWEST`] to
    /// [`HIGHEST`]: halfway between its whole values and its neighbors',
    /// so the bands meet and every whole value is inside its own.
    pub fn span(self) -> (f64, f64) {
        let at = Self::ALL.iter().position(|band| *band == self).unwrap_or(0);
        let from = match at.checked_sub(1) {
            Some(below) => Self::ALL[below].top() + 0.5,
            None => LOWEST,
        };
        let to = match self {
            Self::ExtremeGreed => HIGHEST,
            band => band.top() + 0.5,
        };
        (from, to)
    }
}

/// The index on one day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// The start of its UTC day, in Unix milliseconds.
    pub time_ms: f64,
    /// 0 (extreme fear) to 100 (extreme greed).
    pub value: f64,
}

impl Reading {
    /// The reading in `value`, an object with `timestamp` and `value`.
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            time_ms: number(value, "timestamp")?,
            value: number(value, "value").filter(in_range)?,
        })
    }

    /// What alternative.me calls it.
    pub fn band(&self) -> Band {
        Band::of(self.value)
    }
}

/// Whether `value` is one the index takes.
fn in_range(value: &f64) -> bool {
    (LOWEST..=HIGHEST).contains(value)
}

/// The index as Ferris last had it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FearGreed {
    /// The latest reading: the history's last point.
    pub current: Option<Reading>,
    /// The readings a day, a week and thirty days before the latest (the
    /// nearest older one where that day was skipped); `None` where the
    /// history does not reach.
    pub yesterday: Option<Reading>,
    pub last_week: Option<Reading>,
    pub last_month: Option<Reading>,
    /// When alternative.me says the next reading is due, in Unix
    /// milliseconds; `None` when it did not say.
    pub next_update_at_ms: Option<f64>,
    /// Every reading, oldest first, each later than the last. Days
    /// alternative.me skipped have no point.
    pub history: Vec<Reading>,
    /// When Ferris got it from alternative.me, in Unix milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// Ferris is serving its last good copy: alternative.me did not answer.
    pub stale: bool,
    /// The page of alternative.me the index is credited to.
    pub source_url: String,
}

impl FearGreed {
    /// The index in `reply`; an error when it holds no reading.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let mut history: Vec<Reading> = Vec::new();
        let points = reply.get("history").and_then(Value::as_array);
        for point in points.into_iter().flatten() {
            let read = |at: usize| point.get(at)?.as_f64().filter(|value| value.is_finite());
            let (Some(time_ms), Some(value)) = (read(0), read(1).filter(in_range)) else {
                continue;
            };
            // Oldest first, as the plot reads a series.
            if history.last().is_none_or(|last| time_ms > last.time_ms) {
                history.push(Reading { time_ms, value });
            }
        }
        let member = |name: &str| reply.get(name).and_then(Reading::read);
        let current = member("current").or_else(|| history.last().copied());
        if current.is_none() {
            return Err(ApiError::invalid_response("the reply holds no reading"));
        }
        Ok(Self {
            current,
            yesterday: member("yesterday"),
            last_week: member("lastWeek"),
            last_month: member("lastMonth"),
            next_update_at_ms: number(reply, "nextUpdateAt"),
            history,
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: reply.get("stale").and_then(Value::as_bool).unwrap_or(false),
            source_url: source_url(reply),
        })
    }
}

/// The finite number `value` holds as `name`.
fn number(value: &Value, name: &str) -> Option<f64> {
    value
        .get(name)?
        .as_f64()
        .filter(|number| number.is_finite())
}

/// The page a reply is credited to: its `sourceUrl` while that is a page
/// of alternative.me's site (what a press opens outside the app is never
/// taken from a reply unchecked), else the index's page.
fn source_url(reply: &Value) -> String {
    reply
        .get("sourceUrl")
        .and_then(Value::as_str)
        .filter(|page| page.starts_with(SITE))
        .filter(|page| !page.chars().any(|c| c.is_whitespace() || c.is_control()))
        .unwrap_or(SOURCE_URL)
        .to_owned()
}

impl Ferris {
    /// The Fear & Greed Index with all of its history: one request shared
    /// by everything showing it, and asked again every [`REFRESH`] while
    /// watched.
    pub fn fear_greed_query(&self) -> QuerySpec<FearGreed> {
        let http = self.http.clone();
        QuerySpec::new("ferris:fear-greed".to_owned(), move || {
            let http = http.clone();
            async move { FearGreed::read(&http.get::<Value>("/v1/fear-greed").await?) }
        })
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: "Fear & Greed Index".to_owned(),
            detail: "Daily readings and their history".to_owned(),
        })
    }

    /// Watches the Fear & Greed Index.
    pub fn watch_fear_greed(&self) -> Watch<FearGreed> {
        self.queries.watch(self.fear_greed_query())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_value_is_in_the_band_alternative_me_puts_it_in() {
        let named = |value: f64| Band::of(value).label();
        assert_eq!((named(0.0), named(25.0)), ("Extreme Fear", "Extreme Fear"));
        assert_eq!((named(26.0), named(46.0)), ("Fear", "Fear"));
        assert_eq!((named(47.0), named(54.0)), ("Neutral", "Neutral"));
        assert_eq!((named(55.0), named(75.0)), ("Greed", "Greed"));
        assert_eq!(
            (named(76.0), named(100.0)),
            ("Extreme Greed", "Extreme Greed")
        );
        // The bands meet, from one end of the scale to the other, and each
        // whole value is inside its own.
        let spans = Band::ALL.map(Band::span);
        assert_eq!((spans[0].0, spans[4].1), (LOWEST, HIGHEST));
        assert!(spans.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert_eq!(Band::Neutral.span(), (46.5, 54.5));
        for value in 0..=100 {
            let value = f64::from(value);
            let (from, to) = Band::of(value).span();
            assert!((from..=to).contains(&value), "{value}");
        }
        assert!(Band::ALL.iter().all(|band| !band.id().contains(' ')));
    }

    /// The live route's reply, cut to a few days (read off Ferris on
    /// 2026-12-20).
    fn live() -> Value {
        json!({
            "source": "alternative.me",
            "sourceUrl": "https://alternative.me/crypto/fear-and-greed-index/",
            "fetchedAt": 1_797_759_009_959_u64,
            "stale": false,
            "current": { "timestamp": 1_797_724_800_000_u64, "value": 13,
                "classification": "Extreme Fear" },
            "yesterday": { "timestamp": 1_797_638_400_000_u64, "value": 12,
                "classification": "Extreme Fear" },
            "lastWeek": { "timestamp": 1_797_120_000_000_u64, "value": 7,
                "classification": "Extreme Fear" },
            "lastMonth": { "timestamp": 1_795_132_800_000_u64, "value": 12,
                "classification": "Extreme Fear" },
            "nextUpdateAt": 1_797_811_200_424_u64,
            "total": 3241,
            "history": [
                [1_797_552_000_000_u64, 10],
                [1_797_638_400_000_u64, 12],
                [1_797_724_800_000_u64, 13],
            ],
        })
    }

    #[test]
    fn the_index_reads_its_readings_and_its_history_in_order() {
        let index = FearGreed::read(&live()).unwrap();
        let current = index.current.unwrap();
        assert_eq!(
            (current.time_ms, current.value, current.band()),
            (1_797_724_800_000.0, 13.0, Band::ExtremeFear)
        );
        assert_eq!(index.yesterday.map(|reading| reading.value), Some(12.0));
        assert_eq!(index.last_week.map(|reading| reading.value), Some(7.0));
        assert_eq!(index.last_month.map(|reading| reading.value), Some(12.0));
        assert_eq!(index.next_update_at_ms, Some(1_797_811_200_424.0));
        assert_eq!(index.fetched_at_ms, Some(1_797_759_009_959.0));
        assert!(!index.stale);
        assert_eq!(index.source_url, SOURCE_URL);
        assert_eq!(index.history.len(), 3);
        assert_eq!(index.history.last(), index.current.as_ref());
    }

    #[test]
    fn the_index_reads_leniently_and_keeps_what_it_can() {
        let index = FearGreed::read(&json!({
            "sourceUrl": "https://example.com/fear",
            "fetchedAt": "now",
            "stale": true,
            "current": { "timestamp": 3_000, "value": "13" },
            "yesterday": null,
            "lastWeek": { "timestamp": 1_000, "value": 140 },
            "lastMonth": { "value": 20 },
            "nextUpdateAt": null,
            "history": [
                [1_000, 30],
                [2_000, null],
                [2_500, 101],
                [1_000, 45],
                "not a point",
                [3_000],
                [4_000, 55.0],
            ],
        }))
        .unwrap();
        // A point that is no pair of a time and a value from 0 to 100, or
        // no later than the one before, is left out.
        let history: Vec<(f64, f64)> = index
            .history
            .iter()
            .map(|reading| (reading.time_ms, reading.value))
            .collect();
        assert_eq!(history, [(1_000.0, 30.0), (4_000.0, 55.0)]);
        // A reading of the wrong type is none; the latest is then the
        // history's last.
        assert_eq!(index.current, index.history.last().copied());
        assert_eq!(
            (index.yesterday, index.last_week, index.last_month),
            (None, None, None)
        );
        assert_eq!((index.next_update_at_ms, index.fetched_at_ms), (None, None));
        assert!(index.stale);
        // A page that is not alternative.me's is never what a press opens.
        assert_eq!(index.source_url, SOURCE_URL);
        let elsewhere = json!({
            "sourceUrl": "https://alternative.me.example.com/",
            "current": { "timestamp": 1, "value": 50 },
        });
        assert_eq!(FearGreed::read(&elsewhere).unwrap().source_url, SOURCE_URL);

        // The gauge alone (`days=0`): a reading and no history.
        let gauge = FearGreed::read(&json!({
            "sourceUrl": "https://alternative.me/crypto/",
            "current": { "timestamp": 1, "value": 50 },
            "history": [],
        }))
        .unwrap();
        assert_eq!(
            gauge.current.map(|reading| reading.band()),
            Some(Band::Neutral)
        );
        assert!(gauge.history.is_empty());
        assert_eq!(gauge.source_url, "https://alternative.me/crypto/");
        // No reading at all is the only failure.
        assert!(FearGreed::read(&json!({ "history": [], "total": 0 })).is_err());
        assert!(FearGreed::read(&json!({ "current": { "value": 13 } })).is_err());
    }
}
