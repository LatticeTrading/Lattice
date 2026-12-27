//! Whose positions Ferris follows, and what they hold, through Ferris: the
//! large accounts of the exchanges that publish them, counted into a census.
//!
//! - `GET /v1/census` ([`Ferris::census_query`]): the exchanges counted, how
//!   far each count has come, and for each of its markets what part of the
//!   open interest it knows and which way that leans.
//! - `GET /v1/census/{exchange}/positions`
//!   ([`Ferris::census_positions_query`]): the positions themselves, of one
//!   market or of all, the largest first, with what is left out added up
//!   ([`Positions::rest`]).
//!
//! A market is named by the exchange's own id (`BTC` on Hyperliquid, `1` on
//! Lighter), which its row in the census gives ([`CensusVenue::of`]). Dollar
//! values are at the current mark, and shares are fractions of one side's
//! open interest (`0.30` is 30%).
//!
//! The replies are read leniently: a figure of the wrong type is none, a
//! position without a market or a size is left out, and only a reply without
//! its rows fails. A position's values are found by the names in `columns`,
//! so a column added between them moves nothing.

use std::time::Duration;

use serde_json::Value;

use super::{
    Ferris,
    reply::{encoded, number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched reply is asked again: Ferris answers from memory, and
/// reads the largest accounts again every few minutes.
const REFRESH: Duration = Duration::from_secs(60);

/// What part of a market's open interest is known, as fractions of one side
/// of it; none where the open interest is not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coverage {
    /// Every position followed.
    pub long: Option<f64>,
    pub short: Option<f64>,
    /// Those with a liquidation price.
    pub mapped_long: Option<f64>,
    pub mapped_short: Option<f64>,
}

impl Coverage {
    fn read(holder: &Value) -> Self {
        let read = |name: &str| number(holder.get("coverage")?, name);
        Self {
            long: read("long"),
            short: read("short"),
            mapped_long: read("mappedLong"),
            mapped_short: read("mappedShort"),
        }
    }
}

/// What some wallets hold each way, in dollars, and how many they are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub long: Option<f64>,
    pub short: Option<f64>,
    pub wallets: Option<f64>,
}

/// Which way the wallets followed lean.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lean {
    pub all: Held,
    /// Those that made money over the last 30 days. A wallet whose profit is
    /// not known is in [`Self::all`] alone.
    pub in_profit: Held,
}

impl Lean {
    fn read(holder: &Value) -> Self {
        let held = |name: &str| {
            let read = |figure: &str| number(holder.get("lean")?.get(name)?, figure);
            Held {
                long: read("long"),
                short: read("short"),
                wallets: read("wallets"),
            }
        };
        Self {
            all: held("all"),
            in_profit: held("inProfit30d"),
        }
    }
}

/// One market of an exchange, as counted.
#[derive(Clone, Debug, PartialEq)]
pub struct CensusMarket {
    /// The exchange's own id of it, which the other routes take.
    pub market: String,
    /// Its coin.
    pub base: String,
    pub mark_price: Option<f64>,
    /// One side of it, in dollars.
    pub open_interest: Option<f64>,
    pub coverage: Coverage,
    pub lean: Lean,
}

/// One exchange's count.
#[derive(Clone, Debug, PartialEq)]
pub struct CensusVenue {
    /// Its id.
    pub exchange: String,
    /// Its accounts have not all been read once: what there is grows.
    pub filling: bool,
    /// Nothing was read for half an hour.
    pub stale: bool,
    /// When Ferris last read an account, in Unix milliseconds, and when it
    /// read the one it has not read for the longest.
    pub fetched_ms: Option<f64>,
    pub oldest_read_ms: Option<f64>,
    /// How many wallets it follows.
    pub wallets: Option<f64>,
    /// Each wallet counted once over all its markets, which the markets'
    /// own can't be added up to.
    pub lean: Lean,
    pub markets: Vec<CensusMarket>,
}

