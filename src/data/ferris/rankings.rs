//! Hyperliquid's wallets and vaults ranked by what they earn, through
//! Ferris, which keeps Hyperliquid's two files of them (every wallet of its
//! leaderboard, every vault: 40 and 14 MB) and answers a few hundred rows.
//!
//! - `GET /v1/hyperliquid/traders` ([`Traders`]): wallets with what they are
//!   worth, and what they made and traded over a [`Period`];
//! - `GET /v1/hyperliquid/vaults` ([`Vaults`]): open vaults with what is in
//!   them, their yearly return and what they made over the period;
//! - `GET /v1/hyperliquid/names` ([`PublicNames`]): what the wallets of the
//!   leaderboard that chose a name, and the open vaults, are called.
//!
//! Ferris orders the whole list and sends the first [`LIMIT`] rows of it, so
//! another order is another request ([`Ranking`]): the rows held are the
//! top of one order only. `total` counts every match.
//!
//! Ferris keeps the files for 30 minutes, so a watched list is asked again
//! every ten ([`REFRESH`]). Rates are fractions (`0.12` is 12%). A reply is
//! read leniently: a row without an address is left out, a figure of the
//! wrong type is no figure, and only a reply without its list fails.

use std::{collections::HashMap, time::Duration};

use serde_json::Value;

use super::{
    Credit, Ferris,
    reply::{Site, number, string},
};
use crate::data::{
    net::{ApiError, QuerySpec, Subject, Watch},
    portfolio::{Period, evm_address},
};

/// How often a watched list is asked again, and how soon after a failure.
pub const REFRESH: Duration = Duration::from_secs(10 * 60);
const RETRY: Duration = Duration::from_secs(60);
/// The same of the names, which hardly change.
const NAMES_REFRESH: Duration = Duration::from_secs(6 * 60 * 60);
const NAMES_RETRY: Duration = Duration::from_secs(10 * 60);
/// The most rows asked for: what Ferris sends unless told otherwise.
pub const LIMIT: u32 = 500;
/// The exchange every wallet of the lists trades on, by its id.
pub const VENUE: &str = "hyperliquid";
/// The site the lists are credited to, and where a view sends its reader
/// when a reply names no page of its own.
pub const SOURCE_URL: &str = "https://app.hyperliquid.xyz";
pub(super) const SITE: Site = Site {
    within: SOURCE_URL,
    home: SOURCE_URL,
};

/// What Ferris calls a period.
const fn period_id(period: Period) -> &'static str {
    match period {
        Period::Day => "day",
        Period::Week => "week",
        Period::Month => "month",
        Period::AllTime => "allTime",
    }
}

/// The part of a list asked for: the top of one order of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranking {
    /// What the gains and the volume are of.
    pub period: Period,
    /// What the list is ordered by, as its route calls it (`roi`).
    pub sort: &'static str,
    /// The smallest first.
    pub ascending: bool,
    /// The least a row is worth, in US dollars: its account's value, or
    /// what is in the vault.
    pub least: u32,
    /// Part of a name or an address; nothing for every row.
    pub search: String,
}

/// A list Ferris ranks.
pub trait Ranked: Sized + 'static {
    /// The last part of its route.
    const ROUTE: &'static str;
    /// What the route calls [`Ranking::least`].
    const LEAST: &'static str;
    /// What the connection panel calls it.
    const NAME: &'static str;

    /// The list in `reply`; an error when it holds none.
    fn read(reply: &Value) -> Result<Self, ApiError>;

    /// What its gains are of, as the reply says.
    fn period(&self) -> Option<Period>;
}

impl Ranking {
    /// The path and query of the list `L`, members in one order, so equal
    /// rankings make equal requests.
    pub fn path<L: Ranked>(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("period", period_id(self.period));
        query.append_pair("sort", self.sort);
        query.append_pair("order", if self.ascending { "asc" } else { "desc" });
        if self.least > 0 {
            query.append_pair(L::LEAST, &self.least.to_string());
        }
        let search = self.search.trim();
        if !search.is_empty() {
            query.append_pair("search", search);
        }
        query.append_pair("limit", &LIMIT.to_string());
        format!("/v1/hyperliquid/{}?{}", L::ROUTE, query.finish())
    }
}

