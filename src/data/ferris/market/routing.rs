//! Where a selection streams and fetches: its topics and their params,
//! its route key, whether it can be streamed, and the venues' repairs of
//! request symbol aliases.

use serde_json::{Map, Value, json};

use super::{
    MarketSelection, MarketType,
    expiry::{compact_day, is_bare, is_iso_day, plain_pair},
};
use crate::data::{
    ferris::{
        Channel, FerrisTopic, Venue,
        protocol::{exchange_id, params_object},
    },
    net::ApiError,
};

/// What a REST request for a market names
/// ([`MarketSelection::rest_target`]), as Ferris reads it: the exchange id
/// lower case, the symbol trimmed, the params an object.
#[derive(Clone, Debug, PartialEq)]
pub struct RestTarget {
    pub exchange: String,
    pub symbol: String,
    pub params: Map<String, Value>,
}

impl MarketSelection {
    /// The topic of `channel` that streams this market.
    pub fn topic(&self, channel: Channel) -> Result<FerrisTopic, ApiError> {
        FerrisTopic::market(
            channel,
            &self.exchange,
            &self.routed_symbol(),
            self.request_params(),
        )
    }

    /// What a REST request for it names (its exchange, symbol and params):
    /// the streamed symbol, except on venues whose REST products are told
    /// apart by catalog id (KuCoin and Bitfinex, [`Venue::rest_by_market_id`]).
    pub fn rest_target(&self) -> Result<RestTarget, ApiError> {
        let symbol = match &self.market_id {
            Some(id) if Venue::of(&self.exchange).rest_by_market_id => id.clone(),
            _ => self.routed_symbol(),
        };
        let symbol = symbol.trim();
        if symbol.is_empty() {
            return Err(ApiError::invalid_request("a Ferris request needs a symbol"));
        }
        Ok(RestTarget {
            exchange: exchange_id(&self.exchange)?,
            symbol: symbol.to_owned(),
            params: params_object(self.request_params())?,
        })
    }

    /// The REST target as a topic of `channel` (what the identity keys).
    pub(super) fn rest_topic(&self, channel: Channel) -> Result<FerrisTopic, ApiError> {
        let RestTarget {
            exchange,
            symbol,
            params,
        } = self.rest_target()?;
        FerrisTopic::market(channel, &exchange, &symbol, Value::Object(params))
    }

    /// The request symbol with the venue aliases repaired (the old app's
    /// `canonicalizeRequestSymbol`).
    fn routed_symbol(&self) -> String {
        canonical_symbol(
            &self.exchange,
            self.kind,
            &self.request_symbol,
            self.settle.as_deref(),
            self.expiry.as_deref(),
            &self.exchange_symbol,
        )
    }

    /// What tells catalog choices apart when they route alike (the old
    /// app's `createMarketIdentityKey`): the exchange, the repaired request
    /// symbol, the category where it picks the product, and the type.
    pub fn route_key(&self) -> String {
        // A venue that routes by type never picks a product by category.
        let category = if !Venue::of(&self.exchange).routes_by_type.is_empty() {
            String::new()
        } else {
            self.category
                .as_deref()
                .map(|category| category.trim().to_ascii_lowercase())
                .unwrap_or_default()
        };
        format!(
            "{}:{}:{category}:{}",
            self.exchange,
            self.routed_symbol().trim().to_uppercase(),
            self.kind.as_str()
        )
    }

    /// Whether Ferris can stream it: a dated future of Binance, Bybit or
    /// KuCoin ([`Venue::futures_need_day`]) needs its exact expiry day in
    /// the request symbol (the old app's `isRoutableMarketSelection`); a
    /// month-code contract has none.
    pub fn is_routable(&self) -> bool {
        if self.kind != MarketType::Future || !Venue::of(&self.exchange).futures_need_day {
            return true;
        }
        self.request_symbol
            .rsplit_once(':')
            .and_then(|(_, after)| after.split_once('-'))
            .is_some_and(|(settlement, day)| {
                !settlement.is_empty()
                    && settlement.chars().all(|c| c.is_ascii_alphanumeric())
                    && day.len() == 6
                    && day.chars().all(|c| c.is_ascii_digit())
            })
    }

    /// The params that pick the product on venues that need them (the old
    /// app's `marketRequestParams`).
    fn request_params(&self) -> Value {
        if Venue::of(&self.exchange)
            .routes_by_type
            .contains(&self.kind)
        {
            return json!({ "type": self.kind.as_str() });
        }
        match self.category.as_deref().map(str::trim) {
            Some(category) if !category.is_empty() => {
                json!({ "category": category.to_ascii_lowercase() })
            }
            _ => Value::Null,
        }
    }
}

