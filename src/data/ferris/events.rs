//! What is dated through Ferris: economic releases and the Fed's meetings,
//! what exchanges and regulators announce, networks' upgrades and votes.
//!
//! - `GET /v1/events` ([`Ferris::events_query`]): every event Ferris knows of
//!   in a stretch of time (14 days back to 120 ahead unless it is asked for
//!   another), from every source it follows. Ferris reads the sources by
//!   itself and answers from what it holds, so a watched request is asked
//!   again every minute ([`REFRESH`]).
//!
//! An event has up to three times: when it happens (`at`, with `until` for one
//! that lasts), when its source said so (`publishedAt`) and when Ferris first
//! had it (`seenAt`). An event of [`Precision::Day`] is on a date, not at a
//! time: its `at` is the start of that date in UTC, and the date is shown as it
//! is on every clock.
//!
//! Nothing forecasts: a release's figures ([`Figure`]) are what was published
//! and what was before. The Fed's next decision has the odds a prediction market
//! trades at ([`Odds`]), which are its traders' word.
//!
//! The reply is read leniently, event by event: one without an id or a title,
//! or of a kind the app does not know (Ferris gains some), is left out, and
//! only a reply without a list of events fails. A page is kept only where it is
//! on a site of the event's source ([`page_of`]): what a press opens is never
//! taken from a reply unchecked.

use std::{rc::Rc, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{Site, encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched request is asked again.
const REFRESH: Duration = Duration::from_secs(60);
/// A day, in milliseconds.
pub const DAY_MS: f64 = 86_400_000.0;

/// What an event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Economic figures being published.
    Release,
    /// The Fed's decisions, minutes and press conferences.
    Fed,
    /// One of the Fed's speaks.
    Speech,
    /// A press release of the Fed's or the SEC's.
    Regulator,
    /// What an exchange announces: maintenance, listings.
    Notice,
    /// An exchange stopped trading, or trades again.
    Status,
    /// A coin can no longer be moved to or from an exchange, or can again.
    Transfer,
    /// A network's upgrade.
    Upgrade,
    /// A vote on a protocol.
    Vote,
    /// A stablecoin's issuer made or destroyed a large amount.
    Stablecoin,
}

impl Kind {
    pub const ALL: [Self; 10] = [
        Self::Release,
        Self::Fed,
        Self::Speech,
        Self::Regulator,
        Self::Notice,
        Self::Status,
        Self::Transfer,
        Self::Upgrade,
        Self::Vote,
        Self::Stablecoin,
    ];

    /// What Ferris calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Fed => "fed",
            Self::Speech => "speech",
            Self::Regulator => "regulator",
            Self::Notice => "notice",
            Self::Status => "status",
            Self::Transfer => "transfer",
            Self::Upgrade => "upgrade",
            Self::Vote => "vote",
            Self::Stablecoin => "stablecoin",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

/// How much an event matters, by Ferris's table of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Importance {
    #[default]
    Low,
    Medium,
    High,
}

impl Importance {
    /// What Ferris calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// How exactly an event's time is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    Minute,
    /// The date alone.
    Day,
}

/// What a release says of one figure.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    /// `CPI, month on month`.
    pub name: String,
    /// What it counts (`percent`, `thousand`).
    pub unit: String,
    /// What was published; `None` before it is, and where nothing was.
    pub actual: Option<f64>,
    /// The one before it.
    pub previous: Option<f64>,
    /// The one before was changed since it was published.
    pub revised: bool,
}

impl Figure {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            name: string(value, "name")?,
            unit: string(value, "unit").unwrap_or_default(),
            actual: number(value, "actual"),
            previous: number(value, "previous"),
            revised: flag(value, "revised"),
        })
    }
}

/// What a prediction market says the Fed will do, each way a share of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Odds {
    pub increase: f64,
    pub hold: f64,
    pub decrease: f64,
    /// Whose market it is.
    pub source: String,
}