/// The coin `name` is of, without what an exchange counts it in: `PEPE` for
/// `1000PEPE` and `kPEPE`.
pub fn coin(name: &str) -> &str {
    let starts = |rest: &str| rest.starts_with(|c: char| c.is_ascii_uppercase());
    let thousands = ["1000000", "100000", "10000", "1000", "1M"].into_iter();
    thousands
        .filter_map(|count| name.strip_prefix(count))
        .chain(name.strip_prefix('k'))
        .find(|rest| starts(rest))
        .unwrap_or(name)
}

/// Whether `one` and `other` name the same coin, however each counts it.
pub fn same_coin(one: &str, other: &str) -> bool {
    coin(one).eq_ignore_ascii_case(coin(other))
}

impl CensusVenue {
    fn read(venue: &Value) -> Option<Self> {
        let market = |market: &Value| {
            Some(CensusMarket {
                market: string(market, "market")?,
                base: string(market, "base")?,
                mark_price: number(market, "markPrice"),
                open_interest: number(market, "openInterest"),
                coverage: Coverage::read(market),
                lean: Lean::read(market),
            })
        };
        let markets = venue.get("markets").and_then(Value::as_array);
        Some(Self {
            exchange: string(venue, "exchange")?,
            filling: string(venue, "state").is_some_and(|state| state == "filling"),
            stale: stale(venue),
            fetched_ms: number(venue, "fetchedAt"),
            oldest_read_ms: number(venue, "oldestReadAt"),
            wallets: number(venue, "wallets"),
            lean: Lean::read(venue),
            markets: markets.into_iter().flatten().filter_map(market).collect(),
        })
    }

    /// Its market in `asset`: the one it calls so, else the one of the same
    /// coin.
    pub fn of(&self, asset: &str) -> Option<&CensusMarket> {
        let find = |fits: &dyn Fn(&CensusMarket) -> bool| {
            let mut markets = self.markets.iter();
            markets.find(|market| fits(market))
        };
        find(&|market| market.base.eq_ignore_ascii_case(asset))
            .or_else(|| find(&|market| same_coin(&market.base, asset)))
    }
}

/// Every exchange's count.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Census {
    pub venues: Vec<CensusVenue>,
}

impl Census {
    /// The counts in `reply`; an error when it lists no exchanges.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let venues = reply
            .get("venues")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no exchanges"))?;
        Ok(Self {
            venues: venues.iter().filter_map(CensusVenue::read).collect(),
        })
    }

    /// The count of `exchange`, when Ferris counts it.
    pub fn venue(&self, exchange: &str) -> Option<&CensusVenue> {
        self.venues.iter().find(|venue| venue.exchange == exchange)
    }
}

/// The price a position is liquidated at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Liquidation {
    At(f64),
    /// The exchange says there is none.
    None,
    /// Not read: Lighter's is read of its 500 largest accounts alone.
    NotRead,
}

/// One wallet's position in one market.
#[derive(Clone, Debug, PartialEq)]
pub struct CensusPosition {
    /// The exchange's own id of its market.
    pub market: String,
    /// None on Lighter until Ferris learned it.
    pub address: Option<String>,
    /// Lighter's number of the account; none elsewhere.
    pub account_id: Option<u64>,
    /// What the wallet calls itself in public.
    pub name: Option<String>,
    pub account_value: Option<f64>,
    /// What it made over the last 30 days, in dollars.
    pub pnl_30d: Option<f64>,
    /// In the base asset, below zero for a short.
    pub size: f64,
    pub entry_price: Option<f64>,
    pub liquidation: Liquidation,
    pub leverage: Option<f64>,
    /// Whether the whole account backs it, rather than its own margin.
    pub cross: Option<bool>,
    /// When it was read, in Unix milliseconds.
    pub read_ms: Option<f64>,
}

/// The positions a reply left out, added up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rest {
    pub long: f64,
    pub short: f64,
    /// How many they are.
    pub positions: f64,
}

