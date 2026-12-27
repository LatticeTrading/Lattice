//! Options through Ferris: what Deribit, Bybit and Binance list, in one
//! shape, so nothing here converts a venue's units.
//!
//! - `GET /v1/options` ([`Ferris::options_list_query`]): the underlyings each
//!   venue has a chain of ([`OptionsList`]). A venue that is switched off is
//!   not in it; one whose list could not be read says so.
//! - `GET /v1/options/{venue}/{underlying}`
//!   ([`Ferris::options_chain_query`]): one underlying's expiries with their
//!   forward, volatilities and max pain, and every contract
//!   ([`OptionsChain`]), or the expiries alone;
//! - `GET /v1/volatility/{coin}` ([`Ferris::volatility_query`]): Deribit's
//!   volatility index of a coin over the years, beside what the coin did
//!   ([`VolatilityHistory`]).
//!
//! Volatilities are yearly percentages (58.44), prices are in dollars a coin
//! whatever the chain settles in (USDT and USDC count as dollars), open
//! interest and volume in coins, gamma a dollar, vega a point of volatility
//! and theta a day.
//!
//! These venues are their own small list ([`OptionsVenue`]) and not in the
//! app's [`VENUES`](super::VENUES), which feeds the market search, the
//! screener and trading: a contract here can be read and nothing else.
//!
//! A reply is read leniently, member by member: a figure that is no number
//! is not known, never zero, and a contract without its id, expiry, strike
//! or side is left out. A server from before it had options answers `404`
//! ([`is_unserved`]), which is not what it answers for an underlying nobody
//! lists.

use std::time::Duration;

use serde_json::Value;

use super::{
    Ferris, coin,
    reply::{Credit, Site, encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched chain, and the watched list, is asked again.
pub const CHAIN_REFRESH: Duration = Duration::from_secs(30);
pub const LIST_REFRESH: Duration = Duration::from_secs(10 * 60);
/// The same of a volatility history, whose newest day is still running.
const HISTORY_REFRESH: Duration = Duration::from_secs(30 * 60);
/// The coins Deribit has a volatility index of.
pub const DVOL_COINS: [&str; 2] = ["BTC", "ETH"];
/// What Ferris answers for an underlying the venue does not list.
const NOT_LISTED: &str = "UNDERLYING_NOT_FOUND";

/// Whether `error` says that the server has no options at all: it is from
/// before it had them.
pub fn is_unserved(error: &ApiError) -> bool {
    error.status == Some(404) && error.code != NOT_LISTED
}

/// Where options are listed, in the order one is looked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionsVenue {
    #[default]
    Deribit,
    Bybit,
    Binance,
}

impl OptionsVenue {
    pub const ALL: [Self; 3] = [Self::Deribit, Self::Bybit, Self::Binance];

    /// What Ferris and settings call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Deribit => "deribit",
            Self::Bybit => "bybit",
            Self::Binance => "binance",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Deribit => "Deribit",
            Self::Bybit => "Bybit",
            Self::Binance => "Binance",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|venue| venue.id() == id)
    }

    /// The page its data is credited to when a reply names none.
    pub fn home(self) -> &'static str {
        match self {
            Self::Deribit => "https://www.deribit.com",
            Self::Bybit => "https://www.bybit.com",
            Self::Binance => "https://www.binance.com",
        }
    }

    /// The site its data is credited to.
    fn site(self) -> Site {
        let home = self.home();
        Site { within: home, home }
    }
}

/// What a venue has a chain of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Underlying {
    /// What the venue's chain is asked for by: `BTC`, `BTC_USDC`.
    pub id: String,
    /// The coin, upper case.
    pub coin: String,
    /// What it settles in; empty where the reply does not say.
    pub settle: String,
}

impl Underlying {
    fn read(value: &Value) -> Option<Self> {
        let id = string(value, "id")?;
        let coin = string(value, "coin").unwrap_or_else(|| id.clone());
        Some(Self {
            coin: coin.to_ascii_uppercase(),
            settle: string(value, "settle").unwrap_or_default(),
            id,
        })
    }
}

