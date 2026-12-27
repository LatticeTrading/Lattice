//! Series: published figures over time (a protocol's revenue, stablecoins in
//! circulation, Treasury yields) that Ferris collects from many sources under
//! one catalog, each named by an id (`asset.hype.revenue`,
//! `stablecoins.supply`).
//!
//! - `GET /v1/series` ([`Ferris::series_catalog_query`]): what there is, all
//!   of it or what a search finds, the ones of one market's coin first.
//! - `GET /v1/series/{id}` ([`Ferris::series_query`]): one series' whole
//!   past, with what its latest value is made of.
//! - `GET /v1/series/latest` ([`Ferris::series_latest_query`]): the newest
//!   values of several at once, and what they were some days before.
//!
//! Each is shared by everything asking the same and asked again every
//! [`REFRESH`] while watched, a premium that moves with the market every
//! [`LIVE_REFRESH`].
//!
//! A series bound to a coin has a pattern (`asset.*.revenue`), which with
//! another coin in it names that coin's ([`of_asset`]). Which coin a market
//! belongs to is Ferris's to say ([`SeriesCatalog::asset`]): nine tickers are
//! both a coin and a stock.
//!
//! Replies are read leniently: a figure of the wrong type is no figure, a
//! point without a time or a value is left out. A server without these routes
//! answers with a bare 404 ([`is_unserved`]), one that does not know the
//! series with [`NOT_FOUND`]. A press opens a source's page only on one of
//! [`SITES`]; a source with none there is named without a link.

use std::time::Duration;

use serde_json::Value;

use super::{
    Ferris,
    reply::{Site, encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// The code of an id Ferris has no series for.
pub const NOT_FOUND: &str = "SERIES_NOT_FOUND";

/// How often a watched reply is asked again: most change once a day.
const REFRESH: Duration = Duration::from_secs(10 * 60);
/// How often one whose newest point follows the market is, and how such ids
/// end.
const LIVE_REFRESH: Duration = Duration::from_secs(60);
const LIVE: [&str; 2] = [".coinbase-premium", ".korea-premium"];
/// How soon a request that failed is asked again.
const RETRY: Duration = Duration::from_secs(60);

/// The most ids, and days before, [`Ferris::series_latest_query`] asks for.
pub const MOST_LATEST: usize = 40;
pub const MOST_AGO: usize = 5;

/// The sites of the catalog's sources: the only ones a press opens.
const SITES: [&str; 23] = [
    "https://alternative.me",
    "https://app.hyperliquid.xyz",
    "https://charts.explore21.com",
    "https://coinmetrics.io",
    "https://defillama.com",
    "https://en.wikipedia.org",
    "https://ethbeat.org",
    "https://fiscaldata.treasury.gov",
    "https://frankfurter.dev",
    "https://hn.algolia.com",
    "https://home.treasury.gov",
    "https://mempool.space",
    "https://news.ycombinator.com",
    "https://pageviews.wmcloud.org",
    "https://upbit.com",
    "https://wikimedia.org",
    "https://www.cftc.gov",
    "https://www.coinbase.com",
    "https://www.coingecko.com",
    "https://www.federalreserve.gov",
    "https://www.newyorkfed.org",
    "https://www.sec.gov",
    "https://www.wikimedia.org",
];

/// `page` while it is on one of [`SITES`].
fn vouched(page: &str) -> Option<&str> {
    SITES.iter().find_map(|within| {
        let site = Site {
            within,
            home: within,
        };
        site.page(page)
    })
}

/// Whether `error` says the server has no such route: an older one than
/// these series.
pub fn is_unserved(error: &ApiError) -> bool {
    error.status == Some(404) && error.code != NOT_FOUND
}

/// The id of the series `pattern` names for the coin `asset`; the id itself
/// where it names no coin.
pub fn of_asset(pattern: &str, asset: &str) -> String {
    pattern.replacen('*', asset, 1)
}

/// What a series' values are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeriesUnit {
    /// US dollars a coin or a share.
    Price,
    /// US dollars.
    Usd,
    Coins,
    /// A fraction: 0.58 is 58%.
    Percent,
    /// Percent as it is published: 5.04 is 5.04%.
    Yield,
    BasisPoints,
    Ratio,
    Index,
    Count,
    /// Hashes a second.
    Hashrate,
    /// One this build does not know: a number and nothing more.
    #[default]
    Other,
}

impl SeriesUnit {
    fn read(value: &Value) -> Self {
        match value.get("unit").and_then(Value::as_str) {
            Some("price") => Self::Price,
            Some("usd") => Self::Usd,
            Some("coins") => Self::Coins,
            Some("percent") => Self::Percent,
            Some("yield") => Self::Yield,
            Some("bp") => Self::BasisPoints,
            Some("ratio") => Self::Ratio,
            Some("index") => Self::Index,
            Some("count") => Self::Count,
            Some("hashrate") => Self::Hashrate,
            _ => Self::Other,
        }
    }
}

/// How far apart a series' points are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeriesStep {
    Hour,
    #[default]
    Day,
    Week,
}

