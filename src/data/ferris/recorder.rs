//! What Ferris's recorder has of every market: its open interest, price,
//! funding and depth now, and how far its open interest and its price moved
//! over an hour, four hours, a day and a week.
//!
//! - `GET /v1/recorder/markets?exchange=a,b` ([`Ferris::recorder_query`]):
//!   the recorded markets of the exchanges named, or of all of them. Ferris
//!   reads every market once a minute and works the changes out after it, so
//!   a watched request is asked again no sooner ([`REFRESH`]). Everything
//!   that asks for the same exchanges shares one request. An exchange Ferris
//!   does not serve fails the whole request: name only those of its
//!   capabilities.
//!
//! Nothing here is ever measured by the app itself. So a change can be
//! missing for reasons a view has to say ([`Missing`]): the server records
//! nothing or is older than its recorder, the recorder stopped, it does not
//! have the market, or it has not run for as long as the change is over yet
//! ([`Recorded::ready_at`], a time for each [`Span`]). A view reads a watched
//! request through [`answer`], which lets no old figure stand for one of now.
//!
//! The reply is a table whose columns are found by their names, so one with
//! more of them, fewer, or in another order reads as well. A figure of the
//! wrong type is none, a row without its exchange and market is left out,
//! and only a reply without columns or rows fails.

use std::{collections::HashMap, rc::Rc, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{encoded, number, stale},
};
use crate::data::net::{ApiError, QuerySpec, QueryState, Subject};

/// How often a watched request is asked again: Ferris works the markets out
/// as often.
pub const REFRESH: Duration = Duration::from_secs(60);
/// How long a reply stands for now without a newer one, in milliseconds: as
/// long as Ferris itself waits before it calls its recorder stopped.
const LASTS: f64 = 180_000.0;
/// What a server that records nothing answers with.
const OFF: &str = "RECORDER_OFF";

/// How long back a change is measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    Hour,
    FourHours,
    Day,
    Week,
}

impl Span {
    /// Each, the shortest first: the order of [`RecordedMarket::interest`]
    /// and [`RecordedMarket::price`].
    pub const ALL: [Self; 4] = [Self::Hour, Self::FourHours, Self::Day, Self::Week];

    /// What the reply and a view call it: `24h`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Hour => "1h",
            Self::FourHours => "4h",
            Self::Day => "24h",
            Self::Week => "7d",
        }
    }
}

/// Why a change is not known.
#[derive(Clone, Debug, PartialEq)]
pub enum Missing {
    /// The server records nothing.
    Off,
    /// The server is older than its recorder.
    Unserved,
    /// The request failed, and why.
    Failed(Rc<str>),
    /// Nothing has been recorded since this time (Unix milliseconds); none
    /// where nothing ever was.
    Stale(Option<f64>),
    /// The recorder has no recent value of the market: it does not have it,
    /// or could not read its exchange for some minutes.
    Unlisted,
    /// It has the market, and no recent open interest of it.
    NoInterest,
    /// The recorder has not run for as long yet: it will have at this time
    /// (Unix milliseconds).
    Until(f64),
    /// It has no value of the market from that long ago.
    Unmeasured,
}

impl Missing {
    fn of(error: &ApiError) -> Self {
        if error.code == OFF {
            Self::Off
        } else if error.status == Some(404) {
            Self::Unserved
        } else {
            Self::Failed(error.message.as_str().into())
        }
    }

    /// Whether it is so for every market, not for the one asked about.
    pub fn is_of_all(&self) -> bool {
        match self {
            Self::Off | Self::Unserved | Self::Failed(_) | Self::Stale(_) => true,
            Self::Unlisted | Self::NoInterest | Self::Until(_) | Self::Unmeasured => false,
        }
    }

    /// Why there is no change over `span`, for people, with a time in
    /// `date`'s words.
    pub fn why(&self, span: Span, date: impl Fn(f64) -> String) -> String {
        let span = span.id();
        match self {
            Self::Off => "The server does not record the markets, so it has no changes of open \
                          interest."
                .to_owned(),
            Self::Unserved => "The server is too old to record the markets, so it has no changes \
                               of open interest."
                .to_owned(),
            Self::Failed(why) => format!("The recorded markets could not be read: {why}"),
            Self::Stale(Some(at)) => format!(
                "Nothing has been recorded since {}: there are no changes of open interest until it \
                 goes on.",
                date(*at)
            ),
            Self::Stale(None) => "Nothing has been recorded yet.".to_owned(),
            Self::Unlisted => "The server has no recent value of this market.".to_owned(),
            Self::NoInterest => "The server has no recent open interest of this market.".to_owned(),
            Self::Until(at) => format!(
                "{span} changes from {}: the markets have not been recorded that long yet.",
                date(*at)
            ),
            Self::Unmeasured => {
                format!("Nothing was recorded of this market {span} ago.")
            }
        }
    }
}

