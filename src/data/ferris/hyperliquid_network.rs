//! Hyperliquid's own business through Ferris: `GET
//! /v1/hyperliquid/network` ([`Network`]). Ferris asks Hyperliquid for the
//! Assistance Fund, HYPE's supply, its staking and the listing auctions, and
//! DefiLlama for the revenue.
//!
//! Each part comes on its own: one whose source did not answer is `null`,
//! and the others stand. A part is read member by member, so a figure of the
//! wrong type is none, never zero; only a reply that names no part fails.
//!
//! Amounts of HYPE are whole coins and `aprPercent` is in percent (`2.15`).
//! Ferris keeps the auctions for two minutes and the rest for ten, so a
//! watched reply is asked again every two ([`REFRESH`]).

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris,
    rankings::{SITE, VENUE},
    reply::number,
};
use crate::data::net::{ApiError, Subject, Watch};

/// How often the watched figures are asked again.
pub const REFRESH: Duration = Duration::from_secs(120);

/// The Assistance Fund, which buys HYPE with the trading fees and keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistanceFund {
    /// The HYPE it holds.
    pub hype: Option<f64>,
    /// What Hyperliquid counts that to have cost, in US dollars.
    pub cost_usd: Option<f64>,
    /// What it bought HYPE for over 24 hours, in US dollars.
    pub bought_24h_usd: Option<f64>,
}

impl AssistanceFund {
    /// What a HYPE it holds cost on average, in US dollars.
    pub fn average_cost(&self) -> Option<f64> {
        let hype = self.hype.filter(|hype| *hype > 0.0)?;
        Some(self.cost_usd? / hype)
    }
}

/// How much HYPE there is.
#[derive(Clone, Debug, PartialEq)]
pub struct Supply {
    pub circulating: Option<f64>,
    pub total: Option<f64>,
}

/// The HYPE staked, and the validators it is staked with.
#[derive(Clone, Debug, PartialEq)]
pub struct Staking {
    pub hype: Option<f64>,
    /// What staking yields a year, in percent.
    pub apr_percent: Option<f64>,
    pub validators: Option<f64>,
    pub active: Option<f64>,
    pub jailed: Option<f64>,
}

/// What Hyperliquid earned, as DefiLlama counts it.
#[derive(Clone, Debug, PartialEq)]
pub struct Revenue {
    /// The start of the last full UTC day, in Unix milliseconds.
    pub day_ms: Option<f64>,
    /// What was earned that day, in US dollars.
    pub day_usd: Option<f64>,
    /// And over 30 days.
    pub days_30_usd: Option<f64>,
}

/// What an auction sells the right to list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuctionKind {
    Perp,
    Spot,
}

/// A listing auction, whose price falls until somebody pays it.
#[derive(Clone, Debug, PartialEq)]
pub struct Auction {
    pub kind: AuctionKind,
    /// When it ends if nobody buys, in Unix milliseconds.
    pub ends_ms: Option<f64>,
    /// The price it began at and the one when Ferris asked, in HYPE.
    pub start_hype: Option<f64>,
    pub current_hype: Option<f64>,
}

impl Auction {
    fn read(value: &Value) -> Option<Self> {
        let kind = match value.get("kind")?.as_str()? {
            "perp" => AuctionKind::Perp,
            "spot" => AuctionKind::Spot,
            _ => return None,
        };
        let ends = amount(value, "startedAt").zip(amount(value, "durationMs"));
        Some(Self {
            kind,
            ends_ms: ends.map(|(started, lasts)| started + lasts),
            start_hype: amount(value, "startHype"),
            current_hype: amount(value, "currentHype"),
        })
    }
}

/// Hyperliquid's business as Ferris last had it, each part `None` when its
/// source did not answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub fund: Option<AssistanceFund>,
    pub supply: Option<Supply>,
    pub staking: Option<Staking>,
    pub revenue: Option<Revenue>,
    pub auctions: Option<Vec<Auction>>,
    pub credit: Credit,
}

