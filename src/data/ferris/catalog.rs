//! Market catalogs (`POST /v1/fetchMarkets`): every market an exchange
//! lists, one shared request per catalog scope (the old app's
//! `FerrisMarketsService` and `MarketSymbolService`).
//!
//! A scope is one request profile of one exchange (its venue's
//! [`catalog_profiles`](super::Venue::catalog_profiles)). Most exchanges
//! list every product in one reply (`{"params":{}}`); a few only list some
//! products unless asked for others by `category` (checked live
//! 2026-11-13):
//!
//! - Binance: `{}` is USDT-M perpetuals and futures; COIN-M is
//!   `{"category":"inverse"}`, spot `{"category":"spot"}`.
//! - Aster: `{}` is perpetuals; spot is `{"category":"spot"}`.
//! - Bybit and KuCoin list spot, perpetuals and futures with `{}`.
//!
//! Options are not asked for (Binance and Bybit list them under
//! `{"category":"option"}`, about 3,900): the catalog names an option only
//! by its pair (`BTC/USDT`), not its strike or expiry, so the picker could
//! not tell them apart, and the old app never offered them.
//!
//! [`catalog_scopes`] picks the scopes the capabilities' `fetchMarkets`
//! feature supports, for the products a caller can use;
//! [`super::Ferris::catalog_query`] is a scope's shared request (key
//! `ferris:fetchMarkets:` plus its canonical body), refreshed every minute
//! while markets are offered from it (the old cache went stale after 60s).
//! While it is only kept for whoever offers them next, it is
//! [`super::Ferris::resting_catalog_query`]: the same request, asked again
//! after three quarters of an hour or more, since exchanges list a few
//! markets a week and whoever looks has it asked again at once. A reply
//! becomes a [`Catalog`]: its active, routable markets as selections
//! ([`MarketSelection::from_catalog`]), each once. One that lists the
//! markets already held changes nothing.
//!
//! A market's trading fees ([`Fees`]) come with its row, and stay with the
//! [`CatalogMarket`]: a selection is saved in layouts, and a fee changes.
//!
//! A catalog is kept for the app's next run, as its selections and their
//! fees. One kept no longer ago than the request's interval is not asked for
//! at the launch; one from before fees were kept is not read, so that no fee
//! stays unknown for the hours a catalog rests.

use std::{collections::HashSet, rc::Rc, time::Duration};

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{
    Availability, Capabilities, Ferris, MarketSelection, MarketType, Operation, Product, Venue,
    protocol::{described, params_label},
    reply::number,
};
use crate::data::net::{ApiError, Kept, QuerySpec, Subject, canonical_json};

/// How long a catalog is fresh for whoever offers its markets, and how often
/// it is refetched meanwhile; and how soon one that failed is asked again,
/// offered or not.
pub const REFRESH: Duration = Duration::from_secs(60);
/// How long the first of the catalogs kept, but offered by nobody, waits to
/// be refetched; each other waits [`REST_STEP`] longer than the one before
/// it. All of them are asked for together when the app starts and whenever
/// somebody looks: apart like this, they are not again.
const REST: Duration = Duration::from_secs(45 * 60);
const REST_STEP: Duration = Duration::from_secs(60);

/// One catalog request: an exchange and the params of one of its listing
/// profiles, with the products it lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogScope {
    /// The exchange id, lower case.
    pub exchange: String,
    pub params: Map<String, Value>,
    /// The products asked for from this scope (those it lists that the
    /// exchange supports and the caller wants).
    pub products: Vec<Product>,
    /// The query key: the endpoint and the canonical body.
    pub key: String,
}

impl CatalogScope {
    fn new(exchange: &str, params: Map<String, Value>, products: Vec<Product>) -> Self {
        let mut scope = Self {
            exchange: exchange.to_owned(),
            params,
            products,
            key: String::new(),
        };
        scope.key = format!("ferris:fetchMarkets:{}", canonical_json(&scope.body()));
        scope
    }

    /// The request's body.
    fn body(&self) -> Value {
        json!({ "exchange": self.exchange, "params": self.params })
    }

    /// Its deadline ([`Venue::catalog_timeout`]).
    fn timeout(&self) -> Duration {
        Venue::of(&self.exchange).catalog_timeout
    }
}