/// What a reply says of its list besides the rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    /// How many rows match, of which these are the first.
    pub total: usize,
    /// How many wallets Ferris left out because their profit did not come
    /// from trading: it is more than all they traded in the period, so it
    /// is coins they hold.
    pub holders_left_out: usize,
    pub period: Option<Period>,
    pub credit: Credit,
}

/// The rows `reply` holds as `name`, each read by `row`, and what it says
/// of them.
fn listed<R>(
    reply: &Value,
    name: &str,
    row: fn(&Value) -> Option<R>,
) -> Result<(Vec<R>, Head), ApiError> {
    let rows = reply
        .get(name)
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::invalid_response(format!("the reply lists no {name}")))?;
    let rows: Vec<R> = rows.iter().filter_map(row).collect();
    let count = |name| usize::try_from(reply.get(name)?.as_u64()?).ok();
    let period = reply.get("period").and_then(Value::as_str);
    let head = Head {
        total: count("total").unwrap_or(rows.len()).max(rows.len()),
        holders_left_out: count("holdersLeftOut").unwrap_or_default(),
        period: period.and_then(|id| Period::ALL.into_iter().find(|p| period_id(*p) == id)),
        credit: Credit::read(reply, &SITE),
    };
    Ok((rows, head))
}

/// The address `value` holds as `name`, in lower case.
fn address(value: &Value, name: &str) -> Option<String> {
    evm_address(&string(value, name)?)
}

/// A wallet and what it earned.
#[derive(Clone, Debug, PartialEq)]
pub struct Trader {
    pub address: String,
    /// The name it chose for itself.
    pub name: Option<String>,
    /// In US dollars, as every figure but the return.
    pub account_value: Option<f64>,
    pub pnl: Option<f64>,
    /// What it made over what it had, as a fraction.
    pub roi: Option<f64>,
    pub volume: Option<f64>,
}

impl Trader {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            address: address(value, "address")?,
            name: string(value, "name"),
            account_value: number(value, "accountValue"),
            pnl: number(value, "pnl"),
            roi: number(value, "roi"),
            volume: number(value, "volume"),
        })
    }
}

/// Wallets, in the order asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traders {
    pub traders: Vec<Trader>,
    pub head: Head,
}

impl Ranked for Traders {
    const ROUTE: &'static str = "traders";
    const LEAST: &'static str = "minAccountValue";
    const NAME: &'static str = "Hyperliquid traders";

    fn read(reply: &Value) -> Result<Self, ApiError> {
        let (traders, head) = listed(reply, "traders", Trader::read)?;
        Ok(Self { traders, head })
    }

    fn period(&self) -> Option<Period> {
        self.head.period
    }
}

/// A vault and what it earned.
#[derive(Clone, Debug, PartialEq)]
pub struct Vault {
    pub address: String,
    pub name: Option<String>,
    /// The wallet that runs it.
    pub leader: Option<String>,
    /// It is part of another vault, whose [`Self::tvl`] counts its money.
    pub child: bool,
    /// What is in it, in US dollars.
    pub tvl: Option<f64>,
    /// Its yearly return, as a fraction.
    pub apr: Option<f64>,
    pub pnl: Option<f64>,
    /// When it was made, in Unix milliseconds.
    pub created_ms: Option<f64>,
}

impl Vault {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            address: address(value, "address")?,
            name: string(value, "name"),
            leader: address(value, "leader"),
            child: string(value, "relationship").as_deref() == Some("child"),
            tvl: number(value, "tvl"),
            apr: number(value, "apr"),
            pnl: number(value, "pnl"),
            created_ms: number(value, "createdAt"),
        })
    }
}