/// One venue of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub venue: OptionsVenue,
    /// None where Ferris could not read the venue's own list.
    pub underlyings: Option<Vec<Underlying>>,
}

/// What each venue lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionsList {
    /// In the order of [`OptionsVenue::ALL`].
    pub venues: Vec<Listed>,
    pub stale: bool,
}

impl OptionsList {
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let Some(rows) = reply.get("venues").and_then(Value::as_array) else {
            return Err(ApiError::invalid_response("the reply lists no venues"));
        };
        let listed = |venue: OptionsVenue| {
            let named = |row: &&Value| row.get("venue").and_then(Value::as_str) == Some(venue.id());
            let row = rows.iter().find(named)?;
            let underlyings = row.get("underlyings").and_then(Value::as_array);
            Some(Listed {
                venue,
                underlyings: underlyings
                    .map(|rows| rows.iter().filter_map(Underlying::read).collect()),
            })
        };
        Ok(Self {
            venues: OptionsVenue::ALL.into_iter().filter_map(listed).collect(),
            stale: stale(reply),
        })
    }

    /// The chain meant by `wanted`, an underlying's id or a coin: `venue`'s
    /// if it lists it, else that of the first venue that does.
    pub fn find(&self, venue: OptionsVenue, wanted: &str) -> Option<(OptionsVenue, &Underlying)> {
        let mut venues = self.venues.iter();
        self.at(venue, wanted)
            .or_else(|| venues.find_map(|listed| self.at(listed.venue, wanted)))
    }

    fn at(&self, venue: OptionsVenue, wanted: &str) -> Option<(OptionsVenue, &Underlying)> {
        let listed = self.venues.iter().find(|listed| listed.venue == venue)?;
        let all = listed.underlyings.as_ref()?;
        // `SOL` is Deribit's `SOL_USDC`, and `BTC_USDC` another venue's `BTC`.
        let wanted_coin = wanted.split('_').next().unwrap_or(wanted);
        let found = all.iter().find(|one| one.id.eq_ignore_ascii_case(wanted));
        let found = found.or_else(|| all.iter().find(|one| coin::same(&one.coin, wanted_coin)))?;
        Some((venue, found))
    }
}

/// Which way a contract pays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionSide {
    Call,
    Put,
}

/// One contract. What is not known is none.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionContract {
    pub id: String,
    /// When it expires, in Unix milliseconds.
    pub expiry_ms: f64,
    pub strike: f64,
    pub side: OptionSide,
    pub mark_iv: Option<f64>,
    pub bid_iv: Option<f64>,
    pub ask_iv: Option<f64>,
    pub mark: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub open_interest: Option<f64>,
    pub volume: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub vega: Option<f64>,
    pub theta: Option<f64>,
}

/// What the contracts of one expiry come to.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionExpiry {
    /// In Unix milliseconds.
    pub expiry_ms: f64,
    pub days: f64,
    pub forward: Option<f64>,
    /// The volatility at the forward, and of the calls and puts whose delta
    /// is a quarter.
    pub atm_iv: Option<f64>,
    pub call25_iv: Option<f64>,
    pub put25_iv: Option<f64>,
    /// Call less put: below zero, puts cost more.
    pub risk_reversal25: Option<f64>,
    pub butterfly25: Option<f64>,
    /// The forward one standard deviation down and up at expiry.
    pub range: Option<(f64, f64)>,
    pub max_pain: Option<f64>,
    pub call_open_interest: Option<f64>,
    pub put_open_interest: Option<f64>,
    pub volume: Option<f64>,
}

impl OptionExpiry {
    fn read(value: &Value) -> Option<Self> {
        let range = value.get("range1Sd").and_then(|range| {
            let end = |at: usize| range.get(at)?.as_f64();
            Some((end(0)?, end(1)?))
        });
        Some(Self {
            expiry_ms: number(value, "expiry")?,
            days: number(value, "days")?,
            forward: number(value, "forward").filter(|forward| *forward > 0.0),
            atm_iv: number(value, "atmIv"),
            call25_iv: number(value, "call25Iv"),
            put25_iv: number(value, "put25Iv"),
            risk_reversal25: number(value, "riskReversal25"),
            butterfly25: number(value, "butterfly25"),
            range,
            max_pain: number(value, "maxPain"),
            call_open_interest: number(value, "callOpenInterest"),
            put_open_interest: number(value, "putOpenInterest"),
            volume: number(value, "volume24h"),
        })
    }
}