impl SeriesStep {
    fn read(value: &Value) -> Self {
        match value.get("step").and_then(Value::as_str) {
            Some("hour") => Self::Hour,
            Some("week") => Self::Week,
            _ => Self::Day,
        }
    }

    pub fn seconds(self) -> f64 {
        match self {
            Self::Hour => 3_600.0,
            Self::Day => 86_400.0,
            Self::Week => 604_800.0,
        }
    }
}

/// Whose figures a series is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesSource {
    /// As people know it: `DefiLlama`.
    pub name: String,
    /// What it asks to be credited with, word for word.
    pub credit: Option<String>,
    /// The page it is credited to, where a press may open it.
    pub page: Option<String>,
}

/// One series the catalog lists.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesInfo {
    pub id: String,
    /// Its id with `*` for its coin (`asset.*.revenue`); none for one bound
    /// to no coin.
    pub pattern: Option<String>,
    pub name: String,
    pub group: String,
    /// The coin it is bound to.
    pub asset: Option<String>,
    pub unit: SeriesUnit,
    pub step: SeriesStep,
    /// It adds up over its step (revenue, volume) rather than being what
    /// something stood at.
    pub flow: bool,
    pub source: SeriesSource,
    pub note: Option<String>,
}

impl SeriesInfo {
    /// The row in `value`; `None` without an id.
    fn read(value: &Value) -> Option<Self> {
        let id = string(value, "id")?;
        let source = value.get("source").map(|source| SeriesSource {
            name: string(source, "name").unwrap_or_default(),
            credit: None,
            page: string(source, "url").and_then(|page| vouched(&page).map(str::to_owned)),
        });
        Some(Self {
            pattern: string(value, "pattern"),
            name: string(value, "name").unwrap_or_else(|| id.clone()),
            id,
            group: string(value, "group").unwrap_or_default(),
            asset: string(value, "asset"),
            unit: SeriesUnit::read(value),
            step: SeriesStep::read(value),
            flow: is_flow(value),
            source: source.unwrap_or_default(),
            note: string(value, "note"),
        })
    }
}

fn is_flow(value: &Value) -> bool {
    value.get("shape").and_then(Value::as_str) == Some("flow")
}

/// The series that were asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesCatalog {
    /// How many there are, listed or not.
    pub total: usize,
    /// The coin the market asked about belongs to; none when none was asked
    /// about, or Ferris knows nothing of it.
    pub asset: Option<String>,
    pub series: Vec<SeriesInfo>,
}

impl SeriesCatalog {
    /// The series in `reply`; an error when it holds no list.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let listed = reply
            .get("series")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no series"))?;
        let series: Vec<SeriesInfo> = listed.iter().filter_map(SeriesInfo::read).collect();
        let total = number(reply, "total").map_or(0, |total| total.max(0.0) as usize);
        Ok(Self {
            total: total.max(series.len()),
            asset: string(reply, "asset"),
            series,
        })
    }
}

