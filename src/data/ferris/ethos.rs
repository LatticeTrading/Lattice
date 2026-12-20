//! Ethos Network through Ferris: reputation markets, and people's
//! credibility scores.
//!
//! Ethos scores a person's credibility (0 to 2,800, in ten named levels:
//! [`LEVELS`]) and runs a market on each of a few dozen of them, where
//! trust and distrust in the person are bought and sold for WHUF; the two
//! prices add up to one. Ferris proxies Ethos's public API behind cached
//! `GET` routes under `/v1/ethos` and projects their replies down to what
//! a client shows; the app never asks Ethos itself. The routes read here:
//!
//! - `GET /v1/ethos/markets?limit=1000` ([`Ferris::ethos_markets_query`]):
//!   every market, the most traded over the last day first, each with its
//!   person, with the rate WHUF converts to US dollars at (`whufUsd`).
//!   There are few enough (53 on 2026-12-20) that one reply holds them
//!   all, so what lists or searches them asks for nothing more.
//! - `GET /v1/ethos/markets/{id}/candles?interval=&side=`
//!   ([`Ferris::ethos_candles_query`]): one side's price in a market over
//!   time, bars of `[time, open, high, low, close, volume]` with the time
//!   in milliseconds and no volume. Ethos keeps the newest 1,001 bars of
//!   an interval at most, so a finer interval reaches less far back. A
//!   market Ethos does not have answers with no bars, not an error.
//! - `GET /v1/ethos/users/{userkey}` ([`Ferris::ethos_user_query`]): one
//!   person. A userkey is `profileId:21086`, `address:0x…`, `x:handle` or
//!   `service:x.com:295218901`; one nobody has is `404 NOT_FOUND`.
//! - `GET /v1/ethos/users/{userkey}/score-history?duration=`
//!   ([`Ferris::ethos_score_query`]): the person's score over the last
//!   month, quarter, year or all of it, points of `[time, score]` a day or
//!   a week apart.
//! - `GET /v1/ethos/users?search=&limit=` ([`Ferris::ethos_people_query`]):
//!   the people a text of two characters or more finds.
//!
//! Every reply carries `source`, `sourceUrl`, `fetchedAt` and `stale`
//! (`true` while Ferris serves its last good copy because Ethos did not
//! answer). A view of this data credits Ethos and opens the reply's page,
//! or the person's ([`Person::profile_url`]) where it is about one.
//!
//! Ethos's anonymous rate limit is strict and shared by everyone using a
//! Ferris, which keeps markets for 30 seconds, hourly and longer bars for a
//! minute, people for five and score histories for ten. A watched request
//! is asked again no sooner than that ([`MARKETS_REFRESH`],
//! [`CANDLES_REFRESH`], [`PEOPLE_REFRESH`]).
//!
//! Ferris's query readers refuse a parameter they do not know, so a
//! request names only the ones above. Replies are read leniently, member
//! by member: a figure of the wrong type is no figure, a row without what
//! identifies it is left out, and only a reply without its list fails.

use std::time::Duration;

use serde_json::Value;

use super::{Candle, Ferris};
use crate::data::net::{ApiError, QuerySpec, Subject, Watch};

/// How often the watched markets are asked again.
pub const MARKETS_REFRESH: Duration = Duration::from_secs(60);
/// How often a watched market's bars are asked again.
pub const CANDLES_REFRESH: Duration = Duration::from_secs(60);
/// How often a watched person and their score's history are asked again,
/// and how long a search's answer is served without asking.
pub const PEOPLE_REFRESH: Duration = Duration::from_secs(10 * 60);
/// Ethos's site: where a view sends its reader when a reply names no page
/// of its own, and what every page a press opens must be under.
pub const SITE_URL: &str = "https://app.ethos.network";
/// The code Ferris answers a userkey nobody has with (`404`).
pub const NOT_FOUND: &str = "NOT_FOUND";
/// The most markets Ferris sends in one reply, which is what is asked for.
const MARKETS_LIMIT: u32 = 1000;
/// The most people a search asks for (Ferris sends 50 at most).
const PEOPLE_LIMIT: u32 = 20;
/// The fewest characters Ferris searches people for.
pub const SEARCH_MIN: usize = 2;