/// One underlying's options on one venue.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionsChain {
    pub venue: OptionsVenue,
    pub underlying: String,
    pub coin: String,
    pub settle: String,
    pub index_price: Option<f64>,
    /// When its open interest is from, in Unix milliseconds: hours before
    /// the rest on Deribit. None when it could not be read.
    pub open_interest_at_ms: Option<f64>,
    /// The next to expire first.
    pub expiries: Vec<OptionExpiry>,
    /// By expiry, strike, and calls before puts; empty when they were not
    /// asked for.
    pub contracts: Vec<OptionContract>,
    pub credit: Credit,
}

impl OptionsChain {
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let venue = string(reply, "venue").and_then(|id| OptionsVenue::from_id(&id));
        let (Some(venue), Some(expiries)) =
            (venue, reply.get("expiries").and_then(Value::as_array))
        else {
            return Err(ApiError::invalid_response("the reply holds no chain"));
        };
        let coin = string(reply, "coin").unwrap_or_default();
        Ok(Self {
            venue,
            underlying: string(reply, "underlying").unwrap_or_else(|| coin.clone()),
            coin,
            settle: string(reply, "settle").unwrap_or_default(),
            index_price: number(reply, "indexPrice").filter(|price| *price > 0.0),
            open_interest_at_ms: number(reply, "openInterestAt"),
            expiries: expiries.iter().filter_map(OptionExpiry::read).collect(),
            contracts: contracts(reply),
            credit: Credit::read(reply, &venue.site()),
        })
    }

    /// Whether it settles in the coin itself, whose prices are quoted in it.
    pub fn settles_in_coin(&self) -> bool {
        !self.coin.is_empty() && self.settle == self.coin
    }

    /// The expiry at `expiry_ms`.
    pub fn expiry(&self, expiry_ms: f64) -> Option<&OptionExpiry> {
        let mut expiries = self.expiries.iter();
        expiries.find(|expiry| expiry.expiry_ms == expiry_ms)
    }
}

/// The contracts of `reply`, whose `columns` say which figure is where.
fn contracts(reply: &Value) -> Vec<OptionContract> {
    let array = |name: &str| reply.get(name).and_then(Value::as_array);
    let Some((columns, rows)) = array("columns").zip(array("contracts")) else {
        return Vec::new();
    };
    let at = |name: &str| columns.iter().position(|column| column == name);
    let figures = [
        "markIv",
        "bidIv",
        "askIv",
        "mark",
        "bid",
        "ask",
        "openInterest",
        "volume24h",
        "delta",
        "gamma",
        "vega",
        "theta",
    ]
    .map(at);
    let (id, side) = (at("id"), at("type"));
    let (expiry, strike) = (at("expiry"), at("strike"));
    let contract = |row: &Value| {
        let figure = |at: Option<usize>| row.get(at?)?.as_f64().filter(|value| value.is_finite());
        let text = |at: Option<usize>| row.get(at?)?.as_str();
        let [
            mark_iv,
            bid_iv,
            ask_iv,
            mark,
            bid,
            ask,
            open_interest,
            volume,
            delta,
            gamma,
            vega,
            theta,
        ] = figures.map(figure);
        Some(OptionContract {
            id: text(id)?.to_owned(),
            expiry_ms: figure(expiry)?,
            strike: figure(strike)?,
            side: match text(side)? {
                "C" => OptionSide::Call,
                "P" => OptionSide::Put,
                _ => return None,
            },
            mark_iv,
            bid_iv,
            ask_iv,
            mark,
            bid,
            ask,
            open_interest,
            volume,
            delta,
            gamma,
            vega,
            theta,
        })
    };
    rows.iter().filter_map(contract).collect()
}