impl Network {
    /// The figures in `reply`; an error when it names none of their parts.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        const PARTS: [&str; 5] = ["assistanceFund", "supply", "staking", "revenue", "auctions"];
        if PARTS.iter().all(|part| reply.get(part).is_none()) {
            return Err(ApiError::invalid_response(
                "the reply holds no figures of Hyperliquid",
            ));
        }
        let part = |name: &str| reply.get(name).filter(|part| part.is_object());
        Ok(Self {
            fund: part("assistanceFund").map(|fund| AssistanceFund {
                hype: amount(fund, "hype"),
                cost_usd: amount(fund, "costUsd"),
                bought_24h_usd: amount(fund, "bought24hUsd"),
            }),
            supply: part("supply").map(|supply| Supply {
                circulating: amount(supply, "circulating"),
                total: amount(supply, "total"),
            }),
            staking: part("staking").map(|staking| Staking {
                hype: amount(staking, "hype"),
                apr_percent: amount(staking, "aprPercent"),
                validators: amount(staking, "validators"),
                active: amount(staking, "active"),
                jailed: amount(staking, "jailed"),
            }),
            revenue: part("revenue").map(|revenue| Revenue {
                day_ms: amount(revenue, "day"),
                day_usd: amount(revenue, "dayUsd"),
                days_30_usd: amount(revenue, "days30Usd"),
            }),
            auctions: reply
                .get("auctions")
                .and_then(Value::as_array)
                .map(|auctions| auctions.iter().filter_map(Auction::read).collect()),
            credit: Credit::read(reply, &SITE),
        })
    }

    /// The auction of `kind`.
    pub fn auction(&self, kind: AuctionKind) -> Option<&Auction> {
        let mut auctions = self.auctions.iter().flatten();
        auctions.find(|auction| auction.kind == kind)
    }
}

/// [`number`] for what is counted: one below zero is no figure.
fn amount(value: &Value, name: &str) -> Option<f64> {
    number(value, name).filter(|number| *number >= 0.0)
}

impl Ferris {
    /// Watches Hyperliquid's business: one request for every widget showing
    /// it, asked again every [`REFRESH`].
    pub fn watch_hyperliquid_network(&self) -> Watch<Network> {
        const PATH: &str = "/v1/hyperliquid/network";
        let query = self
            .get_query(format!("ferris:{PATH}"), Ok(PATH.to_owned()), Network::read)
            .refresh_every(REFRESH)
            .subject(Subject {
                exchange: VENUE.to_owned(),
                name: "Hyperliquid network".to_owned(),
                detail: "Fund, supply, staking, revenue and auctions".to_owned(),
            });
        self.queries.watch(query)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_part_is_read_on_its_own() {
        let network = Network::read(&json!({
            "sourceUrl": "https://app.hyperliquid.xyz", "fetchedAt": 1_798_344_000_000_u64,
            "assistanceFund": { "hype": 0, "costUsd": 5.0, "bought24hUsd": "much" },
            "supply": null,
            "revenue": 7,
            "auctions": [
                { "kind": "perp", "startedAt": 1000, "durationMs": 500, "currentHype": null },
                { "kind": "house", "startedAt": 1000 },
            ],
        }))
        .unwrap();
        let fund = network.fund.as_ref().unwrap();
        assert_eq!((fund.hype, fund.bought_24h_usd), (Some(0.0), None));
        // Nothing held cost nothing a coin that could be said.
        assert_eq!(fund.average_cost(), None);
        assert_eq!((&network.supply, &network.staking), (&None, &None));
        assert_eq!(network.revenue, None);
        let perp = network.auction(AuctionKind::Perp).unwrap();
        assert_eq!((perp.ends_ms, perp.current_hype), (Some(1500.0), None));
        assert_eq!(network.auction(AuctionKind::Spot), None);
        assert_eq!(network.credit.fetched_at_ms, Some(1_798_344_000_000.0));

        // Every part failed is still a reply; one of something else is not.
        assert!(Network::read(&json!({ "supply": null })).is_ok());
        assert!(Network::read(&json!({ "detail": "Not Found" })).is_err());
    }
}