/// Ethos's credibility levels, lowest first, each with the least score in
/// it: what Ferris names a score's `level` by (Ethos's whitepaper,
/// 2026-11). A score runs from 0 to [`MAX_SCORE`].
pub const LEVELS: [(&str, f64); 10] = [
    ("untrusted", 0.0),
    ("questionable", 800.0),
    ("neutral", 1200.0),
    ("known", 1400.0),
    ("established", 1600.0),
    ("reputable", 1800.0),
    ("exemplary", 2000.0),
    ("distinguished", 2200.0),
    ("revered", 2400.0),
    ("renowned", 2600.0),
];
/// The highest score there is.
pub const MAX_SCORE: f64 = 2800.0;

/// The level `score` is in.
pub fn level_of(score: f64) -> &'static str {
    LEVELS
        .iter()
        .rev()
        .find(|(_, least)| score >= *least)
        .map_or(LEVELS[0].0, |(name, _)| name)
}

/// The reviews a person has received, by what they said of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reviews {
    pub positive: u64,
    pub neutral: u64,
    pub negative: u64,
}

/// A person as Ethos knows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    /// What Ethos's routes know them by (`profileId:21086`, or
    /// `service:x.com:295218901` for one with no profile).
    pub userkey: Option<String>,
    /// What they are called: their display name, or their handle.
    pub name: String,
    /// Their handle on X.
    pub username: Option<String>,
    /// Their credibility score.
    pub score: Option<f64>,
    /// The level the score is in, as Ferris names it (`known`).
    pub level: Option<String>,
    /// Their page on Ethos.
    pub profile_url: Option<String>,
    pub reviews: Option<Reviews>,
}

impl Person {
    /// The person in `value`; `None` for one with neither a name nor a
    /// handle.
    fn read(value: &Value) -> Option<Self> {
        let username = string(value, "username");
        let name = string(value, "displayName").or_else(|| username.clone())?;
        let reviews = value.get("reviews").filter(|reviews| reviews.is_object());
        let count =
            |reviews: &Value, name: &str| reviews.get(name).and_then(Value::as_u64).unwrap_or(0);
        Some(Self {
            userkey: string(value, "userkey"),
            name,
            username,
            score: number(value, "score"),
            level: string(value, "level"),
            profile_url: value
                .get("profileUrl")
                .and_then(Value::as_str)
                .and_then(page_of)
                .map(str::to_owned),
            reviews: reviews.map(|reviews| Reviews {
                positive: count(reviews, "positive"),
                neutral: count(reviews, "neutral"),
                negative: count(reviews, "negative"),
            }),
        })
    }

    /// Their handle as it is written: `@TrenchmadeB`.
    pub fn handle(&self) -> Option<String> {
        self.username
            .as_ref()
            .map(|username| format!("@{username}"))
    }

    /// Whether `text` (lower case) is in their name or their handle.
    pub fn matches(&self, text: &str) -> bool {
        let within = |told: &str| told.to_lowercase().contains(text);
        within(&self.name) || self.username.as_deref().is_some_and(within)
    }
}

/// One reputation market. Amounts are in WHUF.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Market {
    /// Its number, which the market routes know it by.
    pub id: u64,
    /// The person it is on.
    pub subject: Option<Person>,
    /// What trust in the person costs, between 0 and 1; with
    /// [`Self::distrust_price`] it adds up to 1.
    pub trust_price: Option<f64>,
    pub distrust_price: Option<f64>,
    /// How its trust price moved over the last day, in percent.
    pub change_24h: Option<f64>,
    /// What was traded in it over the last day, and ever.
    pub volume_24h: Option<f64>,
    pub volume_total: Option<f64>,
    /// What it holds for those who bought into it.
    pub backing: Option<f64>,
}

impl Market {
    /// The market in `value`; `None` without its number.
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_u64()?,
            subject: value.get("subject").and_then(Person::read),
            trust_price: number(value, "trustPrice"),
            distrust_price: number(value, "distrustPrice"),
            change_24h: number(value, "priceChange24h"),
            volume_24h: number(value, "volume24h"),
            volume_total: number(value, "volumeTotal"),
            backing: number(value, "backing"),
        })
    }

    /// What it is called: its person's name, or its number.
    pub fn name(&self) -> String {
        match &self.subject {
            Some(subject) => subject.name.clone(),
            None => format!("Market {}", self.id),
        }
    }

    /// Its person's score.
    pub fn score(&self) -> Option<f64> {
        self.subject.as_ref()?.score
    }
}