/// A day of a coin's volatility, in yearly percentages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolatilityDay {
    /// When it began, in Unix milliseconds.
    pub time_ms: f64,
    /// What options priced for the next 30 days: Deribit's index, DVOL.
    pub dvol: Option<f64>,
    /// What the coin did over the last 30.
    pub realized: Option<f64>,
}

/// A coin's volatility by day, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct VolatilityHistory {
    pub days: Vec<VolatilityDay>,
    pub credit: Credit,
}

impl VolatilityHistory {
    /// The history in `reply`, whose `columns` say which figure is where.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let array = |name: &str| reply.get(name).and_then(Value::as_array);
        let Some((columns, rows)) = array("columns").zip(array("history")) else {
            return Err(ApiError::invalid_response("the reply holds no history"));
        };
        let at = |name: &str| columns.iter().position(|column| column == name);
        let (time, dvol, realized) = (at("time"), at("dvol"), at("realized"));
        let day = |row: &Value| {
            let figure = |at: Option<usize>| row.get(at?)?.as_f64().filter(|it| it.is_finite());
            Some(VolatilityDay {
                time_ms: figure(time)?,
                dvol: figure(dvol),
                realized: figure(realized),
            })
        };
        Ok(Self {
            days: rows.iter().filter_map(day).collect(),
            credit: Credit::read(reply, &OptionsVenue::Deribit.site()),
        })
    }
}

impl Ferris {
    /// The volatility of `coin`, one of [`DVOL_COINS`], over all the years
    /// there are.
    pub fn volatility_query(&self, coin: &str) -> QuerySpec<VolatilityHistory> {
        let path = format!("/v1/volatility/{}", encoded(coin));
        self.get_query(format!("ferris:{path}"), Ok(path), VolatilityHistory::read)
            .refresh_every(HISTORY_REFRESH)
            .subject(Subject {
                exchange: OptionsVenue::Deribit.id().to_owned(),
                name: format!("{coin} volatility"),
                detail: "DVOL and realised, by day".to_owned(),
            })
    }

    /// What each venue lists.
    pub fn options_list_query(&self) -> QuerySpec<OptionsList> {
        let path = Ok("/v1/options".to_owned());
        self.get_query("ferris:options", path, OptionsList::read)
            .refresh_every(LIST_REFRESH)
            .keep_equal()
            .subject(Subject {
                exchange: String::new(),
                name: "Options".to_owned(),
                detail: "What each venue lists".to_owned(),
            })
    }

