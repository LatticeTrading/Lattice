//! What lending, staking and saving pay, from DefiLlama through Ferris.
//!
//! - `GET /v1/defillama/yields` ([`Ferris::yields_query`]): the rates worth
//!   holding against a perpetual's funding, some ninety of them, of BTC, ETH,
//!   SOL, HYPE and the dollar. Which ones is Ferris's to say.
//!
//! Rates are percent a year. DefiLlama gives them compounded (`apy`); Ferris
//! restates them without (`apr`), as funding is, and only those are to be set
//! beside it. A lending market's size is what is supplied to it.
//!
//! Ferris keeps the reply an hour. It is read leniently: a figure of the wrong
//! type is no figure, a row that does not say what it is or of what is left
//! out, and only a reply without its list fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris,
    reply::{Site, number, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched reply is asked for again, and after a failure.
const REFRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);
/// The page the rates are credited to.
pub const SOURCE_URL: &str = "https://defillama.com/yields";
const SITE: Site = Site {
    within: "https://defillama.com",
    home: SOURCE_URL,
};
/// What a rate on dollars is of.
pub const DOLLAR: &str = "USD";

/// How a rate is earned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The coin staked, as the token that stands for it.
    Staking,
    /// Lent in a market others borrow from.
    Lending,
    /// A dollar that pays its holder.
    Savings,
    /// Lent through a vault somebody manages.
    Vault,
}

impl Kind {
    fn read(name: &str) -> Option<Self> {
        Some(match name {
            "staking" => Self::Staking,
            "lending" => Self::Lending,
            "savings" => Self::Savings,
            "vault" => Self::Vault,
            _ => return None,
        })
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Staking => "Staking",
            Self::Lending => "Lending",
            Self::Savings => "Savings",
            Self::Vault => "Vault",
        }
    }
}

/// One place that pays a rate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Yield {
    pub id: String,
    /// The coin it is of, upper case; [`DOLLAR`] for any dollar.
    pub asset: String,
    pub kind: Option<Kind>,
    /// DefiLlama's name of the protocol (`aave-v3`).
    pub project: String,
    pub chain: Option<String>,
    /// What is supplied (`STETH`).
    pub symbol: Option<String>,
    /// What supplying pays, in percent a year: not compounded, compounded,
    /// and the part of the latter paid in the protocol's own token.
    pub apr: Option<f64>,
    pub apy: Option<f64>,
    pub apy_reward: Option<f64>,
    /// The mean of the last thirty days, compounded.
    pub apy_mean_30d: Option<f64>,
    /// What borrowing costs, not compounded and compounded; none where there
    /// is no borrowing, or the source does not say.
    pub borrow_apr: Option<f64>,
    pub borrow_apy: Option<f64>,
    /// What is supplied, in dollars.
    pub size_usd: Option<f64>,
}

impl Yield {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: string(value, "id")?,
            asset: string(value, "asset")?.to_ascii_uppercase(),
            project: string(value, "project")?,
            kind: string(value, "kind").and_then(|kind| Kind::read(&kind)),
            chain: string(value, "chain"),
            symbol: string(value, "symbol"),
            apr: number(value, "apr"),
            apy: number(value, "apy"),
            apy_reward: number(value, "apyReward"),
            apy_mean_30d: number(value, "apyMean30d"),
            borrow_apr: number(value, "borrowApr"),
            borrow_apy: number(value, "borrowApy"),
            size_usd: number(value, "sizeUsd"),
        })
    }
}

/// The rates as Ferris last had them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct YieldList {
    /// The highest supply rate first, those without one last.
    pub yields: Vec<Yield>,
    pub credit: Credit,
}

impl YieldList {
    /// The list in `reply`; an error when it holds none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("yields")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no rates"))?;
        let mut yields: Vec<Yield> = rows.iter().filter_map(Yield::read).collect();
        let rate = |row: &Yield| row.apr.unwrap_or(f64::NEG_INFINITY);
        yields.sort_by(|a, b| rate(b).total_cmp(&rate(a)));
        Ok(Self {
            yields,
            credit: Credit::read(reply, &SITE),
        })
    }
}

impl Ferris {
    /// Every rate: one request shared by everything showing any.
    pub fn yields_query(&self) -> QuerySpec<YieldList> {
        let path = "/v1/defillama/yields".to_owned();
        self.get_query("ferris:defillama:yields", Ok(path), YieldList::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .subject(Subject {
                exchange: String::new(),
                name: "DefiLlama yields".to_owned(),
                detail: "Lending, staking and savings rates".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_reads_leniently_the_highest_rate_first() {
        let list = YieldList::read(&json!({
            "source": "defillama",
            "sourceUrl": "https://defillama.com/yields",
            "fetchedAt": 1_798_344_000_000_u64,
            "stale": true,
            "yields": [
                { "id": "none", "asset": "BTC", "kind": "lending", "project": "aave-v4",
                  "apr": null, "sizeUsd": "much" },
                // The contract's example.
                { "id": "747c1d2a", "asset": "ETH", "kind": "staking", "project": "lido",
                  "chain": "Ethereum", "symbol": "STETH", "apy": 2.27104, "apyReward": null,
                  "apr": 2.2456, "apyMean30d": 2.78745, "borrowApy": null, "borrowApr": null,
                  "sizeUsd": 15_173_893_553_u64 },
                { "id": "new", "asset": "usd", "kind": "restaking", "project": "maple",
                  "apr": 4.77 },
                { "id": "nobody", "asset": "USD" },
                "not a row",
            ],
        }))
        .unwrap();
        let projects: Vec<&str> = list.yields.iter().map(|row| row.project.as_str()).collect();
        assert_eq!(projects, ["maple", "lido", "aave-v4"]);
        let [maple, lido, aave] = &list.yields[..] else {
            panic!("three rows");
        };
        // A kind that came later is not taken for another.
        assert_eq!((maple.asset.as_str(), maple.kind), (DOLLAR, None));
        assert_eq!(lido.kind, Some(Kind::Staking));
        assert_eq!((lido.apr, lido.apy), (Some(2.2456), Some(2.27104)));
        assert_eq!((lido.borrow_apr, lido.apy_reward), (None, None));
        assert_eq!((aave.apr, aave.size_usd), (None, None));
        assert!(list.credit.stale);
        assert_eq!(list.credit.source_url, SOURCE_URL);

        assert!(YieldList::read(&json!({ "yields": [] })).is_ok());
        assert!(YieldList::read(&json!({ "source": "defillama" })).is_err());
    }
}