/// Every reputation market as Ferris last had them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Markets {
    /// The markets, the most traded over the last day first.
    pub markets: Vec<Market>,
    /// What every market holds together, and what was traded in them over
    /// the last day, in WHUF.
    pub backing: Option<f64>,
    pub volume_24h: Option<f64>,
    /// What one WHUF is worth in US dollars.
    pub whuf_usd: Option<f64>,
    /// When Ferris got them from Ethos, in Unix milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
    /// The page of Ethos they are credited to.
    pub source_url: String,
}

impl Markets {
    /// The markets in `reply`; an error when it holds no list.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("markets")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no markets"))?;
        let summary = reply.get("summary").unwrap_or(&Value::Null);
        Ok(Self {
            markets: rows.iter().filter_map(Market::read).collect(),
            backing: number(summary, "backing"),
            volume_24h: number(summary, "volume24h"),
            whuf_usd: number(reply, "whufUsd").filter(|rate| *rate > 0.0),
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
            source_url: source_url(reply),
        })
    }

    /// The market numbered `id`.
    pub fn market(&self, id: u64) -> Option<&Market> {
        self.markets.iter().find(|market| market.id == id)
    }
}

/// How long one bar of a market's price history is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interval {
    FiveMinutes,
    QuarterHour,
    Hour,
    Day,
    Week,
}

impl Interval {
    /// Every interval asked for, shortest first.
    pub const ALL: [Self; 5] = [
        Self::FiveMinutes,
        Self::QuarterHour,
        Self::Hour,
        Self::Day,
        Self::Week,
    ];

    /// What the route (and a saved setting) calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::QuarterHour => "15m",
            Self::Hour => "1h",
            Self::Day => "1d",
            Self::Week => "1w",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|interval| interval.id() == id)
    }

    /// Whether its bars are a day or longer: a time of day says nothing
    /// of one.
    pub fn is_daily(self) -> bool {
        matches!(self, Self::Day | Self::Week)
    }
}

/// Which of a market's two prices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Trust,
    Distrust,
}

impl Side {
    pub const ALL: [Self; 2] = [Self::Trust, Self::Distrust];

    /// What the route (and a saved setting) calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Trust => "trust",
            Self::Distrust => "distrust",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Trust => "Trust",
            Self::Distrust => "Distrust",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|side| side.id() == id)
    }
}

/// One side's price in a market over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketCandles {
    /// The bars, oldest first, each later than the last, in WHUF. None
    /// carries a volume.
    pub candles: Vec<Candle>,
    /// When Ferris got them from Ethos, in Unix milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
    /// The page of Ethos they are credited to.
    pub source_url: String,
}

impl MarketCandles {
    /// The bars in `reply`; an error when it holds no list of them.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("candles")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no candles"))?;
        let mut candles: Vec<Candle> = Vec::with_capacity(rows.len());
        for bar in rows.iter().filter_map(Candle::from_value) {
            // Oldest first, as the plot reads a series.
            if candles.last().is_none_or(|last| bar.time > last.time) {
                candles.push(bar);
            }
        }
        Ok(Self {
            candles,
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
            source_url: source_url(reply),
        })
    }
}

/// One person, asked for by their userkey.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub person: Person,
    /// When Ferris got them from Ethos, in Unix milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
    /// The person's page on Ethos, which they are credited to.
    pub source_url: String,
}

impl Profile {
    /// The person in `reply`; an error when it names none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let person = reply
            .get("user")
            .and_then(Person::read)
            .ok_or_else(|| ApiError::invalid_response("the reply names no user"))?;
        Ok(Self {
            person,
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
            source_url: source_url(reply),
        })
    }

    /// The person's page: their own, else the reply's.
    pub fn page(&self) -> &str {
        self.person
            .profile_url
            .as_deref()
            .unwrap_or(&self.source_url)
    }
}