/// One recorded market. Every figure is `None` where it is not known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordedMarket {
    /// The exchange's id.
    pub exchange: String,
    /// Its id in the exchange's catalog.
    pub market_id: String,
    /// `1000PEPE/USDT`.
    pub symbol: String,
    /// The coin it is of (`PEPE`), and how many of it a unit of the market
    /// is (1000).
    pub coin: String,
    pub coin_units: Option<f64>,
    /// What is open, one side of it: in coins, and in dollars.
    pub oi_coins: Option<f64>,
    pub oi_usd: Option<f64>,
    /// The price of one coin, in dollars.
    pub price_usd: Option<f64>,
    pub volume_24h_usd: Option<f64>,
    /// The funding a year, in percent.
    pub funding_apr: Option<f64>,
    /// How far the open interest, counted in coins, moved over each of
    /// [`Span::ALL`], as a fraction.
    pub interest: [Option<f64>; 4],
    /// The same of the mark price.
    pub price: [Option<f64>; 4],
    /// What rests within 1% of the price on each side, in dollars, and
    /// whether that is all of it (else it is at least as much).
    pub bids_usd: Option<f64>,
    pub asks_usd: Option<f64>,
    pub depth_complete: Option<bool>,
}

/// The recorded markets of a reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recorded {
    /// When the recorder last read the markets (Unix milliseconds).
    pub recorded_at: Option<f64>,
    /// It has read nothing for some minutes.
    pub stale: bool,
    /// When it has run as long as each of [`Span::ALL`] (Unix
    /// milliseconds). A change can be known sooner, where the exchange has a
    /// past of its own.
    pub ready_at: [Option<f64>; 4],
    pub markets: Vec<RecordedMarket>,
    /// Where each market is in [`Self::markets`], by its catalog id, which
    /// names its exchange too.
    places: HashMap<String, usize>,
}

impl Recorded {
    /// The markets in `reply`; an error when it is no table.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let list = |name: &str| {
            let list = reply.get(name).and_then(Value::as_array);
            list.ok_or_else(|| ApiError::invalid_response(format!("the reply has no {name}")))
        };
        let (columns, rows) = (list("columns")?, list("rows")?);
        let place = |name: &str| columns.iter().position(|column| column == name);
        let changes = |of: &str| Span::ALL.map(|span| place(&format!("{of}{}", span.id())));
        let [exchange, id, symbol, coin] = ["exchange", "marketId", "symbol", "coin"].map(place);
        let figures = [
            "coinUnits",
            "oiCoins",
            "oiUsd",
            "priceUsd",
            "volume24hUsd",
            "fundingApr",
            "bids1pctUsd",
            "asks1pctUsd",
        ]
        .map(place);
        let (interest, price) = (changes("oi"), changes("price"));
        let complete = place("depthComplete");

        let markets: Vec<RecordedMarket> = rows
            .iter()
            .filter_map(|row| {
                let text = |at: Option<usize>| Some(row.get(at?)?.as_str()?.to_owned());
                let figure = |at: Option<usize>| {
                    let figure = row.get(at?)?.as_f64();
                    figure.filter(|figure| figure.is_finite())
                };
                let fraction = |at: Option<usize>| figure(at).map(|percent| percent / 100.0);
                let [units, coins, usd, each, volume, funding, bids, asks] = figures.map(figure);
                Some(RecordedMarket {
                    exchange: text(exchange)?,
                    market_id: text(id)?,
                    symbol: text(symbol).unwrap_or_default(),
                    coin: text(coin).unwrap_or_default(),
                    coin_units: units,
                    oi_coins: coins,
                    oi_usd: usd,
                    price_usd: each,
                    volume_24h_usd: volume,
                    funding_apr: funding,
                    interest: interest.map(fraction),
                    price: price.map(fraction),
                    bids_usd: bids,
                    asks_usd: asks,
                    depth_complete: complete.and_then(|at| row.get(at)?.as_bool()),
                })
            })
            .collect();
        let ready = reply.get("readyAt").unwrap_or(&Value::Null);
        let places = markets.iter().enumerate();
        Ok(Self {
            recorded_at: number(reply, "recordedAt"),
            stale: stale(reply),
            ready_at: Span::ALL.map(|span| number(ready, span.id())),
            places: places
                .map(|(at, market)| (market.market_id.clone(), at))
                .collect(),
            markets,
        })
    }

    /// The market with the catalog id `id`.
    pub fn market(&self, id: &str) -> Option<&RecordedMarket> {
        self.markets.get(*self.places.get(id)?)
    }

    /// How far `market`'s open interest moved over `span`, or why that is
    /// not known as of `now` (Unix milliseconds).
    pub fn interest(&self, market: &RecordedMarket, span: Span, now: f64) -> Result<f64, Missing> {
        let missing = if market.oi_coins.or(market.oi_usd).is_none() {
            Missing::NoInterest
        } else {
            self.uncovered(span, now)
        };
        market.interest[span as usize].ok_or(missing)
    }

    /// The same of its price.
    pub fn price(&self, market: &RecordedMarket, span: Span, now: f64) -> Result<f64, Missing> {
        let missing = if market.price_usd.is_none() {
            Missing::Unlisted
        } else {
            self.uncovered(span, now)
        };
        market.price[span as usize].ok_or(missing)
    }

    /// Why a market that has a value now has no change over `span`.
    fn uncovered(&self, span: Span, now: f64) -> Missing {
        match self.ready_at[span as usize] {
            Some(ready) if now < ready => Missing::Until(ready),
            _ => Missing::Unmeasured,
        }
    }
}