/// A value at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeriesPoint {
    /// In Unix milliseconds: when its period began.
    pub time_ms: f64,
    pub value: f64,
}

impl SeriesPoint {
    /// The point `[ms, value]`.
    fn read(value: &Value) -> Option<Self> {
        let at = |place: usize| value.get(place)?.as_f64().filter(|read| read.is_finite());
        Some(Self {
            time_ms: at(0)?,
            value: at(1)?,
        })
    }
}

/// One of the things a series' latest value is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesPart {
    pub name: String,
    pub value: f64,
}

/// One series over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesHistory {
    pub id: String,
    pub name: String,
    pub asset: Option<String>,
    pub unit: SeriesUnit,
    pub step: SeriesStep,
    /// As [`SeriesInfo::flow`].
    pub flow: bool,
    /// What its line is green above and red below; none for where the range
    /// shown begins.
    pub baseline: Option<f64>,
    pub note: Option<String>,
    pub source: SeriesSource,
    pub fetched_at_ms: Option<f64>,
    /// Its source did not answer: this is the last Ferris has.
    pub stale: bool,
    /// Its last point's period is still running, or may be revised.
    pub partial: bool,
    /// Oldest first, each later than the last.
    pub points: Vec<SeriesPoint>,
    /// What the latest value is made of, largest first. They need not add up
    /// to it.
    pub parts: Vec<SeriesPart>,
    /// What else there is to say, each a name and what it is (`Stage`,
    /// `Stage 1`).
    pub facts: Vec<(String, String)>,
}

/// Who `reply` is credited to.
fn credited(reply: &Value) -> SeriesSource {
    SeriesSource {
        name: string(reply, "sourceName")
            .or_else(|| string(reply, "source"))
            .unwrap_or_default(),
        credit: string(reply, "credit"),
        page: string(reply, "sourceUrl").and_then(|page| vouched(&page).map(str::to_owned)),
    }
}

/// What `read` makes of the entries of the list `reply` holds as `name`.
fn list<T>(reply: &Value, name: &str, read: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    let entries = reply.get(name).and_then(Value::as_array);
    entries.into_iter().flatten().filter_map(read).collect()
}

impl SeriesHistory {
    /// The series in `reply`; an error when it names none or has no history.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let id = string(reply, "id")
            .ok_or_else(|| ApiError::invalid_response("the reply names no series"))?;
        let entries = reply
            .get("history")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the series has no history"))?;
        let mut points: Vec<SeriesPoint> = Vec::with_capacity(entries.len());
        for point in entries.iter().filter_map(SeriesPoint::read) {
            if points
                .last()
                .is_none_or(|last| point.time_ms > last.time_ms)
            {
                points.push(point);
            }
        }
        Ok(Self {
            name: string(reply, "name").unwrap_or_else(|| id.clone()),
            id,
            asset: string(reply, "asset"),
            unit: SeriesUnit::read(reply),
            step: SeriesStep::read(reply),
            flow: is_flow(reply),
            baseline: number(reply, "baseline"),
            note: string(reply, "note"),
            source: credited(reply),
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
            partial: reply.get("partial").and_then(Value::as_bool) == Some(true),
            points,
            parts: list(reply, "parts", |part| {
                Some(SeriesPart {
                    name: string(part, "name")?,
                    value: number(part, "value")?,
                })
            }),
            facts: list(reply, "facts", |fact| {
                Some((string(fact, "label")?, string(fact, "value")?))
            }),
        })
    }
}

/// The newest value of one series.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LatestSeries {
    pub id: String,
    pub name: Option<String>,
    pub unit: SeriesUnit,
    pub point: Option<SeriesPoint>,
    /// Set where one number does not say it: the Fed's target range.
    pub text: Option<String>,
    /// The point before it.
    pub previous: Option<SeriesPoint>,
    /// The last point at or before some days before it, by how many days;
    /// one it has none for is not here.
    pub ago: Vec<(u32, SeriesPoint)>,
    pub source: SeriesSource,
    pub fetched_at_ms: Option<f64>,
    pub stale: bool,
    /// Why there is no value: a code of Ferris's ([`NOT_FOUND`]).
    pub error: Option<String>,
}