impl Odds {
    /// The odds in `value`; `None` unless all three are shares.
    fn read(value: &Value) -> Option<Self> {
        let share = |name: &str| number(value, name).filter(|share| (0.0..=1.0).contains(share));
        Some(Self {
            increase: share("increase")?,
            hold: share("hold")?,
            decrease: share("decrease")?,
            source: string(value, "source")?,
        })
    }
}

/// Something dated.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// The same for as long as Ferris knows the event, whatever changes of it.
    pub id: String,
    /// The id of its [`Source`].
    pub source: String,
    pub kind: Kind,
    /// What it is about, by Ferris's word for it (`cpi`, `delisting`).
    pub topic: Option<String>,
    pub importance: Importance,
    pub title: String,
    pub detail: Option<String>,
    /// When it happens; `None` for a notice that states no time.
    pub at: Option<f64>,
    /// When it ends, for one that lasts.
    pub until: Option<f64>,
    pub precision: Precision,
    /// Its date may still move.
    pub tentative: bool,
    /// When its source published it.
    pub published_at: Option<f64>,
    /// When Ferris first had it; `None` for what the source already held when
    /// Ferris first read it, which is never new.
    pub seen_at: Option<f64>,
    /// The exchange it is about, by Ferris's id.
    pub exchange: Option<String>,
    /// The coins it names; empty when it names none.
    pub assets: Vec<String>,
    /// Its page, on a site of its source.
    pub page: Option<String>,
    pub figures: Vec<Figure>,
    /// Of the Fed's next decision, while its market has a price.
    pub odds: Option<Odds>,
}

impl Event {
    fn read(value: &Value) -> Option<Self> {
        let source = string(value, "source").unwrap_or_default();
        let list = |name: &str| value.get(name).and_then(Value::as_array).into_iter();
        Some(Self {
            id: string(value, "id")?,
            kind: Kind::from_id(value.get("kind")?.as_str()?)?,
            topic: string(value, "topic"),
            importance: match value.get("importance").and_then(Value::as_str) {
                Some("high") => Importance::High,
                Some("medium") => Importance::Medium,
                _ => Importance::Low,
            },
            title: string(value, "title")?,
            detail: string(value, "detail"),
            at: number(value, "at"),
            until: number(value, "until"),
            precision: match value.get("precision").and_then(Value::as_str) {
                Some("day") => Precision::Day,
                _ => Precision::Minute,
            },
            tentative: flag(value, "tentative"),
            published_at: number(value, "publishedAt"),
            seen_at: number(value, "seenAt"),
            exchange: string(value, "exchange"),
            assets: list("assets")
                .flatten()
                .filter_map(|asset| Some(asset.as_str()?.to_owned()))
                .collect(),
            page: string(value, "url").filter(|page| page_of(&source, page)),
            figures: list("values").flatten().filter_map(Figure::read).collect(),
            odds: value.get("odds").and_then(Odds::read),
            source,
        })
    }