/// The request symbol with the venue aliases repaired (the old app's
/// `canonicalizeRequestSymbol`), by the venue's own repair
/// ([`Venue::repair_symbol`]: [`apex_symbol`], [`kucoin_symbol`],
/// [`bitfinex_symbol`], [`extended_wire_symbol`]); as requested elsewhere.
pub(super) fn canonical_symbol(
    exchange: &str,
    kind: MarketType,
    requested: &str,
    settle: Option<&str>,
    expiry: Option<&str>,
    exchange_symbol: &str,
) -> String {
    let settle = settle
        .map(str::trim)
        .filter(|settle| !settle.is_empty())
        .map(str::to_ascii_uppercase);
    Venue::of(exchange)
        .repair_symbol
        .and_then(|repair| {
            repair(&Requested {
                kind,
                requested,
                settle: settle.as_deref(),
                expiry,
                exchange_symbol,
            })
        })
        .unwrap_or_else(|| requested.to_owned())
}

/// What a venue's symbol repair reads ([`Venue::repair_symbol`]).
pub(in crate::data::ferris) struct Requested<'a> {
    kind: MarketType,
    /// The symbol asked for, as given.
    requested: &'a str,
    /// The settlement asset, upper case, when known.
    settle: Option<&'a str>,
    expiry: Option<&'a str>,
    exchange_symbol: &'a str,
}

/// KuCoin's pairs carry their settlement, its dated futures their day; a
/// month-code native id has no exact day and is kept as its own identity,
/// not routed to another contract.
pub(in crate::data::ferris) fn kucoin_symbol(input: &Requested<'_>) -> Option<String> {
    let pair = input.requested.trim().to_ascii_uppercase();
    let (base, quote) = plain_pair(&pair)?;
    if !matches!(input.kind, MarketType::Perp | MarketType::Future) {
        return None;
    }
    let settlement = input.settle.map(str::to_owned).or_else(|| match quote {
        "USD" => Some(base.to_owned()),
        "USDT" | "USDC" => Some(quote.to_owned()),
        _ => None,
    });
    match (input.kind, settlement) {
        (MarketType::Perp, Some(settlement)) => Some(format!("{pair}:{settlement}")),
        (MarketType::Future, Some(settlement)) if input.expiry.is_some_and(is_iso_day) => {
            let day = compact_day(input.expiry.unwrap_or_default());
            Some(format!("{pair}:{settlement}-{day}"))
        }
        (MarketType::Future, _) if !input.exchange_symbol.is_empty() => {
            Some(input.exchange_symbol.to_owned())
        }
        _ => None,
    }
}

/// Bitfinex perpetual pairs carry their settlement.
pub(in crate::data::ferris) fn bitfinex_symbol(input: &Requested<'_>) -> Option<String> {
    if input.kind != MarketType::Perp {
        return None;
    }
    let pair = input.requested.trim().to_ascii_uppercase();
    match pair.split_once('/') {
        Some((base, quote)) if is_bare(base) && !quote.is_empty() && !quote.contains(':') => {
            let settlement = input.settle.unwrap_or(quote);
            Some(format!("{pair}:{settlement}"))
        }
        _ => None,
    }
}

/// Apex `X/USDT` perpetuals stream as `X/USDT:USDT`.
pub(in crate::data::ferris) fn apex_symbol(input: &Requested<'_>) -> Option<String> {
    if input.kind != MarketType::Perp {
        return None;
    }
    let pair = input.requested.trim().to_ascii_uppercase();
    match plain_pair(&pair) {
        Some((_, "USDT")) => Some(format!("{pair}:USDT")),
        _ => None,
    }
}