/// The stretch of a score's history asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    Month,
    Quarter,
    Year,
    All,
}

impl Span {
    /// Every stretch, shortest first.
    pub const ALL: [Self; 4] = [Self::Month, Self::Quarter, Self::Year, Self::All];

    /// What the route (and a saved setting) calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Month => "30d",
            Self::Quarter => "90d",
            Self::Year => "1y",
            Self::All => "all",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|span| span.id() == id)
    }
}

/// A person's score at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScorePoint {
    /// In Unix milliseconds.
    pub time_ms: f64,
    pub score: f64,
}

/// A person's score, now and over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScoreHistory {
    /// Their score now.
    pub score: Option<f64>,
    /// The level it is in, as Ferris names it.
    pub level: Option<String>,
    /// Their score over time, oldest first, each time later than the last.
    pub points: Vec<ScorePoint>,
    /// When Ferris got it from Ethos, in Unix milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
    /// The page of Ethos that breaks the score down.
    pub source_url: String,
}

impl ScoreHistory {
    /// The history in `reply`; an error when it holds no points' list.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("points")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no score history"))?;
        let mut points: Vec<ScorePoint> = Vec::with_capacity(rows.len());
        for point in rows {
            let read = |at: usize| point.get(at)?.as_f64().filter(|value| value.is_finite());
            let (Some(time_ms), Some(score)) = (read(0), read(1)) else {
                continue;
            };
            if points.last().is_none_or(|last| time_ms > last.time_ms) {
                points.push(ScorePoint { time_ms, score });
            }
        }
        Ok(Self {
            score: number(reply, "score"),
            level: string(reply, "level"),
            points,
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
            source_url: source_url(reply),
        })
    }
}

/// The people a search found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct People {
    /// The ones with a userkey, as Ethos ranks them.
    pub people: Vec<Person>,
}