impl LatestSeries {
    fn read(value: &Value) -> Option<Self> {
        let point = number(value, "time")
            .zip(number(value, "value"))
            .map(|(time_ms, value)| SeriesPoint { time_ms, value });
        let ago = value.get("ago").and_then(Value::as_object);
        Some(Self {
            id: string(value, "id")?,
            name: string(value, "name"),
            unit: SeriesUnit::read(value),
            point,
            text: string(value, "text"),
            previous: value.get("previous").and_then(SeriesPoint::read),
            ago: ago
                .into_iter()
                .flatten()
                .filter_map(|(days, point)| Some((days.parse().ok()?, SeriesPoint::read(point)?)))
                .collect(),
            source: credited(value),
            fetched_at_ms: number(value, "fetchedAt"),
            stale: stale(value),
            error: string(value, "error"),
        })
    }

    /// The value `days` days before the newest, if it was asked for and
    /// there is one.
    pub fn before(&self, days: u32) -> Option<SeriesPoint> {
        let found = self.ago.iter().find(|(ago, _)| *ago == days);
        found.map(|(_, point)| *point)
    }
}

/// The newest values in `reply`, in the order they were asked for.
pub(crate) fn read_latest(reply: &Value) -> Result<Vec<LatestSeries>, ApiError> {
    if !reply.get("series").is_some_and(Value::is_array) {
        return Err(ApiError::invalid_response("the reply lists no series"));
    }
    Ok(list(reply, "series", LatestSeries::read))
}

/// Which series of the catalog are asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesFilter {
    /// Those with this in their name, their id or their coin; none is all
    /// but the thousands of single protocols.
    pub search: Option<String>,
    /// Those of the coin a market belongs to, by its catalog id.
    pub market_id: Option<String>,
    pub limit: Option<u32>,
}

impl SeriesFilter {
    fn path(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if let Some(search) = self.search.as_deref().map(str::trim)
            && !search.is_empty()
        {
            query.append_pair("search", search);
        }
        if let Some(market_id) = &self.market_id {
            query.append_pair("marketId", market_id);
        }
        if let Some(limit) = self.limit {
            query.append_pair("limit", &limit.clamp(1, 1_000).to_string());
        }
        match query.finish() {
            query if query.is_empty() => "/v1/series".to_owned(),
            query => format!("/v1/series?{query}"),
        }
    }
}

