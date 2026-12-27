//! What GMX's markets are called and what their figures are in
//! ([`Directory`]), read from its markets and its tokens.
//!
//! A market's figures are of its index token, whose decimals scale an
//! order's prices. A few tokens are traded by the thousand (`kPEPE`): the
//! market is called so, but GMX's figures are of one, so what is shown is
//! brought to what the name says ([`Market::multiple`]).

use std::{collections::HashMap, rc::Rc, time::Duration};

use serde::Deserialize;

use super::{Api, accounts::VENUE};
use crate::data::net::{ApiError, Pace, QuerySpec, Subject, WeakQueries};

/// How old the directory may be: GMX lists a market every few days.
const FRESH: Duration = Duration::from_secs(60 * 60);
/// How old it may be when an account names a market it does not know.
const FRESH_FOR_A_NEW_ONE: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListedMarket {
    symbol: String,
    market_token_address: String,
    index_token_address: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListedToken {
    symbol: String,
    address: String,
    decimals: i32,
    visual_multiplier: Option<f64>,
}

/// One market.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Market {
    /// What GMX calls it, its pool with it (`ETH/USD [WETH-USDC]`).
    pub name: String,
    /// The decimals of its index token.
    pub decimals: i32,
    /// How many of the index token one of what its name says is: 1,000 for
    /// `kPEPE/USD`, else 1.
    pub multiple: f64,
}

/// A token somebody pays with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Token {
    pub symbol: String,
    pub decimals: i32,
}

/// GMX's markets by their market token's address, and its tokens by theirs
/// (both in lower case).
#[derive(Clone, Debug, Default)]
pub(super) struct Directory {
    markets: HashMap<String, Market>,
    tokens: HashMap<String, Token>,
}

impl Directory {
    pub(super) fn new(markets: Vec<ListedMarket>, tokens: Vec<ListedToken>) -> Self {
        let mut multiples = HashMap::new();
        let tokens: HashMap<String, Token> = tokens
            .into_iter()
            .map(|token| {
                let address = token.address.to_ascii_lowercase();
                multiples.insert(address.clone(), token.visual_multiplier.unwrap_or(1.0));
                let read = Token {
                    symbol: token.symbol,
                    decimals: token.decimals,
                };
                (address, read)
            })
            .collect();
        let markets = markets
            .into_iter()
            .filter_map(|market| {
                // Without its index token nothing says what its figures are
                // in.
                let index = market.index_token_address.to_ascii_lowercase();
                let read = Market {
                    name: market.symbol,
                    decimals: tokens.get(&index)?.decimals,
                    multiple: *multiples.get(&index)?,
                };
                Some((market.market_token_address.to_ascii_lowercase(), read))
            })
            .collect();
        Self { markets, tokens }
    }

    /// The market whose market token is at `address`.
    pub(super) fn market(&self, address: &str) -> Option<&Market> {
        self.markets.get(&address.to_ascii_lowercase())
    }

    /// The token at `address`.
    pub(super) fn token(&self, address: &str) -> Option<&Token> {
        self.tokens.get(&address.to_ascii_lowercase())
    }

    /// The market at `address`, or what the user is told: a position in a
    /// market nothing is known of cannot be read, and leaving it out would
    /// say there is none.
    pub(super) fn known(&self, address: &str) -> Result<&Market, ApiError> {
        self.market(address).ok_or_else(|| {
            ApiError::invalid_response(format!("GMX does not list the market {address}"))
        })
    }
}

fn directory_query(api: &Api) -> QuerySpec<Directory> {
    let api = api.clone();
    QuerySpec::paced("markets", move |pace| {
        let api = api.clone();
        async move {
            let markets = api.get("/v1/markets", &pace).await?;
            let tokens = api.get("/v1/tokens", &pace).await?;
            Ok(Directory::new(markets, tokens))
        }
    })
    .fresh_for(FRESH)
    .keep_for(FRESH)
    .subject(Subject {
        exchange: VENUE.to_owned(),
        name: "Markets".to_owned(),
        detail: "Names and decimals".to_owned(),
    })
}