/// What a watched request says as of `now` (Unix milliseconds): the recorded
/// markets, why there are none, or neither while they are on their way. A
/// reply that is stale, or was not followed by another for minutes, is none:
/// one that old is a set of exchanges come back to, or an app that slept,
/// and what stands for now is on its way while it is being asked for.
pub fn answer(state: &QueryState<Recorded>, now: f64) -> Result<Option<Rc<Recorded>>, Missing> {
    lasting(state, now, |recorded| {
        (recorded.stale, recorded.recorded_at)
    })
}

/// [`answer`] of any request the recorder answers once a round, `round` being
/// whether a reply is stale and when its round was.
pub(super) fn lasting<T>(
    state: &QueryState<T>,
    now: f64,
    round: impl Fn(&T) -> (bool, Option<f64>),
) -> Result<Option<Rc<T>>, Missing> {
    let failure = state.error.as_ref().map(Missing::of);
    let Some(recorded) = &state.data else {
        return failure.map_or(Ok(None), Err);
    };
    let old = state.updated_at_ms.is_some_and(|at| now - at > LASTS);
    let (stale, recorded_at) = round(recorded);
    match failure {
        Some(failure) if old => Err(failure),
        None if old && state.fetching => Ok(None),
        _ if old || stale => Err(Missing::Stale(recorded_at)),
        _ => Ok(Some(recorded.clone())),
    }
}

