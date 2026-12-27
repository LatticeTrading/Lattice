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
//! - `GET /v1/ethos/markets/{id}/trades?limit=&cursor=`
//!   ([`Ferris::ethos_trades_query`]): what was bought and sold in a
//!   market, newest first, a [`Page`] at a time. `nextCursor` is the last
//!   trade's number: a page's trades are the same ever after.
//! - `GET /v1/ethos/markets/{id}/holders?limit=&cursor=`
//!   ([`Ferris::ethos_holders_query`]): who holds shares of either side,
//!   the most shares first whichever the side, a [`Page`] at a time.
//!   `nextCursor` is how many come before the next page. The shares a
//!   market holds itself (100 of each side on 2026-12-27) are in the
//!   sides' supplies and not in this list.
//! - `GET /v1/ethos/users/{userkey}` ([`Ferris::ethos_user_query`]): one
//!   person. A userkey is `profileId:21086`, `address:0x…`, `x:handle` or
//!   `service:x.com:295218901`; one nobody has is `404 NOT_FOUND`
//!   ([`NOT_FOUND`]), which is also how Ferris passes on Ethos's own `404`.
//! - `GET /v1/ethos/users/{userkey}/score-history?duration=`
//!   ([`Ferris::ethos_score_query`]): the person's score over the last
//!   month, quarter, year or all of it, points of `[time, score]` a day or
//!   a week apart.
//! - `GET /v1/ethos/tokens/{symbol}?marketId=` ([`Ferris::watch_ethos_token`]):
//!   the accounts of the project behind a coin and of its founders, as
//!   Ferris's own table has them, the project's first; a person is `null`
//!   while Ethos does not answer for them. The market's catalog id wins over
//!   the symbol, so a stock never finds the people of a coin of its ticker.
//!   A coin the table does not have is `404 TOKEN_NOT_MAPPED`
//!   ([`NOT_MAPPED`]); an older Ferris answers any `404`.
//! - `GET /v1/ethos/users?search=&limit=` ([`Ferris::ethos_people_query`]):
//!   the people a text of two characters or more finds.
//!
//! Every reply carries `source`, `sourceUrl`, `fetchedAt` and `stale`
//! (`true` while Ferris serves its last good copy because Ethos did not
//! answer). A view of this data credits Ethos and opens the reply's page,
//! or the person's ([`Person::profile_url`]) where it is about one.
//!
//! Ethos's anonymous rate limit is strict and shared by everyone using a
//! Ferris, which keeps trades for 15 seconds, markets and holders for 30,
//! hourly and longer bars for a minute, people for five and score histories
//! for ten. A watched request is asked again no sooner than that
//! ([`MARKETS_REFRESH`], [`CANDLES_REFRESH`], [`TRADES_REFRESH`],
//! [`HOLDERS_REFRESH`], [`PEOPLE_REFRESH`]).
//!
//! Ferris's query readers refuse a parameter they do not know, so a
//! request names only the ones above. Replies are read leniently, member
//! by member: a figure of the wrong type is no figure, a row without what
//! identifies it is left out, and only a reply without its list fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Candle, Credit, Ferris,
    reply::{Site, encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject, Watch};

