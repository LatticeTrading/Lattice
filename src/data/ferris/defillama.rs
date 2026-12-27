//! DefiLlama through Ferris: protocols and what is locked in them (TVL).
//!
//! Ferris proxies DefiLlama's free API behind a cached `GET` route and
//! projects its replies down to what a client shows; the app never asks
//! DefiLlama itself. One protocol's figures over time are series
//! ([`super::series`]).
//!
//! - `GET /v1/defillama/protocols` ([`Ferris::defillama_protocols_query`]):
//!   protocols by TVL, largest first, filtered by `category`, `chain`,
//!   `parent` and `search` and cut to `limit` rows (500 unless asked, 10,000
//!   at most); `total` counts every match. Rows are products: a parent
//!   (`hyperliquid`) is not a row, its children name it (`parentSlug`).
//!
//! The reply carries `source`, `sourceUrl`, `fetchedAt` and `stale` (`true`
//! while Ferris serves its last good copy because DefiLlama did not answer).
//! DefiLlama asks to be credited: a view of this data names it and opens
//! [`Credit::source_url`].
//!
//! Ferris keeps each reply for 30 minutes and DefiLlama recomputes TVL
//! hourly, so a watched request is asked again every ten minutes
//! ([`REFRESH`]) and never sooner. For a CEX, the "TVL" is the assets in the
//! exchange's known wallets ([`ProtocolRow::is_cex`]); a view names it so.
//!
//! Replies are read leniently, member by member: a figure of the wrong type is
//! no figure, a row without a slug or a name is left out, and only a reply
//! without its list fails.

use std::time::Duration;

use serde_json::Value;

use super::{
    Credit, Ferris,
    reply::{Site, number, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject, Watch};

/// How often a watched request is asked again.
pub const REFRESH: Duration = Duration::from_secs(10 * 60);
/// Where a view sends its reader when a reply names no page of its own.
pub const SOURCE_URL: &str = "https://defillama.com";
/// The site the data is credited to.
const SITE: Site = Site {
    within: SOURCE_URL,
    home: SOURCE_URL,
};
/// The category DefiLlama files centralized exchanges under.
const CEX: &str = "CEX";

/// Which protocols a list asks for. Each member left out asks for all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtocolFilter {
    /// DefiLlama's category, exactly (`Derivatives`, `Liquid Staking`).
    pub category: Option<String>,
    /// A chain the protocol is on (`Solana`).
    pub chain: Option<String>,
    /// The children of this parent slug (`hyperliquid`).
    pub parent: Option<String>,
    /// What its name, slug or symbol contains.
    pub search: Option<String>,
    /// The most rows wanted, 1 to 10,000; Ferris sends 500 without it.
    pub limit: Option<u32>,
}

/// What `member` asks for, when it asks for anything.
fn asked(member: &Option<String>) -> Option<&str> {
    member
        .as_deref()
        .map(str::trim)
        .filter(|asked| !asked.is_empty())
}

impl ProtocolFilter {
    /// The most rows wanted, as Ferris takes it.
    fn rows(&self) -> Option<u32> {
        self.limit.map(|limit| limit.clamp(1, 10_000))
    }

    /// The request's path and query: members in one order and only the
    /// ones set, so equal filters make equal requests.
    pub fn path(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        let members = [
            ("category", &self.category),
            ("chain", &self.chain),
            ("parent", &self.parent),
            ("search", &self.search),
        ];
        for (name, member) in members {
            if let Some(value) = asked(member) {
                query.append_pair(name, value);
            }
        }
        if let Some(limit) = self.rows() {
            query.append_pair("limit", &limit.to_string());
        }
        match query.finish() {
            query if query.is_empty() => "/v1/defillama/protocols".to_owned(),
            query => format!("/v1/defillama/protocols?{query}"),
        }
    }

    /// What the connection panel says is asked.
    fn detail(&self) -> String {
        let mut parts = vec![match self.rows() {
            Some(limit) => format!("Top {limit} by TVL"),
            None => "By TVL".to_owned(),
        }];
        let named = [&self.category, &self.chain, &self.parent];
        parts.extend(named.into_iter().filter_map(asked).map(str::to_owned));
        if let Some(search) = asked(&self.search) {
            parts.push(format!("\"{search}\""));
        }
        parts.join(" · ")
    }
}

/// A protocol list as Ferris last had it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Protocols {
    /// The rows, largest TVL first, the ones with none last.
    pub protocols: Vec<ProtocolRow>,
    /// How many protocols match the filter, of which these are the first.
    pub total: usize,
    pub credit: Credit,
}

impl Protocols {
    /// The list in `reply`; an error when it holds no list.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let rows = reply
            .get("protocols")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no protocols"))?;
        let protocols: Vec<ProtocolRow> = rows.iter().filter_map(ProtocolRow::read).collect();
        Ok(Self {
            total: reply
                .get("total")
                .and_then(Value::as_u64)
                .and_then(|total| usize::try_from(total).ok())
                .unwrap_or(protocols.len())
                .max(protocols.len()),
            protocols,
            credit: Credit::read(reply, &SITE),
        })
    }
}