    /// When it is over: when it ends, or the end of its date for one known by
    /// the date alone, or as it happens.
    pub fn over_at(&self) -> Option<f64> {
        let at = self.at?;
        let last = match self.precision {
            Precision::Day => at + DAY_MS,
            Precision::Minute => at,
        };
        Some(self.until.map_or(last, |until| until.max(last)))
    }
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// The sites of the sources Ferris reads, by the source's id. A source may
/// have several.
const SITES: &[(&str, &str)] = &[
    ("bls", "https://www.bls.gov/"),
    ("bea", "https://www.bea.gov/"),
    ("federal-reserve", "https://www.federalreserve.gov/"),
    ("sec", "https://www.sec.gov/"),
    ("lighter", "https://lighter.xyz"),
    ("lighter", "https://status.lighter.xyz"),
    ("bybit", "https://announcements.bybit.com"),
    ("bybit", "https://www.bybit.com/"),
    ("kucoin", "https://www.kucoin.com/"),
    ("binance", "https://www.binance.com/"),
    ("bitfinex", "https://www.bitfinex.com/"),
    ("bitfinex", "https://status.bitfinex.com"),
    ("hyperliquid", "https://hyperliquid.statuspage.io"),
    ("hyperliquid", "https://app.hyperliquid.xyz/"),
    ("txflow", "https://txflow.statuspage.io"),
    ("variational", "https://status.variational.io"),
    ("apex", "https://apexomni.statuspage.io"),
    ("forkcast", "https://forkcast.org"),
    ("snapshot", "https://snapshot.org/"),
    ("snapshot", "https://snapshot.box/"),
    ("etherscan", "https://etherscan.io/"),
];

/// Whether `page` is one of a site of `source`. A source the app has no site
/// for may name a page of any it knows.
fn page_of(source: &str, page: &str) -> bool {
    let known = SITES.iter().any(|(id, _)| *id == source);
    let mut sites = SITES.iter().filter(|(id, _)| !known || *id == source);
    sites.any(|&(_, within)| {
        let site = Site {
            within,
            home: within,
        };
        site.page(page).is_some()
    })
}

/// Where Ferris has events from.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub fetched_at: Option<f64>,
    /// It did not answer: its events are the last Ferris had.
    pub stale: bool,
    /// The last date its schedule reaches; `None` for one without a schedule.
    pub covers_until: Option<f64>,
}

impl Source {
    fn read(value: &Value) -> Option<Self> {
        let id = string(value, "id")?;
        Some(Self {
            name: string(value, "name").unwrap_or_else(|| id.clone()),
            id,
            fetched_at: number(value, "fetchedAt"),
            stale: stale(value),
            covers_until: number(value, "coversUntil"),
        })
    }
}

/// The events of a stretch of time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Events {
    pub sources: Vec<Source>,
    /// In order of their time, the earliest first.
    pub events: Vec<Rc<Event>>,
    /// Ferris knows of more in the stretch than it sent: these are the
    /// nearest to now.
    pub cut: bool,
}

impl Events {
    /// The events in `reply`; an error when it has no list of them.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let listed = reply.get("events").and_then(Value::as_array);
        let listed = listed.ok_or_else(|| ApiError::invalid_response("the reply has no events"))?;
        let sources = reply.get("sources").and_then(Value::as_array);
        Ok(Self {
            sources: sources
                .into_iter()
                .flatten()
                .filter_map(Source::read)
                .collect(),
            cut: number(reply, "total").is_some_and(|total| total > listed.len() as f64),
            events: listed.iter().filter_map(Event::read).map(Rc::new).collect(),
        })
    }

    /// The source with the id `id`.
    pub fn source(&self, id: &str) -> Option<&Source> {
        self.sources.iter().find(|source| source.id == id)
    }
}

/// Which events are asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventsAsked {
    /// From when to when (Unix milliseconds, at most five years apart);
    /// `None` for Ferris's own stretch around now.
    pub span: Option<(f64, f64)>,
    /// The kinds wanted; empty is every kind.
    pub kinds: Vec<Kind>,
    /// The least that matters.
    pub least: Importance,
    /// The catalog id of the market whose coin's events are wanted, with
    /// those that name no coin; `None` for every coin's.
    pub market_id: Option<String>,
}

impl EventsAsked {
    fn path(&self) -> String {
        let mut asks = Vec::new();
        if let Some((from, to)) = self.span {
            asks.push(format!("from={from:.0}&to={to:.0}"));
        }
        if !self.kinds.is_empty() {
            let kinds: Vec<&str> = self.kinds.iter().map(|kind| kind.id()).collect();
            asks.push(format!("kinds={}", kinds.join(",")));
        }
        if self.least > Importance::Low {
            asks.push(format!("importance={}", self.least.id()));
        }
        if let Some(market_id) = &self.market_id {
            asks.push(format!("marketId={}", encoded(market_id)));
        }
        let start = if asks.is_empty() { "" } else { "?" };
        format!("/v1/events{start}{}", asks.join("&"))
    }
}

