//! What a market's catalog calls it, for a request that names one by its
//! `marketId`: every selection picked since catalogs gave ids has it, and
//! those saved before, or never picked (a widget's default market), are
//! looked up in the [`Directory`].

use super::Directory;
use crate::data::ferris::MarketSelection;

/// The catalog id of a market ([`Directory::market_id`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarketId {
    Known(String),
    /// Its exchange's catalog is on its way.
    Awaited,
    /// The catalog did not come; it is asked for again.
    Failed,
    /// Its exchange lists no such market.
    Unlisted,
}

impl Directory {
    /// What the catalog of its exchange calls `market`: the id it carries,
    /// else the one of the market listed that is the same
    /// ([`MarketSelection::same_market`]).
    pub fn market_id(&self, market: &MarketSelection) -> MarketId {
        if let Some(id) = &market.market_id {
            return MarketId::Known(id.clone());
        }
        if self.capabilities.is_none() {
            return match self.error {
                Some(_) => MarketId::Failed,
                None => MarketId::Awaited,
            };
        }
        let mut exchanges = self.exchanges.iter();
        let Some(listed) = exchanges.find(|listed| listed.exchange == market.exchange) else {
            return MarketId::Unlisted;
        };
        let mut same = listed.markets.iter().filter(|listed| {
            listed.selection.kind == market.kind && listed.selection.same_market(market)
        });
        match same.find_map(|listed| listed.selection.market_id.clone()) {
            Some(id) => MarketId::Known(id),
            None if listed.loading => MarketId::Awaited,
            None if listed.error.is_some() => MarketId::Failed,
            None => MarketId::Unlisted,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use serde_json::json;

    use super::{super::Got, *};
    use crate::data::{
        ferris::{Capabilities, catalog},
        net::ApiError,
    };

    #[test]
    fn a_market_without_an_id_has_the_one_its_catalog_gives_it() {
        let row = |id: &str, kind: &str, category: &str| {
            json!({
                "symbol": "BTC/USDT", "base": "BTC", "quote": "USDT", "type": kind,
                "category": category, "marketId": id, "exchangeSymbol": "BTCUSDT",
                "settle": if kind == "perp" { json!("USDT") } else { json!(null) },
            })
        };
        let rows = json!([
            row("a spot", "spot", "spot"),
            row("a perp", "perp", "linear")
        ]);
        let catalog = Rc::new(catalog::parse(&rows, "bybit").unwrap());
        let known = || Some(Rc::new(Capabilities::default()));
        let got = |data, error| {
            let exchange = "bybit".to_owned();
            let got = [Got {
                exchange,
                data,
                error,
            }];
            Directory::of(known(), None, &got)
        };
        let down = || Some(ApiError::network("down"));
        let default = MarketSelection::bybit_btc_usdt();

        let listed = got(Some(catalog), None);
        let id = MarketId::Known("a perp".to_owned());
        assert_eq!(listed.market_id(&default), id);
        let mut other = default.clone();
        other.request_symbol = "ETH/USDT:USDT".to_owned();
        assert_eq!(listed.market_id(&other), MarketId::Unlisted);
        assert_eq!(
            listed.market_id(&MarketSelection::binance_btc_usdt()),
            MarketId::Unlisted
        );

        assert_eq!(got(None, None).market_id(&default), MarketId::Awaited);
        assert_eq!(got(None, down()).market_id(&default), MarketId::Failed);
        let unread = Directory::of(None, down(), &[]);
        assert_eq!(unread.market_id(&default), MarketId::Failed);
        assert_eq!(Directory::default().market_id(&default), MarketId::Awaited);
        // One it carries is taken as it is, before there is any catalog.
        other.market_id = Some("carried".to_owned());
        let carried = MarketId::Known("carried".to_owned());
        assert_eq!(Directory::default().market_id(&other), carried);
    }
}