impl Ferris {
    /// The recorded markets of `exchanges` (their ids, in any order; none:
    /// of every exchange).
    pub fn recorder_query(&self, exchanges: &[String]) -> QuerySpec<Recorded> {
        let mut named: Vec<String> = exchanges
            .iter()
            .map(|id| encoded(&id.trim().to_ascii_lowercase()))
            .collect();
        named.sort();
        named.dedup();
        let of = named.join(",");
        let path = if of.is_empty() {
            "/v1/recorder/markets".to_owned()
        } else {
            format!("/v1/recorder/markets?exchange={of}")
        };
        let name = match named.as_slice() {
            [] => "All exchanges".to_owned(),
            [one] => one.clone(),
            many => format!("{} exchanges", many.len()),
        };
        self.get_query(
            format!("ferris:recorder:markets:{of}"),
            Ok(path),
            Recorded::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: match named.as_slice() {
                [one] => one.clone(),
                _ => String::new(),
            },
            name,
            detail: "Recorded markets".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PEPE: &str = "[\"bybit\",\"perp\",\"linear\",null,\"1000PEPEUSDT\"]";
    const NOW: f64 = 1_798_340_850_000.0;

    /// The example of the contract.
    fn example() -> Value {
        json!({
            "source": "ferris", "recordedAt": 1_798_340_820_000_i64, "stale": false,
            "readyAt": { "1h": 1_798_333_200_000_i64, "4h": 1_798_344_000_000_i64,
                         "24h": 1_798_416_000_000_i64, "7d": 1_798_934_400_000_i64 },
            "columns": ["exchange", "marketId", "symbol", "coin", "coinUnits", "oiCoins", "oiUsd",
                "priceUsd", "volume24hUsd", "fundingApr", "oi1h", "oi4h", "oi24h", "oi7d",
                "price1h", "price4h", "price24h", "price7d", "bids1pctUsd", "asks1pctUsd",
                "depthComplete"],
            "rows": [["bybit", PEPE, "1000PEPE/USDT", "PEPE", 1000, 4_100_000_000_000_i64,
                15_424_200, 0.000_003_762, 61_200_000, 10.95, 1.21, null, null, null, -0.35, null,
                null, null, 402_000, 388_000, true]],
        })
    }

    fn state(reply: &Value, updated_at_ms: f64) -> QueryState<Recorded> {
        QueryState {
            data: Some(Rc::new(Recorded::read(reply).unwrap())),
            updated_at_ms: Some(updated_at_ms),
            ..QueryState::default()
        }
    }

    #[test]
    fn a_reply_is_read_by_its_columns_names() {
        let recorded = Recorded::read(&example()).unwrap();
        let pepe = recorded.market(PEPE).unwrap();
        assert_eq!(
            (pepe.exchange.as_str(), pepe.coin.as_str(), pepe.coin_units),
            ("bybit", "PEPE", Some(1000.0))
        );
        assert_eq!(pepe.oi_usd, Some(15_424_200.0));
        assert_eq!(pepe.funding_apr, Some(10.95));
        assert_eq!(
            (pepe.bids_usd, pepe.depth_complete),
            (Some(402_000.0), Some(true))
        );
        // Percent, as fractions.
        assert!((pepe.interest[0].unwrap() - 0.0121).abs() < 1e-12);
        assert!((pepe.price[0].unwrap() + 0.0035).abs() < 1e-12);

        // Columns in another order, with some missing and one unknown; a
        // figure of the wrong type is none, and a row of no market is none.
        let other = json!({
            "columns": ["mood", "oi24h", "marketId", "oiUsd", "exchange"],
            "rows": [[1, -2.0, "a", "much", "nado"], [1, 5.0, null, 3, "nado"], "b"],
        });
        let recorded = Recorded::read(&other).unwrap();
        assert_eq!(recorded.markets.len(), 1);
        let market = recorded.market("a").unwrap();
        assert_eq!(market.interest, [None, None, Some(-0.02), None]);
        assert_eq!((market.oi_usd, market.price), (None, [None; 4]));
        for broken in [json!({}), json!({ "columns": [] }), json!({ "rows": [] })] {
            assert!(Recorded::read(&broken).is_err());
        }
    }

    #[test]
    fn a_missing_change_says_why() {
        let recorded = Recorded::read(&example()).unwrap();
        let pepe = recorded.market(PEPE).unwrap();
        let change = |span: Span| recorded.interest(pepe, span, NOW);
        assert!(change(Span::Hour).is_ok());
        assert_eq!(
            change(Span::Day),
            Err(Missing::Until(1_798_416_000_000.0)),
            "the recorder has not run for a day"
        );
        // Past that time the market itself has none from then.
        let later = 1_798_416_000_000.0;
        assert_eq!(
            (
                recorded.interest(pepe, Span::Day, later),
                recorded.price(pepe, Span::Day, later)
            ),
            (Err(Missing::Unmeasured), Err(Missing::Unmeasured))
        );
        // Without open interest now, that is what is missing, whatever was
        // recorded before.
        let unread = RecordedMarket {
            oi_coins: None,
            oi_usd: None,
            interest: [None; 4],
            ..pepe.clone()
        };
        assert_eq!(
            recorded.interest(&unread, Span::Hour, NOW),
            Err(Missing::NoInterest)
        );
        assert!(recorded.price(&unread, Span::Hour, NOW).is_ok());
        let date = |at: f64| format!("t{at}");
        assert_eq!(
            Missing::Until(5.0).why(Span::Day, date),
            "24h changes from t5: the markets have not been recorded that long yet."
        );
    }

    #[test]
    fn no_old_reply_stands_for_now() {
        let loading = QueryState::default();
        assert_eq!(answer(&loading, NOW), Ok(None));
        let mut held = state(&example(), NOW);
        assert!(answer(&held, NOW + 60_000.0).unwrap().is_some());
        // One failure does not take it away, minutes of them do.
        held.error = Some(ApiError::network("offline"));
        assert!(answer(&held, NOW + 90_000.0).unwrap().is_some());
        assert!(matches!(
            answer(&held, NOW + 200_000.0),
            Err(Missing::Failed(_))
        ));
        // One come back to after minutes is asked for again, and is on its
        // way until that answers; nobody stopped recording.
        held.error = None;
        held.fetching = true;
        assert_eq!(answer(&held, NOW + 200_000.0), Ok(None));
        assert!(answer(&held, NOW + 60_000.0).unwrap().is_some());
        let mut stopped = example();
        stopped["stale"] = json!(true);
        assert_eq!(
            answer(&state(&stopped, NOW), NOW),
            Err(Missing::Stale(Some(1_798_340_820_000.0)))
        );
        // What each server without a recorder answers.
        let failed = |status: u16, code: &str| {
            let error = ApiError::api(Some(status), code, "no");
            let state = QueryState {
                error: Some(error),
                ..QueryState::default()
            };
            answer(&state, NOW).unwrap_err()
        };
        assert_eq!(failed(503, OFF), Missing::Off);
        assert_eq!(failed(404, "NOT_FOUND"), Missing::Unserved);
        assert_eq!(failed(503, "BUSY"), Missing::Failed("no".into()));
    }
}