/// Vaults, in the order asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vaults {
    pub vaults: Vec<Vault>,
    pub head: Head,
}

impl Ranked for Vaults {
    const ROUTE: &'static str = "vaults";
    const LEAST: &'static str = "minTvl";
    const NAME: &'static str = "Hyperliquid vaults";

    fn read(reply: &Value) -> Result<Self, ApiError> {
        let (vaults, head) = listed(reply, "vaults", Vault::read)?;
        Ok(Self { vaults, head })
    }

    fn period(&self) -> Option<Period> {
        self.head.period
    }
}

/// The name somebody gave an address in public.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicName {
    pub name: String,
    /// It is a vault's, from its leader; else a wallet's own choice.
    pub vault: bool,
}

/// The names Hyperliquid's wallets and vaults go by in public, by address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PublicNames(HashMap<String, PublicName>);

impl PublicNames {
    /// The name `address` goes by, if it has one.
    pub fn get(&self, address: &str) -> Option<&PublicName> {
        self.0.get(address)
    }

    /// The names in `reply`: rows of an address, its name and its kind.
    fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("names")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no names"))?;
        let named = rows.iter().filter_map(|row| {
            let address = evm_address(row.get(0)?.as_str()?)?;
            let name = row.get(1)?.as_str()?.trim();
            let vault = row.get(2).and_then(Value::as_str) == Some("vault");
            (!name.is_empty()).then(|| {
                let name = name.to_owned();
                (address, PublicName { name, vault })
            })
        });
        Ok(Self(named.collect()))
    }
}

impl Ferris {
    /// Watches the names wallets and vaults go by in public: one request for
    /// the app, asked again every six hours.
    pub fn watch_public_names(&self) -> Watch<PublicNames> {
        const PATH: &str = "/v1/hyperliquid/names";
        let query = self
            .get_query(
                format!("ferris:{PATH}"),
                Ok(PATH.to_owned()),
                PublicNames::read,
            )
            .refresh_every(NAMES_REFRESH)
            .retry_within(NAMES_RETRY)
            .subject(Subject {
                exchange: VENUE.to_owned(),
                name: "Hyperliquid names".to_owned(),
                detail: "Wallets and vaults".to_owned(),
            });
        self.queries.watch(query)
    }