/// Extended perpetuals stream and answer as `BASE/USDC:USDC`, stock CCXT's
/// symbol for them. The catalog's pair and settlement are the venue's own
/// `USD`, which Ferris takes as an alias and echoes as the stock symbol
/// (checked live 2026-12-10: `SOL/USD:USD` was acknowledged as
/// `SOL/USDC:USDC` and streamed under it, as were the 39 other markets sampled,
/// `AAPL_24_5/USD:USD` among them), so a topic of the saved symbol never
/// routed. The base is kept as the catalog cased it.
pub(in crate::data::ferris) fn extended_wire_symbol(input: &Requested<'_>) -> Option<String> {
    if input.kind != MarketType::Perp {
        return None;
    }
    let requested = input.requested.trim();
    let (pair, settlement) = match requested.split_once(':') {
        Some((pair, settlement)) => (pair, Some(settlement)),
        None => (requested, None),
    };
    let (base, quote) = pair.split_once('/')?;
    let usd = |asset: &str| asset.eq_ignore_ascii_case("USD");
    (is_bare(base) && usd(quote) && settlement.is_none_or(usd)).then(|| format!("{base}/USDC:USDC"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An Extended catalog row as production listed it on 2026-12-10.
    fn extended(base: &str, kind: &str, native: &str) -> MarketSelection {
        let row = json!({
            "exchange": "extended",
            "symbol": format!("{base}/USD"),
            "base": base,
            "quote": "USD",
            "type": kind,
            "active": true,
            "info": {"category": "perpetual"},
            "marketId": format!("[\"extended\",\"{kind}\",null,null,\"{native}\"]"),
            "exchangeMarketId": native,
            "category": null,
            "settle": "USD",
            "settlementAssetId": "0x1",
        });
        MarketSelection::from_catalog(&row, "extended").expect("a catalog row")
    }

    fn key(market: &MarketSelection, channel: Channel) -> String {
        market.topic(channel).expect("a topic").key()
    }

    #[test]
    fn extended_perpetuals_name_their_product_under_the_streamed_symbol() {
        // BTC and ETH are listed as spot too; SOL is not, and is routed
        // the same way.
        for (base, native) in [("BTC", "BTC-USD"), ("ETH", "ETH-USD"), ("SOL", "SOL-USD")] {
            let market = extended(base, "perp", native);
            // The saved form is unchanged: what loads is what was saved.
            assert_eq!(market.request_symbol, format!("{base}/USD:USD"));
            assert_eq!(market.category, None);
            for channel in [Channel::Trades, Channel::OrderBook, Channel::Ohlcv] {
                assert_eq!(
                    key(&market, channel),
                    format!(
                        "{}:extended:{base}/USDC:USDC:{{\"type\":\"perp\"}}",
                        channel.as_str()
                    )
                );
            }
            let rest = market.rest_target().expect("a REST target");
            assert_eq!(rest.symbol, format!("{base}/USDC:USDC"));
            assert_eq!(Value::Object(rest.params), json!({"type": "perp"}));
        }
    }

    #[test]
    fn one_extended_market_is_one_topic_however_it_was_saved() {
        let picked = extended("BTC", "perp", "BTC-USD");
        // A widget's saved copy, read back.
        let saved = serde_json::to_value(&picked).expect("a saved selection");
        let loaded = MarketSelection::from_value(&saved).expect("a selection");
        assert_eq!(loaded, picked);
        assert_eq!(loaded.identity(), picked.identity());
        // One saved under the streamed symbol, or with the catalog's
        // descriptive category, is the same topic and the same market.
        let streamed = MarketSelection {
            request_symbol: "BTC/USDC:USDC".into(),
            ..picked.clone()
        };
        let described = MarketSelection {
            category: Some("perpetual".into()),
            ..picked.clone()
        };
        for other in [&streamed, &described] {
            assert_eq!(key(other, Channel::Trades), key(&picked, Channel::Trades));
            assert_eq!(other.identity(), picked.identity());
            assert_eq!(other.route_key(), picked.route_key());
        }
        // The spot listing of the same pair is another market.
        let spot = extended("BTC", "spot", "BTCSPOT-USD");
        assert_eq!(
            key(&spot, Channel::Trades),
            "trades:extended:BTC/USD:{\"category\":\"spot\"}"
        );
        assert_ne!(spot.identity(), picked.identity());
        assert_ne!(spot.route_key(), picked.route_key());
    }

    #[test]
    fn extended_repairs_only_its_usd_perpetuals() {
        let repaired = |kind, requested: &str| {
            canonical_symbol("extended", kind, requested, Some("USD"), None, "")
        };
        assert_eq!(repaired(MarketType::Perp, "BTC/USD"), "BTC/USDC:USDC");
        assert_eq!(
            repaired(MarketType::Perp, "AAPL_24_5/USD:USD"),
            "AAPL_24_5/USDC:USDC"
        );
        assert_eq!(repaired(MarketType::Perp, "BTC/USDC:USDC"), "BTC/USDC:USDC");
        assert_eq!(repaired(MarketType::Perp, "BTC/EUR:EUR"), "BTC/EUR:EUR");
        assert_eq!(repaired(MarketType::Spot, "BTC/USD"), "BTC/USD");
    }
}
