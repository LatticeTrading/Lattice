//! Which sector each of an exchange's markets is in, through Ferris.
//!
//! - `GET /v1/sectors?exchange=bybit` ([`Ferris::sectors_query`]): the
//!   sectors there are, and one of them for each market that is in any, by
//!   the catalog id the statistics share. The list is Ferris's, so that
//!   everybody sees the same and it grows without a release; nothing here
//!   knows a sector by name.
//!
//! The reply is read leniently: a sector without a name is left out, a
//! market of a sector that is not listed is in none, and only a reply
//! without its sectors or its markets fails.

use std::{collections::HashMap, rc::Rc, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{encoded, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

/// How often a watched reply is asked again: a market listed today has its
/// sector within the hour. After a failure, sooner.
const REFRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);

/// The sectors of one exchange's markets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sectors {
    /// Each market's sector, as people read it, by the market's catalog id.
    markets: HashMap<String, Rc<str>>,
    /// Ferris could not read what tells some markets' sector: they are in
    /// none.
    pub stale: bool,
}

impl Sectors {
    /// The sectors in `reply`; an error when it lists no sectors or no
    /// markets.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let sectors = reply
            .get("sectors")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no sectors"))?;
        let markets = reply
            .get("markets")
            .and_then(Value::as_object)
            .ok_or_else(|| ApiError::invalid_response("the reply lists no markets"))?;
        let names: HashMap<String, Rc<str>> = sectors
            .iter()
            .filter_map(|sector| Some((string(sector, "id")?, string(sector, "name")?.into())))
            .collect();
        Ok(Self {
            markets: markets
                .iter()
                .filter_map(|(market, sector)| {
                    Some((market.clone(), names.get(sector.as_str()?)?.clone()))
                })
                .collect(),
            stale: stale(reply),
        })
    }

    /// The name of the sector the market with the catalog id `market` is
    /// in, if it is in one.
    pub fn of(&self, market: &str) -> Option<&Rc<str>> {
        self.markets.get(market)
    }
}

impl Ferris {
    /// The sectors of `exchange`'s markets: one request shared by everything
    /// showing them.
    pub fn sectors_query(&self, exchange: &str) -> QuerySpec<Sectors> {
        let path = format!("/v1/sectors?exchange={}", encoded(exchange));
        self.get_query(format!("ferris:{path}"), Ok(path), Sectors::read)
            .refresh_every(REFRESH)
            .retry_within(RETRY)
            .subject(Subject {
                exchange: exchange.to_owned(),
                name: "Sectors".to_owned(),
                detail: "The sector of each market".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_names_each_markets_sector_and_leaves_the_rest_in_none() {
        // The contract's example, with a sector and markets that are none.
        let mut reply = json!({
            "exchange": "bybit", "listVersion": 1, "fetchedAt": 1_798_344_466_107_u64,
            "stale": false,
            "sectors": [
                { "id": "layer1", "name": "Layer 1" },
                { "id": "defi", "name": "DeFi" },
                { "id": "ai", "name": "AI" },
                { "id": "stocks", "name": "Stocks" },
                { "id": "nameless" },
            ],
            "markets": {
                "bybit:linear:BTCUSDT": "layer1",
                "bybit:linear:CVXSTOCKUSDT": "stocks",
                "bybit:linear:ODDUSDT": "nameless",
                "bybit:linear:NEWUSDT": "sports",
                "bybit:linear:BADUSDT": 7,
            },
        });
        let sectors = Sectors::read(&reply).unwrap();
        let of = |market: &str| sectors.of(market).map(|name| &**name);
        assert_eq!(of("bybit:linear:BTCUSDT"), Some("Layer 1"));
        assert_eq!(of("bybit:linear:CVXSTOCKUSDT"), Some("Stocks"));
        for none in ["ODDUSDT", "NEWUSDT", "BADUSDT", "DOGEUSDT"] {
            assert_eq!(of(&format!("bybit:linear:{none}")), None, "{none}");
        }
        assert!(!sectors.stale);

        reply["stale"] = json!(true);
        assert!(Sectors::read(&reply).unwrap().stale);
        for part in ["sectors", "markets"] {
            let mut without = reply.clone();
            without.as_object_mut().unwrap().remove(part);
            assert!(Sectors::read(&without).is_err(), "{part}");
        }
    }
}