    /// The options of the `underlying` of `venue` ([`Underlying::id`]), every
    /// contract among them or, a tenth of the size, the expiries alone.
    pub fn options_chain_query(
        &self,
        venue: OptionsVenue,
        underlying: &str,
        contracts: bool,
    ) -> QuerySpec<OptionsChain> {
        let mut path = format!("/v1/options/{}/{}", venue.id(), encoded(underlying));
        if !contracts {
            path.push_str("?contracts=false");
        }
        self.get_query(format!("ferris:{path}"), Ok(path), OptionsChain::read)
            .refresh_every(CHAIN_REFRESH)
            .subject(Subject {
                exchange: venue.id().to_owned(),
                name: format!("{underlying} options"),
                detail: if contracts {
                    "Every contract"
                } else {
                    "Every expiry"
                }
                .to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The contract's own example.
    fn chain() -> Value {
        json!({
            "source": "Deribit", "sourceUrl": "https://www.deribit.com",
            "fetchedAt": 1_798_344_466_107_u64, "stale": false,
            "venue": "deribit", "underlying": "BTC", "coin": "BTC", "settle": "BTC",
            "quote": "USD", "indexPrice": 49362.57, "openInterestAt": 1_798_315_666_107_u64,
            "expiries": [{
                "expiry": 1_801_209_600_000_u64, "days": 33.16, "forward": 49493.55,
                "atmIv": 58.81, "call25Iv": 55.68, "put25Iv": 63.94, "riskReversal25": -8.26,
                "butterfly25": 1.0, "range1Sd": [41453, 59093], "maxPain": 52000,
                "callOpenInterest": 46157.6, "putOpenInterest": 38129.3, "volume24h": 223.5
            }],
            "columns": ["id", "expiry", "strike", "type", "markIv", "bidIv", "askIv", "mark",
                "bid", "ask", "openInterest", "volume24h", "delta", "gamma", "vega", "theta"],
            "contracts": [
                ["BTC-29JAN27-50000-C", 1_801_209_600_000_u64, 50000, "C", 58.44, 57.99, 58.82,
                 3242.22, 3217.08, 3266.57, 1934.9, 9.9, 0.51208, 0.000046, 59.49, -52.42]
            ]
        })
    }

    fn list() -> Value {
        json!({
            "fetchedAt": 1_798_344_466_107_u64, "stale": false,
            "venues": [
                { "venue": "binance", "name": "Binance", "underlyings": null },
                { "venue": "somewhere", "underlyings": [{ "id": "BTC", "coin": "BTC" }] },
                { "venue": "deribit", "name": "Deribit", "underlyings": [
                    { "id": "BTC", "coin": "BTC", "settle": "BTC", "quote": "USD" },
                    { "id": "BTC_USDC", "coin": "BTC", "settle": "USDC", "quote": "USDC" },
                    { "id": "SOL_USDC", "coin": "SOL", "settle": "USDC", "quote": "USDC" } ] },
                { "venue": "bybit", "name": "Bybit", "underlyings": [
                    { "id": "BTC", "coin": "BTC", "settle": "USDT", "quote": "USDT" },
                    { "id": "DOGE", "coin": "DOGE", "settle": "USDT", "quote": "USDT" } ] }
            ]
        })
    }

    #[test]
    fn a_chain_reads_its_expiries_and_its_contracts() {
        let read = OptionsChain::read(&chain()).unwrap();
        assert_eq!(
            (read.venue, read.coin.as_str()),
            (OptionsVenue::Deribit, "BTC")
        );
        assert!(read.settles_in_coin() && !read.credit.stale);
        assert_eq!(read.credit.source_url, "https://www.deribit.com");
        assert_eq!(read.index_price, Some(49362.57));
        assert_eq!(read.open_interest_at_ms, Some(1_798_315_666_107.0));
        let expiry = read.expiry(1_801_209_600_000.0).unwrap();
        assert_eq!((expiry.days, expiry.forward), (33.16, Some(49493.55)));
        assert_eq!(
            (expiry.atm_iv, expiry.risk_reversal25),
            (Some(58.81), Some(-8.26))
        );
        assert_eq!(
            (expiry.range, expiry.max_pain),
            (Some((41453.0, 59093.0)), Some(52000.0))
        );
        assert_eq!(read.contracts.len(), 1);
        let call = &read.contracts[0];
        assert_eq!((call.strike, call.side), (50000.0, OptionSide::Call));
        assert_eq!(
            (call.mark_iv, call.bid, call.ask),
            (Some(58.44), Some(3217.08), Some(3266.57))
        );
        assert_eq!((call.open_interest, call.volume), (Some(1934.9), Some(9.9)));
        assert_eq!((call.delta, call.theta), (Some(0.51208), Some(-52.42)));
    }

    #[test]
    fn a_missing_figure_is_not_known_and_never_zero() {
        let mut reply = chain();
        reply["expiries"][0]["atmIv"] = Value::Null;
        reply["expiries"][0]["maxPain"] = json!("none");
        reply["expiries"][0]["range1Sd"] = json!([null, 59093]);
        reply["openInterestAt"] = Value::Null;
        reply["sourceUrl"] = json!("https://deribit.example");
        // Bid and ask swapped with what they were, and the bid not quoted.
        reply["columns"][8] = json!("ask");
        reply["columns"][9] = json!("bid");
        reply["contracts"][0][9] = Value::Null;
        let rows = reply["contracts"].as_array_mut().unwrap();
        rows.push(json!(["no strike", 1_801_209_600_000_u64, null, "P"]));
        rows.push(json!(["short", 1_801_209_600_000_u64, 40000, "P"]));
        let read = OptionsChain::read(&reply).unwrap();
        let expiry = &read.expiries[0];
        assert_eq!(
            (expiry.atm_iv, expiry.max_pain, expiry.range),
            (None, None, None)
        );
        assert_eq!(read.open_interest_at_ms, None);
        assert_eq!(read.credit.source_url, "https://www.deribit.com");
        assert_eq!(read.contracts.len(), 2);
        assert_eq!(
            (read.contracts[0].bid, read.contracts[0].ask),
            (None, Some(3217.08))
        );
        assert_eq!(
            (read.contracts[1].mark, read.contracts[1].open_interest),
            (None, None)
        );

        // Without its contracts it is its expiries.
        let object = reply.as_object_mut().unwrap();
        object.remove("columns");
        object.remove("contracts");
        assert!(OptionsChain::read(&reply).unwrap().contracts.is_empty());
        assert!(OptionsChain::read(&json!({ "venue": "deribit" })).is_err());
    }

    #[test]
    fn a_coin_is_found_where_it_is_listed() {
        let read = OptionsList::read(&list()).unwrap();
        let venues: Vec<OptionsVenue> = read.venues.iter().map(|listed| listed.venue).collect();
        assert_eq!(venues, OptionsVenue::ALL);
        let found = |venue, wanted: &str| {
            let (venue, one) = read.find(venue, wanted)?;
            Some((venue, one.id.clone()))
        };
        let is = |venue, id: &str| Some((venue, id.to_owned()));
        use OptionsVenue::{Binance, Bybit, Deribit};
        assert_eq!(found(Deribit, "BTC"), is(Deribit, "BTC"));
        assert_eq!(found(Deribit, "BTC_USDC"), is(Deribit, "BTC_USDC"));
        assert_eq!(found(Bybit, "BTC_USDC"), is(Bybit, "BTC"));
        assert_eq!(found(Deribit, "SOL"), is(Deribit, "SOL_USDC"));
        // Kept where it is listed, else the first that lists it.
        assert_eq!(found(Bybit, "BTC"), is(Bybit, "BTC"));
        assert_eq!(found(Deribit, "DOGE"), is(Bybit, "DOGE"));
        assert_eq!(found(Binance, "BTC"), is(Deribit, "BTC"));
        assert_eq!(found(Deribit, "PEPE"), None);

        // Deribit switched off.
        let mut without = list();
        without["venues"].as_array_mut().unwrap().remove(2);
        let read = OptionsList::read(&without).unwrap();
        assert_eq!(read.find(Deribit, "BTC").unwrap().0, Bybit);
        assert!(OptionsList::read(&json!({})).is_err());
    }

    #[test]
    fn a_history_reads_by_its_columns_and_a_gap_is_no_zero() {
        let history = VolatilityHistory::read(&json!({
            "source": "Deribit", "sourceUrl": "https://www.deribit.com", "stale": true,
            "coin": "BTC", "realizedWindowDays": 30, "columns": ["time", "realized", "dvol"],
            "history": [
                [1_616_544_000_000_u64, null, 95.04],
                [1_798_329_600_000_u64, 84.35, 61.64],
                [null, 1.0, 2.0],
            ],
        }))
        .unwrap();
        let days: Vec<_> = history.days.iter().map(|d| (d.dvol, d.realized)).collect();
        assert_eq!(days, [(Some(95.04), None), (Some(61.64), Some(84.35))]);
        assert!(history.credit.stale);
        assert!(VolatilityHistory::read(&json!({ "history": [] })).is_err());
    }

    #[test]
    fn an_older_server_is_told_from_a_coin_nobody_lists() {
        assert!(is_unserved(&ApiError::api(Some(404), "HTTP_ERROR", "")));
        assert!(!is_unserved(&ApiError::api(Some(404), NOT_LISTED, "")));
        assert!(!is_unserved(&ApiError::api(Some(502), "HTTP_ERROR", "")));
    }
}