/// The positions followed on one exchange.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Positions {
    /// Whether the market asked about is followed at all.
    pub tracked: bool,
    /// The market's, none when all were asked about.
    pub mark_price: Option<f64>,
    pub coverage: Coverage,
    /// The largest first.
    pub positions: Vec<CensusPosition>,
    pub rest: Rest,
    /// When Ferris last read an account, in Unix milliseconds.
    pub fetched_ms: Option<f64>,
    /// Nothing was read for half an hour.
    pub stale: bool,
}

/// Where each value of a position is in its row.
struct Columns(Vec<String>);

impl Columns {
    fn cell<'a>(&self, row: &'a [Value], name: &str) -> Option<&'a Value> {
        row.get(self.0.iter().position(|column| column == name)?)
    }

    fn position(&self, row: &Value) -> Option<CensusPosition> {
        let row = row.as_array()?;
        let cell = |name: &str| self.cell(row, name);
        let figure = |name: &str| cell(name)?.as_f64().filter(|figure| figure.is_finite());
        let word = |name: &str| {
            let text = cell(name)?.as_str()?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let price = figure("liquidationPrice").filter(|price| *price > 0.0);
        let liquidation = match (word("liquidation").as_deref(), price) {
            (Some("price"), Some(price)) => Liquidation::At(price),
            (Some("none"), _) => Liquidation::None,
            _ => Liquidation::NotRead,
        };
        Some(CensusPosition {
            market: word("market")?,
            address: word("address"),
            account_id: cell("accountId").and_then(Value::as_u64),
            name: word("name"),
            account_value: figure("accountValue"),
            pnl_30d: figure("pnl30d"),
            size: figure("size").filter(|size| *size != 0.0)?,
            entry_price: figure("entryPrice"),
            liquidation,
            leverage: figure("leverage"),
            cross: word("marginMode").map(|mode| mode == "cross"),
            read_ms: figure("readAt"),
        })
    }
}

impl Positions {
    /// The positions in `reply`; an error when it has no rows, or does not
    /// say what they hold.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let list = |name: &str| {
            let list = reply.get(name).and_then(Value::as_array);
            list.ok_or_else(|| ApiError::invalid_response(format!("the reply has no {name}")))
        };
        let columns = Columns(
            list("columns")?
                .iter()
                .map(|name| name.as_str().unwrap_or_default().to_owned())
                .collect(),
        );
        let rest = reply.get("rest").unwrap_or(&Value::Null);
        let left = |name: &str| number(rest, name).unwrap_or(0.0);
        Ok(Self {
            tracked: reply.get("tracked").and_then(Value::as_bool) != Some(false),
            mark_price: number(reply, "markPrice").filter(|price| *price > 0.0),
            coverage: Coverage::read(reply),
            positions: list("positions")?
                .iter()
                .filter_map(|row| columns.position(row))
                .collect(),
            rest: Rest {
                long: left("long"),
                short: left("short"),
                positions: left("positions"),
            },
            fetched_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
        })
    }

    /// When the newest of them was read, in Unix milliseconds: all of them
    /// are that old, or older. With none, when Ferris last read any.
    pub fn newest_ms(&self) -> Option<f64> {
        let read = self.positions.iter().filter_map(|held| held.read_ms);
        read.reduce(f64::max).or(self.fetched_ms)
    }
}