/// How often the watched markets are asked again.
pub const MARKETS_REFRESH: Duration = Duration::from_secs(60);
/// How often a watched market's bars are asked again.
pub const CANDLES_REFRESH: Duration = Duration::from_secs(60);
/// How often a market's latest trades and its holders are asked again while
/// watched.
pub const TRADES_REFRESH: Duration = Duration::from_secs(30);
pub const HOLDERS_REFRESH: Duration = Duration::from_secs(60);
/// How often a page of older trades is asked again. They do not change, so
/// it is seldom; one that failed is asked again every [`TRADES_REFRESH`].
const OLDER_REFRESH: Duration = Duration::from_secs(60 * 60);
/// How often a watched person and their score's history are asked again,
/// and how long a search's answer is served without asking.
pub const PEOPLE_REFRESH: Duration = Duration::from_secs(10 * 60);
/// Ethos's site: where a view sends its reader when a reply names no page
/// of its own, and what every page a press opens must be under.
pub const SITE_URL: &str = "https://app.ethos.network";
/// The site the data is credited to.
const SITE: Site = Site {
    within: SITE_URL,
    home: SITE_URL,
};
/// The code Ferris answers `404` with: for a userkey nobody has, and for
/// Ethos's own `404`, which it passes on (a markets list, a market's bars
/// or a score's history Ethos lost). Only a request about a person reads
/// it as nobody being there; anywhere else it is a failure.
pub const NOT_FOUND: &str = "NOT_FOUND";
/// The code Ferris answers `404` with for a coin it knows no account of.
pub const NOT_MAPPED: &str = "TOKEN_NOT_MAPPED";
/// The most markets Ferris sends in one reply, which is what is asked for.
const MARKETS_LIMIT: u32 = 1000;
/// How many trades or holders a page holds.
const PAGE_LIMIT: u32 = 50;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
                .and_then(|page| SITE.page(page))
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

    /// Whether Ethos says that nobody reviewed them: their score is then the
    /// one it starts everybody at, more or less, and its level says nothing.
    pub fn is_unreviewed(&self) -> bool {
        self.reviews
            .is_some_and(|reviews| reviews.positive + reviews.neutral + reviews.negative == 0)
    }

    /// Whether `text` (lower case) is in their name or their handle.
    pub fn matches(&self, text: &str) -> bool {
        let within = |told: &str| told.to_lowercase().contains(text);
        within(&self.name) || self.username.as_deref().is_some_and(within)
    }
}

/// One reputation market. Amounts are in WHUF.
#[derive(Clone, Debug, PartialEq)]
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
    /// How many shares of each side there are, the market's own among
    /// them.
    pub trust_supply: Option<f64>,
    pub distrust_supply: Option<f64>,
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
            trust_supply: number(value, "trustSupply"),
            distrust_supply: number(value, "distrustSupply"),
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

    /// What a share of `side` costs.
    pub fn price(&self, side: Side) -> Option<f64> {
        match side {
            Side::Trust => self.trust_price,
            Side::Distrust => self.distrust_price,
        }
    }

    /// How many shares of `side` there are.
    pub fn supply(&self, side: Side) -> Option<f64> {
        match side {
            Side::Trust => self.trust_supply,
            Side::Distrust => self.distrust_supply,
        }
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
    pub credit: Credit,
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
            credit: Credit::read(reply, &SITE),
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

    /// Whether its bars are a day or longer: a time of day says nothing
    /// of one.
    pub fn is_daily(self) -> bool {
        matches!(self, Self::Day | Self::Week)
    }
}

/// Which of a market's two sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// The side `value` names as its `side`.
    fn read(value: &Value) -> Option<Self> {
        let named = value.get("side")?.as_str()?;
        Self::ALL.into_iter().find(|side| side.id() == named)
    }
}

/// A page of a market's trades or holders.
#[derive(Clone, Debug, PartialEq)]
pub struct Page<R> {
    /// In the reply's order.
    pub rows: Vec<R>,
    /// What asks for the page after it; `None` on the last.
    pub next: Option<u64>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
}

impl<R> Page<R> {
    /// The page in `reply`, whose list `name` holds what `row` reads; an
    /// error when it holds none.
    fn read(
        reply: &Value,
        name: &str,
        row: impl Fn(&Value) -> Option<R>,
    ) -> Result<Self, ApiError> {
        let rows = reply
            .get(name)
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response(format!("the reply lists no {name}")))?;
        Ok(Self {
            rows: rows.iter().filter_map(row).collect(),
            next: reply.get("nextCursor").and_then(Value::as_u64),
            stale: stale(reply),
        })
    }
}

/// Shares of one side of a market bought or sold.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade {
    /// Its number, higher the later it was.
    pub id: u64,
    /// In Unix milliseconds.
    pub time_ms: Option<f64>,
    /// Who traded, as Ethos knows them; `None` for a wallet of nobody it
    /// does.
    pub trader: Option<Person>,
    pub address: Option<String>,
    /// Whether the shares were bought; sold otherwise.
    pub bought: Option<bool>,
    pub side: Option<Side>,
    /// What was paid for the shares, or got for them, in WHUF.
    pub amount: Option<f64>,
    /// What each of them went for.
    pub price: Option<f64>,
}