/// One protocol of a list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProtocolRow {
    /// What DefiLlama's routes know it by (`hyperliquid-bridge`; a few
    /// hold more than letters, digits and dashes: `trade[xyz]`).
    pub slug: String,
    pub name: String,
    /// Its token's symbol, when it has a token.
    pub symbol: Option<String>,
    pub category: Option<String>,
    /// The chains it is on.
    pub chains: Vec<String>,
    /// Its TVL in US dollars; `None` for one listed for another measure
    /// only (its volume, its open interest).
    pub tvl: Option<f64>,
    /// How its TVL moved over the last hour, day and week, in percent.
    pub change_1h: Option<f64>,
    pub change_1d: Option<f64>,
    pub change_7d: Option<f64>,
    /// Its token's market capitalization in US dollars.
    pub mcap: Option<f64>,
    /// Its parent protocol's slug, when it is one product of several.
    pub parent_slug: Option<String>,
}

impl ProtocolRow {
    /// The row in `value`; `None` without a slug or a name.
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            slug: string(value, "slug")?,
            name: string(value, "name")?,
            symbol: string(value, "symbol"),
            category: string(value, "category"),
            chains: strings(value, "chains"),
            tvl: number(value, "tvl"),
            change_1h: number(value, "change1h"),
            change_1d: number(value, "change1d"),
            change_7d: number(value, "change7d"),
            mcap: number(value, "mcap"),
            parent_slug: string(value, "parentSlug"),
        })
    }

    /// Whether it is a centralized exchange, whose "TVL" is the assets in
    /// its known wallets.
    pub fn is_cex(&self) -> bool {
        self.category.as_deref() == Some(CEX)
    }

    /// Its token's market capitalization over its TVL; `None` without
    /// either, or with nothing locked.
    pub fn mcap_to_tvl(&self) -> Option<f64> {
        let (mcap, tvl) = (self.mcap?, self.tvl?);
        (tvl > 0.0).then(|| mcap / tvl)
    }
}

/// The texts of the list `value` holds as `name`.
fn strings(value: &Value, name: &str) -> Vec<String> {
    let items = value.get(name).and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

impl Ferris {
    /// The protocols `filter` asks for: shared by everything asking the
    /// same, and asked again every [`REFRESH`] while watched.
    pub fn defillama_protocols_query(&self, filter: &ProtocolFilter) -> QuerySpec<Protocols> {
        let path = filter.path();
        self.get_query(
            format!("ferris:defillama:{path}"),
            Ok(path),
            Protocols::read,
        )
        .refresh_every(REFRESH)
        .subject(Subject {
            exchange: String::new(),
            name: "DefiLlama protocols".to_owned(),
            detail: filter.detail(),
        })
    }

    /// Watches the protocols `filter` asks for.
    pub fn watch_defillama_protocols(&self, filter: &ProtocolFilter) -> Watch<Protocols> {
        self.queries.watch(self.defillama_protocols_query(filter))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_filter_asks_only_for_what_it_sets() {
        assert_eq!(ProtocolFilter::default().path(), "/v1/defillama/protocols");
        let filter = ProtocolFilter {
            category: Some("Liquid Staking".to_owned()),
            search: Some(" trade[xyz] ".to_owned()),
            chain: Some(String::new()),
            limit: Some(50_000),
            ..ProtocolFilter::default()
        };
        assert_eq!(
            filter.path(),
            "/v1/defillama/protocols?category=Liquid+Staking&search=trade%5Bxyz%5D&limit=10000"
        );
        assert_eq!(
            filter.detail(),
            "Top 10000 by TVL · Liquid Staking · \"trade[xyz]\""
        );
    }

    #[test]
    fn a_list_reads_leniently_and_keeps_what_it_can() {
        let list = Protocols::read(&json!({
            "source": "defillama",
            "sourceUrl": "https://defillama.com",
            "fetchedAt": 1_795_273_958_390_u64,
            "stale": true,
            "total": 9086,
            "protocols": [
                {
                    "slug": "binance-cex", "name": "Binance CEX", "symbol": "BNB",
                    "category": "CEX", "chains": ["Ethereum", "Bitcoin", 7],
                    "tvl": 108_117_746_518.96, "change1h": -1.23, "change1d": "n/a",
                    "change7d": -6.75, "mcap": null, "parentSlug": null,
                },
                { "slug": "hyperliquid-perps", "name": "Hyperliquid Perps", "tvl": null,
                  "mcap": 10.0, "parentSlug": "hyperliquid" },
                { "name": "No slug" },
                "not a row",
            ],
        }))
        .unwrap();
        assert_eq!((list.total, list.protocols.len()), (9086, 2));
        assert!(list.credit.stale);
        assert_eq!(list.credit.fetched_at_ms, Some(1_795_273_958_390.0));
        let binance = &list.protocols[0];
        assert!(binance.is_cex());
        assert_eq!(binance.chains, ["Ethereum", "Bitcoin"]);
        assert_eq!((binance.change_1h, binance.change_1d), (Some(-1.23), None));
        assert_eq!(binance.mcap_to_tvl(), None);
        let perps = &list.protocols[1];
        assert_eq!(perps.parent_slug.as_deref(), Some("hyperliquid"));
        assert_eq!((perps.tvl, perps.mcap_to_tvl()), (None, None));
        // No list at all is the only failure; a total below the rows is not kept.
        assert!(Protocols::read(&json!({ "total": 3 })).is_err());
        let short = Protocols::read(&json!({ "total": 0, "protocols": [
            { "slug": "a", "name": "A", "tvl": 4.0, "mcap": 2.0 },
        ] }))
        .unwrap();
        assert_eq!(short.total, 1);
        assert_eq!(short.protocols[0].mcap_to_tvl(), Some(0.5));
        assert_eq!(short.credit.source_url, SOURCE_URL);
    }
}