impl Ferris {
    /// Every exchange's count: one request shared by everything showing it.
    pub fn census_query(&self) -> QuerySpec<Census> {
        let path = "/v1/census";
        self.get_query(format!("ferris:{path}"), Ok(path.to_owned()), Census::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: String::new(),
                name: "Census of wallets".to_owned(),
                detail: "How much of the open interest is known".to_owned(),
            })
    }

    /// The positions followed on `exchange` in `market`, its own id of one,
    /// or in all of them: those worth `min_notional` dollars or more (what
    /// Ferris takes without one: 10,000), as many as Ferris lists. One
    /// request shared by everything showing them.
    pub fn census_positions_query(
        &self,
        exchange: &str,
        market: Option<&str>,
        min_notional: Option<u32>,
    ) -> QuerySpec<Positions> {
        let mut query = Vec::new();
        if let Some(market) = market {
            query.push(format!("market={}", encoded(market)));
        }
        if let Some(least) = min_notional {
            query.push(format!("minNotional={least}"));
        }
        let mut path = format!("/v1/census/{}/positions", encoded(exchange));
        if !query.is_empty() {
            path = format!("{path}?{}", query.join("&"));
        }
        self.get_query(format!("ferris:{path}"), Ok(path), Positions::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: exchange.to_owned(),
                name: "Wallets' positions".to_owned(),
                detail: market.map_or_else(
                    || "In every market".to_owned(),
                    |market| format!("In market {market}"),
                ),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The contract's example, with a Lighter that is still being read and
    /// members that are none.
    fn census() -> Value {
        json!({
            "venues": [
                {
                    "exchange": "hyperliquid", "fetchedAt": 1_798_344_600_000_u64, "stale": false,
                    "state": "ready", "wallets": 2191, "oldestReadAt": 1_798_342_200_000_u64,
                    "lean": {
                        "all": { "long": 5.1e9, "short": 5.3e9, "wallets": 2191 },
                        "inProfit30d": { "long": 2.9e9, "short": 2.1e9, "wallets": 1012 },
                    },
                    "markets": [
                        {
                            "market": "BTC", "base": "BTC", "markPrice": 49_300.0,
                            "openInterest": 1_261_500_000.0,
                            "coverage": { "long": 0.30, "short": 0.35, "mappedLong": 0.27,
                                          "mappedShort": 0.29 },
                            "lean": { "all": { "long": 378_450_000.0, "short": 441_525_000.0,
                                               "wallets": 640 } },
                        },
                        { "market": "kPEPE", "base": "kPEPE", "coverage": null },
                        { "market": "nameless" },
                    ],
                },
                { "exchange": "lighterxyz", "state": "filling", "stale": true, "markets": [
                    { "market": "1", "base": "BTC", "coverage": { "long": 0.34, "short": "0.3" } },
                    { "market": "24", "base": "1000PEPE" },
                    { "market": "25", "base": "PEPE" },
                ] },
                { "state": "ready" },
            ],
            "hyperliquidWeight": { "lastMinute": 812, "census": 236, "limit": 1200 },
        })
    }

    #[test]
    fn a_census_finds_an_exchanges_market_by_its_coin() {
        let census = Census::read(&census()).unwrap();
        assert_eq!(census.venues.len(), 2);
        let hyperliquid = census.venue("hyperliquid").unwrap();
        assert!(!hyperliquid.filling && !hyperliquid.stale);
        assert_eq!(hyperliquid.lean.in_profit.wallets, Some(1012.0));
        let btc = hyperliquid.of("btc").unwrap();
        assert_eq!(
            (btc.market.as_str(), btc.mark_price),
            ("BTC", Some(49_300.0))
        );
        assert_eq!(btc.coverage.mapped_short, Some(0.29));
        assert_eq!(btc.lean.all.long, Some(378_450_000.0));
        // What was not said is not known.
        assert_eq!(btc.lean.in_profit, Held::default());

        let lighter = census.venue("lighterxyz").unwrap();
        assert!(lighter.filling && lighter.stale);
        let btc = lighter.of("BTC").unwrap();
        assert_eq!(
            (btc.market.as_str(), btc.coverage.long, btc.coverage.short),
            ("1", Some(0.34), None)
        );
        // A coin counted in thousands is the same coin, unless the exchange
        // lists the very one.
        let of = |venue: &CensusVenue, asset: &str| venue.of(asset).map(|m| m.market.clone());
        assert_eq!(of(hyperliquid, "1000PEPE").as_deref(), Some("kPEPE"));
        assert_eq!(of(lighter, "kPEPE").as_deref(), Some("24"));
        assert_eq!(of(lighter, "PEPE").as_deref(), Some("25"));
        assert_eq!(of(lighter, "DOGE"), None);
        assert_eq!(census.venue("jupiter"), None);
        assert!(Census::read(&json!({ "venues": null })).is_err());
    }

    #[test]
    fn a_coin_is_told_from_what_it_is_counted_in() {
        for (name, is) in [
            ("1000PEPE", "PEPE"),
            ("1000000MOG", "MOG"),
            ("1MBABYDOGE", "BABYDOGE"),
            ("kSHIB", "SHIB"),
            ("BTC", "BTC"),
            ("1INCH", "1INCH"),
            ("KAS", "KAS"),
            ("k", "k"),
            ("1000", "1000"),
            ("xyz:TSLA", "xyz:TSLA"),
        ] {
            assert_eq!(coin(name), is, "{name}");
        }
    }

    #[test]
    fn positions_are_read_by_their_columns_names() {
        let whale = "0x0400ad96331e0a3d41e75a1d7950b93e466d1173";
        // The contract's example, with a column nobody knows yet, and rows
        // that lack something.
        let mut reply = json!({
            "exchange": "hyperliquid", "fetchedAt": 1_798_344_600_000_u64, "stale": false,
            "market": "BTC", "tracked": true, "markPrice": 49_300.0,
            "coverage": { "long": 0.30, "short": 0.35, "mappedLong": 0.27, "mappedShort": 0.29 },
            "columns": ["market", "new", "address", "accountId", "name", "accountValue", "pnl30d",
                        "size", "entryPrice", "liquidationPrice", "liquidation", "leverage",
                        "marginMode", "readAt"],
            "positions": [
                ["BTC", 7, whale, null, null, 8_638_253.19, 412_000.5, -418.835_99, 49_361.3,
                 112_438.79, "price", 20, "cross", 1_798_344_310_000_u64],
                ["BTC", 7, null, 281, "Vault", null, null, 3.0, null, null, "none", 5, "isolated",
                 1_798_344_300_000_u64],
                ["BTC", 7, null, 282, null, null, null, 2.0, null, null, "notRead"],
                ["BTC", 7, null, 283, null, null, null, 1.0, null, null, "price"],
                ["BTC", 7, null, 284, null, null, null, 0.0, null, null, "none"],
                [null, 7, null, 285, null, null, null, 1.0],
            ],
            "rest": { "long": 1_250_000.0, "short": 940_000.0, "positions": 812 },
        });
        let read = Positions::read(&reply).unwrap();
        assert!(read.tracked && !read.stale);
        assert_eq!(read.positions.len(), 4);
        let first = &read.positions[0];
        assert_eq!(first.address.as_deref(), Some(whale));
        assert_eq!((first.size, first.cross), (-418.835_99, Some(true)));
        assert_eq!(first.liquidation, Liquidation::At(112_438.79));
        assert_eq!(first.pnl_30d, Some(412_000.5));
        let second = &read.positions[1];
        assert_eq!(
            (second.account_id, second.name.as_deref(), second.pnl_30d),
            (Some(281), Some("Vault"), None)
        );
        assert_eq!(second.liquidation, Liquidation::None);
        assert_eq!(second.cross, Some(false));
        // One said to have a price without giving it has none that is known.
        for unread in &read.positions[2..] {
            assert_eq!(unread.liquidation, Liquidation::NotRead);
        }
        assert_eq!((read.rest.long, read.rest.positions), (1_250_000.0, 812.0));
        assert_eq!(read.newest_ms(), Some(1_798_344_310_000.0));

        reply["tracked"] = json!(false);
        reply["positions"] = json!([]);
        let read = Positions::read(&reply).unwrap();
        assert!(!read.tracked);
        assert_eq!(read.newest_ms(), Some(1_798_344_600_000.0));
        for part in ["columns", "positions"] {
            let mut without = reply.clone();
            without.as_object_mut().unwrap().remove(part);
            assert!(Positions::read(&without).is_err(), "{part}");
        }
    }
}