impl Trade {
    /// The trade in `value`; `None` without its number.
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_u64()?,
            time_ms: number(value, "timestamp"),
            trader: value.get("trader").and_then(Person::read),
            address: string(value, "traderAddress"),
            bought: match value.get("type").and_then(Value::as_str) {
                Some("buy") => Some(true),
                Some("sell") => Some(false),
                _ => None,
            },
            side: Side::read(value),
            amount: number(value, "amount"),
            price: number(value, "price"),
        })
    }

    /// The page of trades in `reply`.
    pub fn page(reply: &Value) -> Result<Page<Self>, ApiError> {
        Page::read(reply, "trades", Self::read)
    }
}

/// Who holds shares of one side of a market.
#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    /// Their wallet, which holds one side or both, each a holder.
    pub address: String,
    /// Who they are, as Ethos knows them.
    pub person: Option<Person>,
    pub side: Option<Side>,
    pub shares: Option<f64>,
}

impl Holder {
    /// The holder in `value`; `None` without their wallet.
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            address: string(value, "traderAddress")?,
            person: value.get("trader").and_then(Person::read),
            side: Side::read(value),
            shares: number(value, "shares"),
        })
    }

    /// The page of holders in `reply`.
    pub fn page(reply: &Value) -> Result<Page<Self>, ApiError> {
        Page::read(reply, "holders", Self::read)
    }
}

/// One side's price in a market over time.
#[derive(Clone, Debug, PartialEq)]
pub struct MarketCandles {
    /// The bars, oldest first, each later than the last, in WHUF. None
    /// carries a volume.
    pub candles: Vec<Candle>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
}

impl MarketCandles {
    /// The bars in `reply`; an error when it holds no list of them.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("candles")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no candles"))?;
        let mut candles: Vec<Candle> = rows.iter().filter_map(Candle::from_value).collect();
        // Oldest first, as the plot reads a series, whatever the reply's
        // order; of two bars at one time the first sent stays.
        candles.sort_by(|a, b| a.time.total_cmp(&b.time));
        candles.dedup_by(|later, earlier| later.time == earlier.time);
        Ok(Self {
            candles,
            stale: stale(reply),
        })
    }
}

/// One person, asked for by their userkey.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub person: Person,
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
            stale: stale(reply),
            source_url: SITE.source_url(reply),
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

/// What an account is to a coin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// The project's own.
    #[default]
    Project,
    Founder,
}

impl Role {
    pub const ALL: [Self; 2] = [Self::Project, Self::Founder];

    /// What the route (and a saved setting) calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Founder => "founder",
        }
    }
}

/// An account of a coin.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenAccount {
    pub role: Role,
    /// The role in words (`Co-founder`).
    pub role_name: Option<String>,
    /// Who it is; `None` while Ethos does not answer for them.
    pub person: Option<Person>,
}

/// The accounts of a coin, the project's first.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenAccounts {
    pub accounts: Vec<TokenAccount>,
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
}

impl TokenAccounts {
    /// The accounts in `reply`; an error when it holds no list. One of a
    /// role unknown here is left out.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("accounts")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no accounts"))?;
        let account = |row: &Value| {
            let role = row.get("role")?.as_str()?;
            Some(TokenAccount {
                role: Role::ALL.into_iter().find(|known| known.id() == role)?,
                role_name: string(row, "roleName"),
                person: row
                    .get("user")
                    .and_then(Person::read)
                    .filter(|person| person.userkey.is_some()),
            })
        };
        Ok(Self {
            accounts: rows.iter().filter_map(account).collect(),
            stale: stale(reply),
        })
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
    /// Ferris is serving its last good copy: Ethos did not answer.
    pub stale: bool,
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
            stale: stale(reply),
        })
    }
}

/// The people a search found.
#[derive(Clone, Debug, PartialEq)]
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

/// The path of a page of `list` (`trades`, `holders`) of the market numbered
/// `market`: the first, or the one `cursor` ([`Page::next`]) names.
fn page_path(market: u64, list: &str, cursor: Option<u64>) -> String {
    let path = format!("/v1/ethos/markets/{market}/{list}?limit={PAGE_LIMIT}");
    match cursor {
        Some(cursor) => format!("{path}&cursor={cursor}"),
        None => path,
    }
}