impl Ferris {
    /// The market catalog of `scope`, to offer its markets: one shared
    /// request per scope, refetched every minute while watched.
    pub fn catalog_query(&self, scope: &CatalogScope) -> QuerySpec<Catalog> {
        let exchange = scope.exchange.clone();
        self.post_query(
            scope.key.clone(),
            Operation::FetchMarkets,
            &scope.body(),
            scope.timeout(),
            REFRESH,
            move |payload: Value| parse(&payload, &exchange),
        )
        .subject(Subject {
            exchange: scope.exchange.clone(),
            name: "All markets".to_owned(),
            detail: described(["Market catalog".to_owned(), params_label(&scope.params)]),
        })
        .keep_equal()
        .kept_on(
            &self.shelf,
            self.shelved(&scope.key),
            Kept {
                write,
                read,
                make: |markets| Catalog {
                    markets: markets.into_iter().map(Rc::new).collect(),
                },
                for_its_interval: true,
            },
        )
    }

    /// The same request while the catalog is only kept, the `place`th of
    /// those that are: refetched rarely, one catalog after another, though a
    /// failed one is asked again as soon as an offered one.
    pub fn resting_catalog_query(&self, scope: &CatalogScope, place: usize) -> QuerySpec<Catalog> {
        let steps = u32::try_from(place).unwrap_or(u32::MAX);
        self.catalog_query(scope)
            .refresh_every(REST.saturating_add(REST_STEP.saturating_mul(steps)))
            .retry_within(REFRESH)
    }
}

/// The catalog scopes to ask for: of every exchange whose `fetchMarkets`
/// is supported (only `exchange` when given), each profile listing a
/// product the feature supports and `wanted(exchange, product)` accepts.
pub fn catalog_scopes(
    capabilities: &Capabilities,
    exchange: Option<&str>,
    wanted: impl Fn(&str, Product) -> bool,
) -> Vec<CatalogScope> {
    let mut scopes = Vec::new();
    for listed in &capabilities.exchanges {
        let id = listed.exchange.trim().to_ascii_lowercase();
        if exchange.is_some_and(|only| !only.trim().eq_ignore_ascii_case(&id)) {
            continue;
        }
        let Some(feature) = listed
            .features
            .snapshot
            .get(Operation::FetchMarkets.feature())
        else {
            continue;
        };
        if feature.availability(None) != Availability::Supported {
            continue;
        }
        for (category, products) in Venue::of(&id).catalog_profiles {
            let products: Vec<Product> = products
                .iter()
                .copied()
                .filter(|product| {
                    feature.supported_products.contains(product) && wanted(&id, *product)
                })
                .collect();
            if products.is_empty() {
                continue;
            }
            let mut params = Map::new();
            if let Some(category) = category {
                params.insert("category".into(), Value::from(*category));
            }
            scopes.push(CatalogScope::new(&id, params, products));
        }
    }
    scopes
}

/// One scope's markets, as the reply listed them.
#[derive(Debug, Default, PartialEq)]
pub struct Catalog {
    pub markets: Vec<Rc<CatalogMarket>>,
}

/// What an exchange charges to trade a market at its basic tier, in basis
/// points of what is traded. Zero is free; a side the exchange does not say
/// is none, and is never to be taken for free.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fees {
    /// Taking liquidity. Nothing below zero is believed.
    pub taker_bps: Option<f64>,
    /// Adding liquidity; below zero, a rebate.
    pub maker_bps: Option<f64>,
}

impl Fees {
    /// The fees of a catalog's `row`; none when it says nothing of them (a
    /// server from before it did).
    fn read(row: &Value) -> Option<Self> {
        let fees = row.get("fees").filter(|fees| fees.is_object())?;
        Some(Self {
            taker_bps: number(fees, "takerBps").filter(|bps| *bps >= 0.0),
            maker_bps: number(fees, "makerBps"),
        })
    }
}

/// A market a picker can offer: its selection and what finding and
/// showing it needs, worked out once per reply (the old app's
/// `DisplayMarket`).
#[derive(Debug)]
pub struct CatalogMarket {
    pub selection: MarketSelection,
    /// What trading it costs; none when the server did not say.
    pub fees: Option<Fees>,
    /// What tells it from the other choices: the catalog id for
    /// Hyperliquid (deployers can share a route), else where it routes
    /// ([`MarketSelection::route_key`]).
    pub key: String,
    /// `PERP USDT-M` ([`MarketSelection::tags`]).
    pub tags: String,
    /// `USDT-M` ([`MarketSelection::detail`]).
    pub detail: Option<String>,
    /// The pair, lower case.
    lower: String,
    /// The pair as search compares it ([`normalize_search`]).
    search: String,
    /// Where it sorts: the old app's `compareDisplayMarkets` (base, quote,
    /// type, detail, venue symbol), each ignoring case.
    order: [String; 5],
}