/// The directory, asked for again when it lacks one of the markets at
/// `needed`: one listed since.
pub(super) async fn directory_of(
    api: &Api,
    hub: &WeakQueries,
    pace: &Pace,
    needed: impl Iterator<Item = &str>,
) -> Result<Rc<Directory>, ApiError> {
    let hub = hub
        .upgrade()
        .ok_or_else(|| ApiError::network("the data services shut down"))?;
    let directory = hub.get_at(directory_query(api), pace).await?;
    let mut needed = needed;
    if needed.all(|market| directory.market(market).is_some()) {
        return Ok(directory);
    }
    let anew = directory_query(api).fresh_for(FRESH_FOR_A_NEW_ONE);
    hub.get_at(anew, pace).await
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::*;

    pub(in crate::data::gmx) const ETH: &str = "0x70d95587d40A2caf56bd97485aB3Eec10Bee6336";
    pub(in crate::data::gmx) const BTC: &str = "0x47c031236e19d024b42f8AE6780E44A573170703";
    pub(in crate::data::gmx) const PEPE: &str = "0x1e5bf5390a75a6ab085bd4e7E63A00074C43B858";
    pub(in crate::data::gmx) const USDC: &str = "0xaf88d065e77c8cC2239327C5EDb3A432268e5831";
    pub(in crate::data::gmx) const WETH: &str = "0x82aF49447D8a07e3bd95BD0d56f35241523fBab1";

    /// Markets and tokens as GMX answered on 2026-12-27, cut to what is
    /// read: two pools of ETH, BTC, and one traded by the thousand.
    pub(in crate::data::gmx) fn directory() -> Directory {
        let markets = json!([
            { "symbol": "ETH/USD [WETH-USDC]", "marketTokenAddress": ETH,
              "indexTokenAddress": WETH },
            { "symbol": "ETH/USD [WETH-WETH]", "marketTokenAddress": "0xe7",
              "indexTokenAddress": WETH },
            { "symbol": "BTC/USD [BTC-USDC]", "marketTokenAddress": BTC,
              "indexTokenAddress": "0x47904963fc8b2340414262125aF798B9655E58Cd" },
            { "symbol": "kPEPE/USD [USDG-USDG]", "marketTokenAddress": PEPE,
              "indexTokenAddress": "0x25d887Ce7a35172C62FeBFD67a1856F20FaEbB00" },
            { "symbol": "NEW/USD [WETH-USDC]", "marketTokenAddress": "0x9e",
              "indexTokenAddress": "0x00" },
        ]);
        let tokens = json!([
            { "symbol": "WETH", "address": WETH, "decimals": 18 },
            { "symbol": "USDC", "address": USDC, "decimals": 6 },
            { "symbol": "BTC", "address": "0x47904963fc8b2340414262125aF798B9655E58Cd",
              "decimals": 8 },
            { "symbol": "PEPE", "address": "0x25d887Ce7a35172C62FeBFD67a1856F20FaEbB00",
              "decimals": 18, "visualMultiplier": 1000, "visualPrefix": "k" },
        ]);
        Directory::new(
            serde_json::from_value(markets).unwrap(),
            serde_json::from_value(tokens).unwrap(),
        )
    }

    #[test]
    fn a_market_is_found_however_its_address_is_written() {
        let directory = directory();
        let eth = directory.market(&ETH.to_ascii_lowercase()).unwrap();
        assert_eq!((eth.decimals, eth.multiple), (18, 1.0));
        assert_eq!(directory.market(ETH), Some(eth));
        assert_eq!(directory.market(PEPE).unwrap().multiple, 1_000.0);
        // One whose token is not listed is not known, and that is said.
        assert!(directory.known("0x9e").is_err());
    }
}