impl Ferris {
    /// The series of the catalog `filter` asks for.
    pub fn series_catalog_query(&self, filter: &SeriesFilter) -> QuerySpec<SeriesCatalog> {
        let path = filter.path();
        let detail = match (&filter.search, &filter.market_id) {
            (Some(search), _) => format!("\"{}\"", search.trim()),
            (None, Some(_)) => "Those of a market's coin".to_owned(),
            (None, None) => "All of them".to_owned(),
        };
        self.get_query(format!("ferris:{path}"), Ok(path), SeriesCatalog::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .keep_equal()
            .subject(Subject {
                exchange: String::new(),
                name: "Series".to_owned(),
                detail,
            })
    }

    /// The whole past of the series `id` names.
    pub fn series_query(&self, id: &str) -> QuerySpec<SeriesHistory> {
        let id = id.trim().to_lowercase();
        let live = LIVE.iter().any(|end| id.ends_with(end));
        let path = if id.is_empty() {
            Err(ApiError::invalid_request("no series to ask for"))
        } else {
            Ok(format!("/v1/series/{}", encoded(&id)))
        };
        self.get_query(format!("ferris:series:{id}"), path, SeriesHistory::read)
            .refresh_every(if live { LIVE_REFRESH } else { REFRESH })
            .retry_within(RETRY)
            .subject(Subject {
                exchange: String::new(),
                name: format!("Series {id}"),
                detail: "Its history".to_owned(),
            })
    }

    /// The newest values of the series `ids` name ([`MOST_LATEST`] at most),
    /// each with what it was `ago` days before ([`MOST_AGO`] at most).
    pub fn series_latest_query(&self, ids: &[&str], ago: &[u32]) -> QuerySpec<Vec<LatestSeries>> {
        let path = if ids.is_empty() || ids.len() > MOST_LATEST || ago.len() > MOST_AGO {
            Err(ApiError::invalid_request("1 to 40 series are asked for"))
        } else {
            let ids: Vec<String> = ids.iter().map(|id| encoded(id)).collect();
            let mut path = format!("/v1/series/latest?ids={}", ids.join(","));
            if !ago.is_empty() {
                let days: Vec<String> = ago.iter().map(u32::to_string).collect();
                path.push_str(&format!("&ago={}", days.join(",")));
            }
            Ok(path)
        };
        let live = |id: &&str| LIVE.iter().any(|end| id.ends_with(end));
        let refresh = if ids.iter().any(live) {
            LIVE_REFRESH
        } else {
            REFRESH
        };
        let key = format!("ferris:series-latest:{}:{ago:?}", ids.join(","));
        self.get_query(key, path, read_latest)
            .refresh_every(refresh)
            .retry_within(RETRY)
            .keep_equal()
            .subject(Subject {
                exchange: String::new(),
                name: "Series".to_owned(),
                detail: format!("The newest of {}", ids.len()),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_catalog_names_the_coin_and_each_series_pattern() {
        // The contract's example, with a row and members that are none.
        let catalog = SeriesCatalog::read(&json!({
            "total": 2, "asset": "hype",
            "series": [
                { "id": "asset.hype.revenue", "pattern": "asset.*.revenue",
                  "name": "Hyperliquid revenue", "group": "Protocols", "asset": "hype",
                  "unit": "usd", "step": "day", "shape": "flow", "baseline": null,
                  "source": { "id": "defillama", "name": "DefiLlama",
                              "url": "https://defillama.com" },
                  "note": "Fees kept by the protocol, as DefiLlama counts them." },
                { "id": "asset.hype.perp-dex-share", "pattern": "asset.*.perp-dex-share",
                  "name": "Share", "group": "Perp DEXs", "asset": "hype", "unit": "percent",
                  "step": "day", "shape": "level", "source": { "id": "x", "name": "X",
                  "url": "https://defillama.com.evil.example" }, "note": null },
                { "id": "us.fed-assets", "pattern": null, "unit": "furlongs", "step": "week" },
                { "name": "No id" },
            ],
        }))
        .unwrap();
        assert_eq!((catalog.total, catalog.series.len()), (3, 3));
        assert_eq!(catalog.asset.as_deref(), Some("hype"));
        let revenue = &catalog.series[0];
        assert!(revenue.flow && revenue.unit == SeriesUnit::Usd);
        assert_eq!(
            revenue.source.page.as_deref(),
            Some("https://defillama.com")
        );
        assert_eq!(
            of_asset(revenue.pattern.as_deref().unwrap(), "aave"),
            "asset.aave.revenue"
        );
        assert_eq!(of_asset("stablecoins.supply", "aave"), "stablecoins.supply");
        // Another site's page is named, and never opened.
        let share = &catalog.series[1];
        assert_eq!(
            (share.source.name.as_str(), &share.source.page),
            ("X", &None)
        );
        let fed = &catalog.series[2];
        assert_eq!((fed.unit, fed.step), (SeriesUnit::Other, SeriesStep::Week));
        assert_eq!((fed.name.as_str(), &fed.pattern), ("us.fed-assets", &None));
        assert!(SeriesCatalog::read(&json!({ "total": 0 })).is_err());
    }

    #[test]
    fn a_series_reads_its_points_its_parts_and_its_credit() {
        let series = SeriesHistory::read(&json!({
            "source": "ethbeat", "sourceName": "ETHBEAT", "sourceUrl": "https://ethbeat.org",
            "credit": "Data: ETHBEAT", "fetchedAt": 1_798_344_700_000_u64, "stale": true,
            "id": "asset.arb.value-secured", "name": "Arbitrum value secured", "asset": "arb",
            "unit": "usd", "step": "day", "shape": "level", "baseline": null, "note": null,
            "partial": true, "total": 2040,
            "history": [[1_798_156_800_000_u64, 8_712_000_000.0], [1_798_200_000_000_u64, null],
                        [1_798_156_800_000_u64, 1.0], [1_798_243_200_000_u64, 8_740_337_409.4]],
            "parts": [{ "name": "External", "value": 4_478_094_968.4 },
                      { "name": "Unknown", "value": null }],
            "facts": [{ "label": "Stage", "value": "Stage 1" }],
        }))
        .unwrap();
        // One without a value, or no later than the last, is no point.
        let values: Vec<f64> = series.points.iter().map(|point| point.value).collect();
        assert_eq!(values, [8_712_000_000.0, 8_740_337_409.4]);
        assert!(series.partial && series.stale && !series.flow);
        assert_eq!(series.baseline, None);
        assert_eq!(series.parts.len(), 1);
        assert_eq!(series.facts, [("Stage".to_owned(), "Stage 1".to_owned())]);
        assert_eq!(series.source.credit.as_deref(), Some("Data: ETHBEAT"));
        assert_eq!(series.source.page.as_deref(), Some("https://ethbeat.org"));
        assert!(SeriesHistory::read(&json!({ "id": "a.b" })).is_err());
        assert!(SeriesHistory::read(&json!({ "history": [] })).is_err());
    }

    #[test]
    fn the_newest_values_say_what_each_was_before_and_what_is_missing() {
        let latest = read_latest(&json!({ "series": [
            { "id": "us.yield.10y", "name": "US 10-year yield", "unit": "yield",
              "time": 1_798_070_400_000_u64, "value": 5.04, "text": null,
              "previous": [1_797_984_000_000_u64, 5.02],
              "ago": { "30": [1_795_478_400_000_u64, 4.91], "365": null },
              "source": "treasury", "sourceName": "US Treasury",
              "sourceUrl": "https://home.treasury.gov", "credit": "Data: US Treasury",
              "fetchedAt": 1_798_344_700_000_u64, "stale": false, "error": null },
            { "id": "us.no-such", "name": null, "unit": null, "time": null, "value": null,
              "previous": null, "ago": {}, "error": "SERIES_NOT_FOUND" },
        ] }))
        .unwrap();
        let ten = &latest[0];
        assert_eq!(ten.point.map(|point| point.value), Some(5.04));
        assert_eq!(ten.previous.map(|point| point.value), Some(5.02));
        assert_eq!(ten.before(30).map(|point| point.value), Some(4.91));
        assert_eq!((ten.before(365), ten.before(7)), (None, None));
        let none = &latest[1];
        assert_eq!((none.point, none.error.as_deref()), (None, Some(NOT_FOUND)));
        assert!(read_latest(&json!({})).is_err());
    }

    #[test]
    fn a_request_asks_for_what_is_set_and_an_older_server_is_told_apart() {
        assert_eq!(SeriesFilter::default().path(), "/v1/series");
        let filter = SeriesFilter {
            search: Some(" stable coins ".to_owned()),
            market_id: Some("[\"bybit\"]".to_owned()),
            limit: Some(9_000),
        };
        assert_eq!(
            filter.path(),
            "/v1/series?search=stable+coins&marketId=%5B%22bybit%22%5D&limit=1000"
        );
        let unserved = ApiError::api(Some(404), "HTTP_ERROR", "HTTP 404");
        assert!(is_unserved(&unserved));
        let unknown = ApiError::api(Some(404), NOT_FOUND, "no such series");
        assert!(!is_unserved(&unknown) && !is_unserved(&ApiError::network("offline")));
    }
}