/// By the selection, which everything else is worked out from, and the fees.
impl PartialEq for CatalogMarket {
    fn eq(&self, other: &Self) -> bool {
        self.selection == other.selection && self.fees == other.fees
    }
}

impl CatalogMarket {
    fn new(selection: MarketSelection, fees: Option<Fees>) -> Self {
        let key = match &selection.market_id {
            Some(id) if Venue::of(&selection.exchange).catalog_keys_by_id => {
                format!("{}:{id}", selection.exchange)
            }
            _ => selection.route_key(),
        };
        let lower = selection.symbol.to_lowercase();
        let tags = selection.tags();
        let order = [
            selection.base.to_lowercase(),
            selection.quote.to_lowercase(),
            selection.kind.as_str().to_owned(),
            tags.to_lowercase(),
            selection.exchange_symbol.to_lowercase(),
        ];
        Self {
            key,
            detail: selection.detail(),
            tags,
            search: normalize_search(&lower),
            lower,
            order,
            selection,
            fees,
        }
    }
}

/// A `fetchMarkets` reply for `exchange`: its markets array (the reply's
/// `markets`, or `data`, or the reply itself), every row read leniently.
/// Kept: active markets that can be streamed (dated futures with an exact
/// day), not options, each once. A reply with no markets array fails.
pub(crate) fn parse(payload: &Value, exchange: &str) -> Result<Catalog, ApiError> {
    let rows = match payload {
        Value::Array(rows) => rows,
        Value::Object(reply) => match reply.get("markets").or_else(|| reply.get("data")) {
            Some(Value::Array(rows)) => rows,
            _ => {
                return Err(ApiError::invalid_response(
                    "the market catalog reply has no markets",
                ));
            }
        },
        _ => {
            return Err(ApiError::invalid_response(
                "the market catalog reply is not an object",
            ));
        }
    };
    let markets = rows
        .iter()
        .filter(|row| row.get("active") != Some(&Value::Bool(false)))
        .filter_map(|row| Some((MarketSelection::from_catalog(row, exchange)?, row)))
        .filter(|(market, _)| market.kind != MarketType::Option && market.is_routable())
        .map(|(market, row)| Rc::new(CatalogMarket::new(market, Fees::read(row))))
        .collect();
    Ok(Catalog {
        markets: merge([markets].iter()),
    })
}

/// A market as it is kept for the next run.
#[derive(Serialize)]
struct KeptMarket<'a> {
    #[serde(flatten)]
    selection: &'a MarketSelection,
    fees: Option<Fees>,
}

/// `catalog` as it is kept for the next run: its markets, in order.
fn write(catalog: &Catalog) -> Option<Vec<u8>> {
    let markets = catalog.markets.iter().map(|market| KeptMarket {
        selection: &market.selection,
        fees: market.fees,
    });
    serde_json::to_vec(&markets.collect::<Vec<_>>()).ok()
}

/// The markets [`write`] kept, those that can be streamed; none of a catalog
/// kept before fees were.
fn read(bytes: &[u8]) -> Option<Vec<CatalogMarket>> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).ok()?;
    if rows.iter().any(|row| row.get("fees").is_none()) {
        return None;
    }
    let markets = rows
        .iter()
        .filter_map(|row| Some((MarketSelection::from_value(row)?, Fees::read(row))));
    Some(
        markets
            .filter(|(market, _)| market.is_routable())
            .map(|(market, fees)| CatalogMarket::new(market, fees))
            .collect(),
    )
}

/// The markets of `catalogs` (one exchange's scopes) as one list, each
/// once, in the old app's order: base, quote, type, detail, venue symbol.
pub fn merge<'a>(
    catalogs: impl Iterator<Item = &'a Vec<Rc<CatalogMarket>>>,
) -> Vec<Rc<CatalogMarket>> {
    let mut seen = HashSet::new();
    let mut markets: Vec<Rc<CatalogMarket>> = catalogs
        .flatten()
        .filter(|market| seen.insert(market.key.clone()))
        .cloned()
        .collect();
    markets.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.key.cmp(&b.key)));
    markets
}

/// Text as symbol search compares it: lower case letters and digits only,
/// so `btcusd` finds `BTC/USD` (the old `normalizeSymbolSearchValue`).
pub fn normalize_search(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// What was typed into a symbol search, ready to score markets with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolQuery {
    raw: String,
    normalized: String,
}

impl SymbolQuery {
    pub fn new(typed: &str) -> Self {
        let raw = typed.trim().to_lowercase();
        Self {
            normalized: normalize_search(&raw),
            raw,
        }
    }