/// The path of `rest` (from `/`, or nothing) under the person `userkey`
/// names; an error for no userkey.
fn user_path(userkey: &str, rest: &str) -> Result<String, ApiError> {
    if userkey.is_empty() {
        return Err(ApiError::invalid_request("no user to ask Ethos for"));
    }
    Ok(format!("/v1/ethos/users/{}{rest}", encoded(userkey)))
}

/// The path of the accounts of the coin `symbol`, for the market its catalog
/// calls `market_id`.
fn token_path(symbol: &str, market_id: &str) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("marketId", market_id);
    format!("/v1/ethos/tokens/{}?{}", encoded(symbol), query.finish())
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
        let path = markets_path();
        self.get_query(format!("ferris:ethos:{path}"), Ok(path), Markets::read)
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
        let path = candles_path(market, interval, side);
        let key = format!("ferris:ethos:{path}");
        self.get_query(key, Ok(path), MarketCandles::read)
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

    /// A page of the trades in the market numbered `market`: the latest,
    /// asked again every [`TRADES_REFRESH`] while watched, or the older ones
    /// `cursor` names.
    pub fn ethos_trades_query(&self, market: u64, cursor: Option<u64>) -> QuerySpec<Page<Trade>> {
        let path = page_path(market, "trades", cursor);
        self.get_query(format!("ferris:ethos:{path}"), Ok(path), Trade::page)
            .refresh_every(match cursor {
                None => TRADES_REFRESH,
                Some(_) => OLDER_REFRESH,
            })
            .retry_within(TRADES_REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: format!("Ethos market {market}"),
                detail: match cursor {
                    None => "Trades".to_owned(),
                    Some(_) => "Older trades".to_owned(),
                },
            })
    }

    /// Watches a page of the trades in the market numbered `market`.
    pub fn watch_ethos_trades(&self, market: u64, cursor: Option<u64>) -> Watch<Page<Trade>> {
        self.queries.watch(self.ethos_trades_query(market, cursor))
    }

    /// A page of the holders of the market numbered `market`: the largest,
    /// or the ones after `cursor` of them. Asked again every
    /// [`HOLDERS_REFRESH`] while watched.
    pub fn ethos_holders_query(&self, market: u64, cursor: Option<u64>) -> QuerySpec<Page<Holder>> {
        let path = page_path(market, "holders", cursor);
        self.get_query(format!("ferris:ethos:{path}"), Ok(path), Holder::page)
            .refresh_every(HOLDERS_REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: format!("Ethos market {market}"),
                detail: match cursor {
                    None => "Holders".to_owned(),
                    Some(cursor) => format!("Holders after {cursor}"),
                },
            })
    }

    /// Watches a page of the holders of the market numbered `market`.
    pub fn watch_ethos_holders(&self, market: u64, cursor: Option<u64>) -> Watch<Page<Holder>> {
        self.queries.watch(self.ethos_holders_query(market, cursor))
    }

    /// The person `userkey` names: shared by everything showing them, and
    /// asked again every [`PEOPLE_REFRESH`] while watched.
    pub fn ethos_user_query(&self, userkey: &str) -> QuerySpec<Profile> {
        let userkey = normalized(userkey);
        let path = user_path(&userkey, "");
        self.get_query(format!("ferris:ethos:user:{userkey}"), path, Profile::read)
            .refresh_every(PEOPLE_REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: format!("Ethos {userkey}"),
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
        let userkey = normalized(userkey);
        let path = user_path(&userkey, &format!("/score-history?duration={}", span.id()));
        let key = format!("ferris:ethos:score:{userkey}:{}", span.id());
        self.get_query(key, path, ScoreHistory::read)
            .refresh_every(PEOPLE_REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: format!("Ethos {userkey}"),
                detail: format!("Score history · {}", span.id()),
            })
    }

    /// Watches the score of the person `userkey` names over `span`.
    pub fn watch_ethos_score(&self, userkey: &str, span: Span) -> Watch<ScoreHistory> {
        self.queries.watch(self.ethos_score_query(userkey, span))
    }

    /// Watches the accounts of the coin `symbol`, for the market its catalog
    /// calls `market_id`: shared by everything asking the same, and asked
    /// again every [`PEOPLE_REFRESH`].
    pub fn watch_ethos_token(&self, symbol: &str, market_id: &str) -> Watch<TokenAccounts> {
        let path = token_path(symbol, market_id);
        let query = self
            .get_query(
                format!("ferris:ethos:{path}"),
                Ok(path),
                TokenAccounts::read,
            )
            .refresh_every(PEOPLE_REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: format!("Ethos {symbol}"),
                detail: "The project's and its founders' accounts".to_owned(),
            });
        self.queries.watch(query)
    }

    /// The people `text` finds: one request per text, whose answer is
    /// served for [`PEOPLE_REFRESH`] without asking again. Ferris refuses a
    /// text shorter than [`SEARCH_MIN`] characters; ask for none.
    pub fn ethos_people_query(&self, text: &str) -> QuerySpec<People> {
        let text = text.trim();
        let path = people_path(text);
        self.get_query(format!("ferris:ethos:{path}"), Ok(path), People::read)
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
        assert!(markets.credit.stale);
        assert_eq!(markets.whuf_usd, Some(0.646));
        assert_eq!((markets.backing, markets.volume_24h), (Some(4512.33), None));
        assert_eq!(
            markets.credit.source_url,
            "https://app.ethos.network/markets"
        );

        let first = markets.market(20).unwrap();
        assert_eq!(first.name(), "Brandon S");
        assert_eq!(first.score(), Some(1406.0));
        assert_eq!(first.change_24h, Some(-14.836170159889262));
        assert_eq!(first.supply(Side::Trust), Some(114.61337069326234));
        assert_eq!(first.supply(Side::Distrust), Some(158.58937039358887));
        assert_eq!(first.price(Side::Distrust), Some(0.5855008419850026));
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
        assert_eq!((empty.whuf_usd, empty.credit.stale), (None, false));
        assert_eq!(empty.credit.source_url, SITE_URL);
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
        // A second bar at one time, or one without a price, is left out;
        // times are whole seconds.
        assert_eq!(candles.candles.len(), 3);
        let first = candles.candles[0];
        assert_eq!(
            (first.time, first.open, first.volume),
            (1_792_254_913.0, 0.5, None)
        );
        assert_eq!(candles.candles[1].close, 0.5022094884455364);
        assert_eq!(candles.candles[2].low, 0.4052010496528451);

        // Whatever order the reply sends them in, the bars read oldest
        // first, and of two at one time the first sent stays.
        for rows in [
            json!([
                [3_000, 3.0, 3.0, 3.0, 3.0, null],
                [2_000, 2.0, 2.0, 2.0, 2.0, null],
                [1_000, 1.0, 1.0, 1.0, 1.0, null]
            ]),
            json!([
                [2_000, 2.0, 2.0, 2.0, 2.0, null],
                [3_000, 3.0, 3.0, 3.0, 3.0, null],
                [1_000, 1.0, 1.0, 1.0, 1.0, null],
                [2_000, 9.0, 9.0, 9.0, 9.0, null]
            ]),
        ] {
            let read = MarketCandles::read(&json!({ "candles": rows })).unwrap();
            let bars: Vec<(f64, f64)> = read
                .candles
                .iter()
                .map(|bar| (bar.time, bar.close))
                .collect();
            assert_eq!(bars, [(1_000.0, 1.0), (2_000.0, 2.0), (3_000.0, 3.0)]);
        }

        // A market Ethos does not have: no bars, no error.
        let none = MarketCandles::read(&json!({ "marketId": 99999, "candles": [] })).unwrap();
        assert!(none.candles.is_empty());
        assert!(MarketCandles::read(&json!({ "marketId": 20 })).is_err());
    }

    #[test]
    fn trades_and_holders_read_a_page_at_a_time() {
        assert_eq!(
            page_path(14, "trades", None),
            "/v1/ethos/markets/14/trades?limit=50"
        );
        assert_eq!(
            page_path(14, "holders", Some(50)),
            "/v1/ethos/markets/14/holders?limit=50&cursor=50"
        );

        // As the live routes sent them on 2026-12-27.
        let trades = Trade::page(&json!({
            "source": "ethos", "sourceUrl": "https://app.ethos.network/markets",
            "fetchedAt": 1_798_354_191_741_u64, "stale": false, "unit": "WHUF",
            "nextCursor": 1403,
            "trades": [
                { "id": 1404, "timestamp": 1_798_304_047_000_u64, "type": "sell",
                  "side": "distrust", "amount": 0.382303112918352, "shares": 2.89,
                  "price": 0.1322848141585993,
                  "traderAddress": "0x57C164D48816ac32b34167f2C9B3E2C296475669",
                  "trader": { "userkey": "profileId:16483", "displayName": "lambe",
                      "username": "lambezii", "score": 1419.0, "level": "known",
                      "profileUrl": "https://app.ethos.network/profile/x/lambezii" } },
                { "id": 1403, "timestamp": null, "type": "gift", "side": null,
                  "amount": "3", "price": null, "trader": null },
                { "type": "buy" },
            ],
        }))
        .unwrap();
        assert_eq!((trades.rows.len(), trades.next), (2, Some(1403)));
        let first = &trades.rows[0];
        assert_eq!(
            (first.id, first.time_ms, first.bought, first.side),
            (
                1404,
                Some(1_798_304_047_000.0),
                Some(false),
                Some(Side::Distrust)
            )
        );
        assert_eq!(
            (first.amount, first.price),
            (Some(0.382303112918352), Some(0.1322848141585993))
        );
        assert_eq!(first.trader.as_ref().unwrap().name, "lambe");
        // What a trade does not say is not made up.
        let bare = &trades.rows[1];
        assert_eq!(
            (bare.time_ms, bare.bought, bare.side, bare.amount),
            (None, None, None, None)
        );

        let holders = Holder::page(&json!({
            "stale": true, "nextCursor": null,
            "holders": [
                { "traderAddress": "0xC333C761F32422684aa70Bf382a8EC2030743e95",
                  "trader": null, "side": "trust", "shares": 433.2069303534222,
                  "firstTradeAt": 1_792_095_263_000_u64 },
                { "side": "trust", "shares": 1.0 },
            ],
        }))
        .unwrap();
        assert_eq!((holders.rows.len(), holders.next), (1, None));
        assert!(holders.stale);
        assert_eq!(holders.rows[0].side, Some(Side::Trust));
        assert_eq!(holders.rows[0].shares, Some(433.2069303534222));
        assert!(Trade::page(&json!({ "holders": [] })).is_err());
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
    fn a_coins_accounts_read_with_their_roles() {
        assert_eq!(
            token_path("HYPE", "[\"bybit\",\"HYPEUSDT\"]"),
            "/v1/ethos/tokens/HYPE?marketId=%5B%22bybit%22%2C%22HYPEUSDT%22%5D"
        );
        let coin = TokenAccounts::read(&json!({
            "source": "ethos", "sourceUrl": "https://app.ethos.network", "stale": false,
            "symbol": "HYPE", "geckoId": "hyperliquid",
            "accounts": [
                { "role": "project", "roleName": null, "marketId": 31, "user": null },
                { "role": "founder", "roleName": "Co-founder", "checkedOn": "2026-12-27",
                  "marketId": 13,
                  "user": { "userkey": "service:x.com:1622260212798291972",
                      "displayName": "jeff", "username": "chameleon_jeff", "score": 1997,
                      "level": "reputable", "profileUrl": null,
                      "reviews": { "positive": 109, "neutral": 1, "negative": 0 } } },
                { "role": "mascot", "user": { "userkey": "x:cat", "displayName": "cat" } },
            ],
        }))
        .unwrap();
        assert_eq!(coin.accounts.len(), 2);
        assert_eq!(
            (coin.accounts[0].role, &coin.accounts[0].person),
            (Role::Project, &None)
        );
        let founder = &coin.accounts[1];
        assert_eq!(
            (founder.role, founder.role_name.as_deref()),
            (Role::Founder, Some("Co-founder"))
        );
        let person = founder.person.as_ref().unwrap();
        assert_eq!(person.score, Some(1997.0));
        assert!(!person.is_unreviewed());
        assert!(TokenAccounts::read(&json!({ "symbol": "HYPE" })).is_err());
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