impl Ferris {
    /// The events `asked` names: one request shared by everything that asks
    /// for the same, and asked again every [`REFRESH`] while watched.
    pub fn events_query(&self, asked: &EventsAsked) -> QuerySpec<Events> {
        let path = asked.path();
        self.get_query(format!("ferris:{path}"), Ok(path), Events::read)
            .refresh_every(REFRESH)
            .keep_equal()
            .subject(Subject {
                exchange: String::new(),
                name: "Events".to_owned(),
                detail: "Economic dates, exchanges' notices, upgrades and votes".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn events_are_read_one_by_one_and_open_only_their_sources_pages() {
        let event = |id: &str, kind: &str, source: &str, url: &str| {
            json!({
                "id": id, "kind": kind, "source": source, "url": url, "title": id,
                "importance": "high", "at": 1_799_847_000_000_u64, "precision": "minute",
                "values": [{ "name": "CPI", "unit": "percent", "actual": null, "previous": -0.08 },
                    { "unit": "percent" }],
            })
        };
        let reply = json!({
            "total": 9,
            "sources": [{ "id": "bls", "name": "BLS", "stale": true, "coversUntil": 5 }, {}],
            "events": [
                event("a", "release", "bls", "https://www.bls.gov/news.release/cpi.nr0.htm"),
                event("b", "release", "bls", "https://www.bls.gov.evil.example/cpi"),
                event("c", "notice", "lighter", "https://www.bls.gov/news.release/cpi.nr0.htm"),
                event("d", "notice", "lighter", "https://lighter.xyz"),
                event("e", "vote", "new source", "https://snapshot.org/#/aave"),
                event("f", "vote", "new source", "javascript:alert(1)"),
                event("g", "eclipse", "bls", "https://www.bls.gov/"),
                { "id": "h", "kind": "vote" },
            ],
        });
        let events = Events::read(&reply).unwrap();
        let opens: Vec<(&str, bool)> = events
            .events
            .iter()
            .map(|event| (event.id.as_str(), event.page.is_some()))
            .collect();
        assert_eq!(
            opens,
            [
                ("a", true),
                ("b", false),
                ("c", false),
                ("d", true),
                ("e", true),
                ("f", false)
            ]
        );
        let first = &events.events[0];
        assert_eq!(first.importance, Importance::High);
        // What was not published is nothing, not zero.
        assert_eq!(first.figures.len(), 1);
        assert_eq!(
            (first.figures[0].actual, first.figures[0].previous),
            (None, Some(-0.08))
        );
        assert!(events.cut && events.sources.len() == 1);
        assert!(events.source("bls").unwrap().stale);
        assert!(Events::read(&json!({ "error": "no" })).is_err());
    }

    #[test]
    fn an_event_lasts_until_it_ends_or_its_day_does() {
        let event = |more: Value| {
            let mut event = json!({ "id": "a", "kind": "vote", "title": "a", "at": DAY_MS });
            let members = event.as_object_mut().unwrap();
            members.extend(more.as_object().unwrap().clone());
            Event::read(&event).unwrap().over_at()
        };
        assert_eq!(event(json!({})), Some(DAY_MS));
        assert_eq!(event(json!({ "until": 3.0 * DAY_MS })), Some(3.0 * DAY_MS));
        assert_eq!(event(json!({ "precision": "day" })), Some(2.0 * DAY_MS));
        assert_eq!(event(json!({ "at": null })), None);
    }

    #[test]
    fn only_what_is_asked_for_beyond_the_usual_is_in_the_path() {
        assert_eq!(EventsAsked::default().path(), "/v1/events");
        let asked = EventsAsked {
            span: Some((1.0, 2.0)),
            kinds: vec![Kind::Release, Kind::Fed],
            least: Importance::Medium,
            market_id: Some("[\"bybit\"]".to_owned()),
        };
        assert_eq!(
            asked.path(),
            "/v1/events?from=1&to=2&kinds=release,fed&importance=medium&marketId=%5B%22bybit%22%5D"
        );
    }
}
