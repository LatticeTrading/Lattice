//! What a lot and a tick of each of Phoenix's markets come to
//! ([`Directory`]), read from its markets (`/v1/view/exchange/markets`).

use std::{collections::HashMap, rc::Rc, time::Duration};

use serde::Deserialize;

use super::{Api, accounts::VENUE};
use crate::data::net::{ApiError, Pace, QuerySpec, Subject, WeakQueries};

/// How old the directory may be: Phoenix lists a market every few days.
const FRESH: Duration = Duration::from_secs(60 * 60);
/// How old it may be when an account names a market it does not know.
const FRESH_FOR_A_NEW_ONE: Duration = Duration::from_secs(60);
/// The quote lots in a US dollar.
pub(super) const QUOTE_LOTS: f64 = 1e6;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListedMarket {
    symbol: String,
    /// In quote lots a base lot.
    tick_size: f64,
    base_lots_decimals: i32,
}

/// How much a market's smallest steps are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Market {
    /// The lots in one of what is traded.
    pub lots: f64,
    /// A tick, in US dollars for one of what is traded.
    pub tick: f64,
}

/// Phoenix's markets by symbol.
#[derive(Clone, Debug, Default)]
pub(super) struct Directory(HashMap<String, Market>);

impl From<Vec<ListedMarket>> for Directory {
    fn from(markets: Vec<ListedMarket>) -> Self {
        let read = |market: ListedMarket| {
            let lots = 10_f64.powi(market.base_lots_decimals);
            let tick = market.tick_size * lots / QUOTE_LOTS;
            (market.symbol, Market { lots, tick })
        };
        Self(markets.into_iter().map(read).collect())
    }
}

impl Directory {
    /// The market `symbol`, or what the user is told: a position in a
    /// market nothing is known of cannot be read, and leaving it out would
    /// say there is none.
    pub(super) fn known(&self, symbol: &str) -> Result<Market, ApiError> {
        self.0.get(symbol).copied().ok_or_else(|| {
            ApiError::invalid_response(format!("Phoenix does not list the market {symbol}"))
        })
    }
}

fn directory_query(api: &Api) -> QuerySpec<Directory> {
    let api = api.clone();
    QuerySpec::paced("markets", move |pace| {
        let api = api.clone();
        async move {
            let markets: Vec<ListedMarket> = api.get("/v1/view/exchange/markets", &pace).await?;
            Ok(Directory::from(markets))
        }
    })
    .fresh_for(FRESH)
    .keep_for(FRESH)
    .subject(Subject {
        exchange: VENUE.to_owned(),
        name: "Markets".to_owned(),
        detail: "Lots and ticks".to_owned(),
    })
}

/// The directory, asked for again when it lacks one of the markets
/// `needed`: one listed since.
pub(super) async fn directory_of(
    api: &Api,
    hub: &WeakQueries,
    pace: &Pace,
    mut needed: impl Iterator<Item = &str>,
) -> Result<Rc<Directory>, ApiError> {
    let hub = hub
        .upgrade()
        .ok_or_else(|| ApiError::network("the data services shut down"))?;
    let directory = hub.get_at(directory_query(api), pace).await?;
    if needed.all(|market| directory.0.contains_key(market)) {
        return Ok(directory);
    }
    let anew = directory_query(api).fresh_for(FRESH_FOR_A_NEW_ONE);
    hub.get_at(anew, pace).await
}