impl People {
    /// The people in `reply`; an error when it holds no list.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("users")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no users"))?;
        Ok(Self {
            people: rows
                .iter()
                .filter_map(Person::read)
                .filter(|person| person.userkey.is_some())
                .collect(),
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

/// The text `value` holds as `name`, when it says anything.
fn string(value: &Value, name: &str) -> Option<String> {
    let text = value.get(name)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Whether `reply` is Ferris's last good copy.
fn stale(reply: &Value) -> bool {
    reply.get("stale").and_then(Value::as_bool).unwrap_or(false)
}

/// `page` while it is a page of Ethos's site: what a press opens outside
/// the app is never taken from a reply unchecked.
fn page_of(page: &str) -> Option<&str> {
    let within = page == SITE_URL
        || page
            .strip_prefix(SITE_URL)
            .is_some_and(|rest| rest.starts_with('/'));
    (within && !page.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(page)
}

/// The page a reply is credited to: its `sourceUrl` while that is a page
/// of Ethos's site, else the site.
fn source_url(reply: &Value) -> String {
    reply
        .get("sourceUrl")
        .and_then(Value::as_str)
        .and_then(page_of)
        .unwrap_or(SITE_URL)
        .to_owned()
}

/// `userkey` as one segment of a path: everything but letters, digits and
/// `-._~` percent-encoded (its colons too, which Ferris reads either way).
fn encoded(userkey: &str) -> String {
    let mut out = String::with_capacity(userkey.len());
    for byte in userkey.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A userkey as requests and keys name it. Its case is kept: an address
/// and a handle are found either way, a service's name is not.
pub fn normalized(userkey: &str) -> String {
    userkey.trim().to_owned()
}

/// The path of the list of every market.
fn markets_path() -> String {
    format!("/v1/ethos/markets?limit={MARKETS_LIMIT}")
}

/// The path of the bars of `side` in the market numbered `market`.
fn candles_path(market: u64, interval: Interval, side: Side) -> String {
    format!(
        "/v1/ethos/markets/{market}/candles?interval={}&side={}",
        interval.id(),
        side.id()
    )
}

/// The path of a search for the people `text` finds.
fn people_path(text: &str) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("search", text);
    query.append_pair("limit", &PEOPLE_LIMIT.to_string());
    format!("/v1/ethos/users?{}", query.finish())
}

impl Ferris {
    /// Every reputation market: shared by everything listing them, and
    /// asked again every [`MARKETS_REFRESH`] while watched.
    pub fn ethos_markets_query(&self) -> QuerySpec<Markets> {
        let (http, path) = (self.http.clone(), markets_path());
        QuerySpec::new(format!("ferris:ethos:{path}"), move || {
            let (http, path) = (http.clone(), path.clone());
            async move { Markets::read(&http.get::<Value>(&path).await?) }
        })
        .refresh_every(MARKETS_REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: "Ethos markets".to_owned(),
            detail: "Every reputation market".to_owned(),
        })
    }

    /// Watches every reputation market.
    pub fn watch_ethos_markets(&self) -> Watch<Markets> {
        self.queries.watch(self.ethos_markets_query())
    }

    /// The price of `side` in the market numbered `market`, a bar an
    /// `interval`: shared by everything charting it, and asked again every
    /// [`CANDLES_REFRESH`] while watched.
    pub fn ethos_candles_query(
        &self,
        market: u64,
        interval: Interval,
        side: Side,
    ) -> QuerySpec<MarketCandles> {
        let (http, path) = (self.http.clone(), candles_path(market, interval, side));
        QuerySpec::new(format!("ferris:ethos:{path}"), move || {
            let (http, path) = (http.clone(), path.clone());
            async move { MarketCandles::read(&http.get::<Value>(&path).await?) }
        })
        .refresh_every(CANDLES_REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: format!("Ethos market {market}"),
            detail: format!("{} price · {}", side.label(), interval.id()),
        })
    }

    /// Watches the price of `side` in the market numbered `market`.
    pub fn watch_ethos_candles(
        &self,
        market: u64,
        interval: Interval,
        side: Side,
    ) -> Watch<MarketCandles> {
        self.queries
            .watch(self.ethos_candles_query(market, interval, side))
    }

    /// The person `userkey` names: shared by everything showing them, and
    /// asked again every [`PEOPLE_REFRESH`] while watched.
    pub fn ethos_user_query(&self, userkey: &str) -> QuerySpec<Profile> {
        let (http, userkey) = (self.http.clone(), normalized(userkey));
        let path = format!("/v1/ethos/users/{}", encoded(&userkey));
        let named = userkey.clone();
        QuerySpec::new(format!("ferris:ethos:user:{userkey}"), move || {
            let (http, path, empty) = (http.clone(), path.clone(), userkey.is_empty());
            async move {
                if empty {
                    return Err(ApiError::invalid_request("no user to ask Ethos for"));
                }
                Profile::read(&http.get::<Value>(&path).await?)
            }
        })
        .refresh_every(PEOPLE_REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: format!("Ethos {named}"),
            detail: "Profile".to_owned(),
        })
    }

    /// Watches the person `userkey` names.
    pub fn watch_ethos_user(&self, userkey: &str) -> Watch<Profile> {
        self.queries.watch(self.ethos_user_query(userkey))
    }

    /// The score of the person `userkey` names over `span`: shared by
    /// everything charting it, and asked again every [`PEOPLE_REFRESH`]
    /// while watched.
    pub fn ethos_score_query(&self, userkey: &str, span: Span) -> QuerySpec<ScoreHistory> {
        let (http, userkey) = (self.http.clone(), normalized(userkey));
        let path = format!(
            "/v1/ethos/users/{}/score-history?duration={}",
            encoded(&userkey),
            span.id()
        );
        let named = userkey.clone();
        let key = format!("ferris:ethos:score:{userkey}:{}", span.id());
        QuerySpec::new(key, move || {
            let (http, path, empty) = (http.clone(), path.clone(), userkey.is_empty());
            async move {
                if empty {
                    return Err(ApiError::invalid_request("no user to ask Ethos for"));
                }
                ScoreHistory::read(&http.get::<Value>(&path).await?)
            }
        })
        .refresh_every(PEOPLE_REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: format!("Ethos {named}"),
            detail: format!("Score history · {}", span.id()),
        })
    }

    /// Watches the score of the person `userkey` names over `span`.
    pub fn watch_ethos_score(&self, userkey: &str, span: Span) -> Watch<ScoreHistory> {
        self.queries.watch(self.ethos_score_query(userkey, span))
    }

    /// The people `text` finds: one request per text, whose answer is
    /// served for [`PEOPLE_REFRESH`] without asking again. Ferris refuses a
    /// text shorter than [`SEARCH_MIN`] characters; ask for none.
    pub fn ethos_people_query(&self, text: &str) -> QuerySpec<People> {
        let (http, text) = (self.http.clone(), text.trim().to_owned());
        let path = people_path(&text);
        QuerySpec::new(format!("ferris:ethos:{path}"), move || {
            let (http, path) = (http.clone(), path.clone());
            async move { People::read(&http.get::<Value>(&path).await?) }
        })
        .fresh_for(PEOPLE_REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: "Ethos people".to_owned(),
            detail: format!("\"{text}\""),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn requests_name_only_what_ferris_reads() {
        assert_eq!(markets_path(), "/v1/ethos/markets?limit=1000");
        assert_eq!(
            candles_path(20, Interval::Hour, Side::Trust),
            "/v1/ethos/markets/20/candles?interval=1h&side=trust"
        );
        assert_eq!(
            candles_path(7, Interval::Week, Side::Distrust),
            "/v1/ethos/markets/7/candles?interval=1w&side=distrust"
        );
        assert_eq!(
            people_path("vitalik b"),
            "/v1/ethos/users?search=vitalik+b&limit=20"
        );
        // A userkey is one segment of its path, whatever it holds.
        assert_eq!(encoded("profileId:21086"), "profileId%3A21086");
        assert_eq!(
            encoded("service:x.com:295218901"),
            "service%3Ax.com%3A295218901"
        );
        assert_eq!(normalized(" x:VitalikButerin "), "x:VitalikButerin");
        for interval in Interval::ALL {
            assert_eq!(Interval::from_id(interval.id()), Some(interval));
        }
        for span in Span::ALL {
            assert_eq!(Span::from_id(span.id()), Some(span));
        }
        for side in Side::ALL {
            assert_eq!(Side::from_id(side.id()), Some(side));
        }
        assert!(Interval::Day.is_daily() && !Interval::Hour.is_daily());
    }

    #[test]
    fn a_score_is_in_the_level_ferris_names() {
        assert_eq!(level_of(0.0), "untrusted");
        assert_eq!(level_of(799.9), "untrusted");
        assert_eq!(level_of(1406.0), "known");
        assert_eq!(level_of(2623.0), "renowned");
        assert_eq!(level_of(-5.0), "untrusted");
        assert!(LEVELS.windows(2).all(|pair| pair[0].1 < pair[1].1));
        assert!(LEVELS.iter().all(|(_, least)| *least < MAX_SCORE));
    }

    /// A market as the live route sent it on 2026-12-20.
    fn market() -> Value {
        json!({
            "id": 20,
            "subject": {
                "userkey": "profileId:21086", "profileId": 21086,
                "displayName": "Brandon S", "username": "TrenchmadeB",
                "avatarUrl": "https://pbs.twimg.com/profile_images/2124498585400020992/7RrMVrqf.jpg",
                "score": 1406.0, "level": "known", "humanVerified": true,
                "profileUrl": "https://app.ethos.network/profile/x/TrenchmadeB",
                "reviews": { "positive": 15, "neutral": 1, "negative": 3 },
            },
            "trustPrice": 0.41449915801499737, "distrustPrice": 0.5855008419850026,
            "trustSupply": 114.61337069326234, "distrustSupply": 158.58937039358887,
            "backing": 48.56468005517073, "volume24h": 28.990352557441973,
            "volumeTotal": 7081.040208629957, "priceChange24h": -14.836170159889262,
            "createdAt": 1_792_254_913_000_u64,
            "creatorAddress": "0xDf7d51D8B3D7d96165A4eE5BeD5c573A5F1Cc3ed",
        })
    }

    #[test]
    fn markets_read_leniently_and_keep_what_they_can() {
        let markets = Markets::read(&json!({
            "source": "ethos",
            "sourceUrl": "https://app.ethos.network/markets",
            "fetchedAt": 1_797_759_015_832_u64,
            "stale": true,
            "whufUsd": 0.646,
            "summary": { "markets": 53, "backing": 4512.33, "volume24h": "n/a",
                "volumeTotal": 20365.04 },
            "total": 53,
            "markets": [
                market(),
                { "id": 31, "subject": null, "trustPrice": "0.5", "backing": null },
                { "id": 32, "subject": { "displayName": " ", "username": "handle_only",
                    "profileUrl": "https://example.com/profile/x/handle_only",
                    "reviews": "none" } },
                { "subject": { "displayName": "No id" } },
                "not a market",
            ],
        }))
        .unwrap();
        assert_eq!(markets.markets.len(), 3);
        assert!(markets.stale);
        assert_eq!(markets.whuf_usd, Some(0.646));
        assert_eq!((markets.backing, markets.volume_24h), (Some(4512.33), None));
        assert_eq!(markets.source_url, "https://app.ethos.network/markets");

        let first = markets.market(20).unwrap();
        assert_eq!(first.name(), "Brandon S");
        assert_eq!(first.score(), Some(1406.0));
        assert_eq!(first.change_24h, Some(-14.836170159889262));
        let person = first.subject.as_ref().unwrap();
        assert_eq!(person.userkey.as_deref(), Some("profileId:21086"));
        assert_eq!(person.handle().as_deref(), Some("@TrenchmadeB"));
        assert_eq!(person.level.as_deref(), Some("known"));
        assert_eq!(
            person.reviews,
            Some(Reviews {
                positive: 15,
                neutral: 1,
                negative: 3
            })
        );
        assert!(person.matches("brandon") && person.matches("trenchmade"));
        assert!(!person.matches("vitalik"));

        // A market with no person goes by its number; a figure of the
        // wrong type is no figure.
        let bare = markets.market(31).unwrap();
        assert_eq!(bare.name(), "Market 31");
        assert_eq!(
            (bare.trust_price, bare.backing, bare.score()),
            (None, None, None)
        );
        // A person with no name goes by their handle, and a page that is
        // not Ethos's is never what a press opens.
        let handle = markets.market(32).unwrap().subject.as_ref().unwrap();
        assert_eq!(handle.name, "handle_only");
        assert_eq!(
            (handle.profile_url.as_deref(), handle.reviews),
            (None, None)
        );
        assert!(markets.market(99).is_none());

        // No list at all is the only failure.
        assert!(Markets::read(&json!({ "total": 3 })).is_err());
        let empty = Markets::read(&json!({ "markets": [], "whufUsd": 0 })).unwrap();
        assert_eq!((empty.whuf_usd, empty.stale), (None, false));
        assert_eq!(empty.source_url, SITE_URL);
    }

    #[test]
    fn candles_read_in_order_with_no_volume() {
        let candles = MarketCandles::read(&json!({
            "source": "ethos", "sourceUrl": "https://app.ethos.network/markets",
            "fetchedAt": 1_797_759_237_870_u64, "stale": false,
            "marketId": 20, "interval": "1w", "side": "trust", "unit": "WHUF",
            "candles": [
                [1_792_254_913_000_u64, 0.5, 0.5146419511378849, 0.5, 0.5003913566710102, null],
                [1_792_368_000_000_u64, 0.5003913566710102, 0.5022094884455364,
                 0.5003913566710102, 0.5022094884455364, null],
                [1_792_368_000_000_u64, 0.9, 0.9, 0.9, 0.9, null],
                [1_792_972_800_000_u64, 0.5, null, 0.5, 0.5, null],
                "not a bar",
                [1_797_206_400_000_u64, 0.5871853623148773, 0.679379909098237,
                 0.4052010496528451, 0.41449915801499737, null],
            ],
        }))
        .unwrap();
        // A bar no later than the one before, or without a price, is left
        // out; times are whole seconds.
        assert_eq!(candles.candles.len(), 3);
        let first = candles.candles[0];
        assert_eq!(
            (first.time, first.open, first.volume),
            (1_792_254_913.0, 0.5, None)
        );
        assert_eq!(candles.candles[1].close, 0.5022094884455364);
        assert_eq!(candles.candles[2].low, 0.4052010496528451);
        assert_eq!(candles.fetched_at_ms, Some(1_797_759_237_870.0));

        // A market Ethos does not have: no bars, no error.
        let none = MarketCandles::read(&json!({ "marketId": 99999, "candles": [] })).unwrap();
        assert!(none.candles.is_empty());
        assert!(MarketCandles::read(&json!({ "marketId": 20 })).is_err());
    }

    #[test]
    fn a_person_and_their_score_read_with_what_is_there() {
        let profile = Profile::read(&json!({
            "source": "ethos",
            "sourceUrl": "https://app.ethos.network/profile/x/VitalikButerin",
            "fetchedAt": 1_797_759_237_770_u64, "stale": false, "whufUsd": 0.6455,
            "user": {
                "userkey": "service:x.com:295218901", "profileId": null,
                "displayName": "vitalik.eth", "username": "VitalikButerin",
                "score": 2623.0, "level": "renowned", "humanVerified": true,
                "profileUrl": "https://app.ethos.network/profile/x/VitalikButerin",
                "reviews": { "positive": 1159, "neutral": 15, "negative": "3" },
                "description": null, "status": "INACTIVE", "xpTotal": 204,
            },
            "market": null,
        }))
        .unwrap();
        assert_eq!(profile.person.name, "vitalik.eth");
        assert_eq!(
            profile.person.userkey.as_deref(),
            Some("service:x.com:295218901")
        );
        assert_eq!(
            profile.person.reviews,
            Some(Reviews {
                positive: 1159,
                neutral: 15,
                negative: 0
            })
        );
        assert_eq!(
            profile.page(),
            "https://app.ethos.network/profile/x/VitalikButerin"
        );
        assert!(Profile::read(&json!({ "user": null })).is_err());
        let pageless = Profile::read(&json!({ "user": { "username": "someone" } })).unwrap();
        assert_eq!(pageless.page(), SITE_URL);

        let history = ScoreHistory::read(&json!({
            "source": "ethos",
            "sourceUrl": "https://app.ethos.network/profile/x/VitalikButerin/score",
            "fetchedAt": 1_797_759_237_770_u64, "stale": true,
            "userkey": "service:x.com:295218901", "duration": "1y",
            "score": 2623.0, "level": "renowned",
            "points": [
                [1_765_756_800_000_u64, 2329.0],
                [1_766_361_600_000_u64, 2330.0],
                [1_766_361_600_000_u64, 9.0],
                [1_766_966_400_000_u64, null],
                [1_797_206_400_000_u64, 2623.0],
            ],
        }))
        .unwrap();
        assert_eq!(
            (history.score, history.level.as_deref()),
            (Some(2623.0), Some("renowned"))
        );
        assert_eq!(history.points.len(), 3);
        assert_eq!(history.points[1].score, 2330.0);
        assert!(history.stale);
        // A person with no history yet: no points, no error.
        let new = ScoreHistory::read(&json!({ "score": null, "points": [] })).unwrap();
        assert_eq!((new.score, new.points.len()), (None, 0));
        assert!(ScoreHistory::read(&json!({ "score": 1.0 })).is_err());
    }

    #[test]
    fn a_search_lists_the_people_it_can_ask_for() {
        let people = People::read(&json!({
            "source": "ethos", "sourceUrl": "https://app.ethos.network",
            "fetchedAt": 1_797_759_130_668_u64, "stale": false, "total": 39,
            "users": [
                { "userkey": "profileId:51799", "profileId": 51799, "displayName": "vitalik",
                  "username": "vitalik51010383", "score": 1230.0, "level": "neutral",
                  "humanVerified": false,
                  "profileUrl": "https://app.ethos.network/profile/x/vitalik51010383",
                  "reviews": { "positive": 3, "neutral": 0, "negative": 0 }, "marketId": null },
                { "userkey": null, "displayName": "No key" },
                { "userkey": "profileId:1" },
            ],
        }))
        .unwrap();
        assert_eq!(people.people.len(), 1);
        assert_eq!(people.people[0].score, Some(1230.0));
        assert!(People::read(&json!({ "total": 0 })).is_err());
        assert!(
            People::read(&json!({ "users": [] }))
                .unwrap()
                .people
                .is_empty()
        );
    }
}