    /// Nothing typed: every market matches.
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// How well `market` matches, higher is better, 0 not at all (the old
    /// `getDisplayMarketSearchScore`): the whole pair, then the pair as
    /// typed, then its start, then anywhere in it.
    pub fn score(&self, market: &CatalogMarket) -> u8 {
        if self.raw.is_empty() {
            return 1;
        }
        if self.normalized.is_empty() || !market.search.contains(&self.normalized) {
            return 0;
        }
        if market.search == self.normalized {
            120
        } else if market.lower == self.raw {
            118
        } else if market.search.starts_with(&self.normalized) {
            105
        } else if market.lower.starts_with(&self.raw) {
            100
        } else {
            85
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_catalog_kept_for_the_next_run_reads_as_the_one_it_was() {
        let row = |base: &str, kind: &str, more: Value| {
            let mut row = json!({
                "symbol": format!("{base}/USDT:USDT"), "base": base, "quote": "USDT",
                "settle": "USDT", "type": kind, "active": true, "marketId": base,
                "info": { "exchangeSymbol": format!("{base}USDT") },
            });
            for (name, value) in more.as_object().unwrap() {
                row[name] = value.clone();
            }
            row
        };
        let rows = json!([
            row(
                "eth",
                "perp",
                json!({
                    "dex": "xyz", "contractType": "linear",
                    "fees": { "takerBps": 0.9, "makerBps": -0.5 },
                })
            ),
            row("BTC", "perp", json!({ "fees": { "takerBps": null } })),
            row(
                "BTC",
                "spot",
                json!({ "symbol": "BTC/USDT", "settle": null })
            ),
            row(
                "SOL",
                "future",
                json!({
                    "symbol": "SOL/USDT:USDT-270326", "expiryDatetime": "2027-03-26T08:00:00Z",
                })
            ),
        ]);
        for exchange in ["bybit", "hyperliquid", "kucoin"] {
            let catalog = parse(&rows, exchange).unwrap();
            assert!(catalog.markets.len() >= 3, "{exchange}");
            let kept = read(&write(&catalog).unwrap()).unwrap();
            // In the same order, found and told apart by the same words.
            assert_eq!(kept.len(), catalog.markets.len());
            for (kept, market) in kept.iter().zip(&catalog.markets) {
                assert_eq!(format!("{kept:?}"), format!("{market:?}"));
            }
        }
        let unreadable = b"[{\"exchange\": 5, \"fees\": null}]";
        assert!(read(unreadable).is_some_and(|markets| markets.is_empty()));
        assert!(read(b"[{").is_none());
        // One kept by an app that knew no fees is asked for afresh: its
        // selections alone would leave every fee unknown for hours.
        let before = parse(&rows, "bybit").unwrap();
        let selections: Vec<_> = before.markets.iter().map(|m| &m.selection).collect();
        assert!(read(&serde_json::to_vec(&selections).unwrap()).is_none());
    }

    #[test]
    fn a_fee_nobody_said_is_unknown_and_never_free() {
        let fees = |fees: Value| Fees::read(&json!({ "fees": fees }));
        let said = |taker_bps, maker_bps| {
            Some(Fees {
                taker_bps,
                maker_bps,
            })
        };
        assert_eq!(
            fees(json!({ "takerBps": 5.5, "makerBps": 2.0 })),
            said(Some(5.5), Some(2.0))
        );
        assert_eq!(
            fees(json!({ "takerBps": 0, "makerBps": 0 })),
            said(Some(0.0), Some(0.0))
        );
        for unknown in [json!({}), json!({ "takerBps": null, "makerBps": "2" })] {
            assert_eq!(fees(unknown), said(None, None));
        }
        assert_eq!(fees(json!({ "takerBps": -1 })), said(None, None));
        // A server from before fees says nothing of them.
        assert_eq!(Fees::read(&json!({ "symbol": "BTC/USDT" })), None);
        assert_eq!(fees(Value::Null), None);
    }

    #[test]
    fn a_catalog_whose_fees_changed_is_another_one() {
        let of = |taker: f64| {
            let row = json!({
                "symbol": "BTC/USDT:USDT", "base": "BTC", "quote": "USDT", "settle": "USDT",
                "type": "perp", "marketId": "BTC", "fees": { "takerBps": taker },
            });
            parse(&json!([row]), "bybit").unwrap()
        };
        assert_eq!(of(5.5), of(5.5));
        assert_ne!(of(5.5), of(11.0));
    }
}