    /// Watches the top of the list `L` as `ranking` orders it: one request
    /// shared by everything showing the same, asked again every [`REFRESH`].
    pub fn watch_ranked<L: Ranked>(&self, ranking: &Ranking) -> Watch<L> {
        let path = ranking.path::<L>();
        let query: QuerySpec<L> = self
            .get_query(format!("ferris:{path}"), Ok(path), L::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .subject(Subject {
                exchange: VENUE.to_owned(),
                name: L::NAME.to_owned(),
                detail: format!(
                    "Top {LIMIT} by {} · {}",
                    ranking.sort,
                    period_id(ranking.period)
                ),
            });
        self.queries.watch(query)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_ranking_is_its_path_and_query() {
        let mut ranking = Ranking {
            period: Period::Month,
            sort: "pnl",
            ascending: false,
            least: 0,
            search: "  ".to_owned(),
        };
        assert_eq!(
            ranking.path::<Traders>(),
            "/v1/hyperliquid/traders?period=month&sort=pnl&order=desc&limit=500"
        );
        ranking = Ranking {
            period: Period::AllTime,
            sort: "createdAt",
            ascending: true,
            least: 10_000,
            search: "HLP & co".to_owned(),
        };
        assert_eq!(
            ranking.path::<Vaults>(),
            "/v1/hyperliquid/vaults?period=allTime&sort=createdAt&order=asc&minTvl=10000\
             &search=HLP+%26+co&limit=500"
        );
    }

    #[test]
    fn public_names_are_by_address_and_say_whose_choice_they_are() {
        let names = PublicNames::read(&json!({
            "columns": ["address", "name", "kind"],
            "names": [
                ["0x0123456789ABCDEF0123456789abcdef01234567", " Bobby ", "wallet"],
                ["0xdfc24b077bc1425ad1dea75bcb6f8158e10df303", "HLP", "vault"],
                ["0x00000000000000000000000000000000000000aa", "  ", "wallet"],
                ["bobby", "Bobby", "wallet"],
                ["0x00000000000000000000000000000000000000bb"],
            ],
        }))
        .unwrap();
        let named = |address: &str| names.get(address).map(|it| (it.name.as_str(), it.vault));
        assert_eq!(
            named("0x0123456789abcdef0123456789abcdef01234567"),
            Some(("Bobby", false))
        );
        assert_eq!(
            named("0xdfc24b077bc1425ad1dea75bcb6f8158e10df303"),
            Some(("HLP", true))
        );
        assert_eq!(names.0.len(), 2);
        assert!(PublicNames::read(&json!({})).is_err());
    }

    #[test]
    fn lists_read_leniently_and_a_figure_that_is_missing_is_none() {
        // The contract's examples, with rows that are no such.
        let traders = Traders::read(&json!({
            "source": "hyperliquid", "sourceUrl": "https://app.hyperliquid.xyz/leaderboard",
            "fetchedAt": 1_798_337_000_000_u64, "stale": true, "period": "month", "total": 48_854, "holdersLeftOut": 1_204,
            "traders": [
                { "address": "0x87F9cd15f5050a9283b8896300f7c8cf69ece2cf", "name": null,
                  "accountValue": 99_100_000.0, "pnl": 1_250_000.5, "roi": 0.0127,
                  "volume": 224_158_607.87 },
                { "address": "0x0123456789abcdef0123456789abcdef01234567", "name": " Bobby ",
                  "roi": "0.1", "volume": null },
                { "address": "bobby", "pnl": 1.0 },
                null,
            ],
        }))
        .unwrap();
        assert_eq!(traders.traders.len(), 2);
        let first = &traders.traders[0];
        // One spelling of an address, whatever the reply's.
        assert_eq!(first.address, "0x87f9cd15f5050a9283b8896300f7c8cf69ece2cf");
        assert_eq!((first.name.as_deref(), first.roi), (None, Some(0.0127)));
        let second = &traders.traders[1];
        assert_eq!(second.name.as_deref(), Some("Bobby"));
        assert_eq!((second.pnl, second.roi, second.volume), (None, None, None));
        let head = &traders.head;
        assert_eq!((head.total, head.period), (48_854, Some(Period::Month)));
        assert_eq!(head.holders_left_out, 1_204);
        assert!(head.credit.stale);
        assert_eq!(
            head.credit.source_url,
            "https://app.hyperliquid.xyz/leaderboard"
        );

        let vaults = Vaults::read(&json!({
            "sourceUrl": "https://evil.example/vaults",
            "vaults": [
                { "address": "0xdfc24b077bc1425ad1dea75bcb6f8158e10df303",
                  "name": "Hyperliquidity Provider (HLP)",
                  "leader": "0x0123456789abcdef0123456789abcdef01234567",
                  "relationship": "parent", "tvl": 139_443_239.35, "apr": 0.078,
                  "pnl": 1_160_000.0, "createdAt": 1_683_849_600_000_u64, "closed": false },
                { "address": "0x010461c14e146ac35fe42271bdc1134ee31c703a",
                  "relationship": "child" },
            ],
        }))
        .unwrap();
        assert_eq!(vaults.head.total, 2);
        assert_eq!(vaults.head.credit.source_url, SOURCE_URL);
        assert_eq!(vaults.vaults[0].created_ms, Some(1_683_849_600_000.0));
        assert!(!vaults.vaults[0].child && vaults.vaults[1].child);
        assert_eq!((vaults.vaults[1].tvl, vaults.vaults[1].apr), (None, None));

        assert!(Traders::read(&json!({ "vaults": [] })).is_err());
        assert!(Vaults::read(&json!({ "vaults": null })).is_err());
    }
}
