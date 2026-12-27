//! What Hyperliquid trades and at what price now: the perpetuals of its
//! own dex ([`Info::Meta`](super::Info), the "universe") and the mid price
//! of everything ([`Info::AllMids`](super::Info)), as Hyperliquid writes
//! them: the first as trading reads it ([`Instruments`]), the second for
//! Hyperliquid's own use ([`Mids`]: what a market order is priced from).
//!
//! An order names its asset by number, and a perpetual's number is its
//! place in the universe. So the [`Instruments`] read from it keep every
//! entry in Hyperliquid's order, the delisted ones too (not tradable):
//! an instrument's place there is its asset's index.
//!
//! Not read yet: the spot markets (their assets are numbered from 10,000,
//! by `spotMeta`) and the builder-deployed perpetuals dexes (from 100,000,
//! a `meta` per `dex`).

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use crate::data::{
    margin::Tiers,
    net::Figure,
    trading::{Instrument, Instruments},
};

/// The reply to [`Info::Meta`](super::Info).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Meta {
    #[serde(default)]
    universe: Vec<Asset>,
    /// Each with the number assets name it by. One that does not read is left
    /// out: its assets have no tiers, and trade all the same.
    #[serde(default, deserialize_with = "readable")]
    margin_tables: Vec<(u32, MarginTable)>,
}

/// The entries of a list that read, of whatever is there.
fn readable<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let entries = Value::deserialize(deserializer)?;
    let entries = entries.as_array().into_iter().flatten();
    Ok(entries
        .filter_map(|entry| T::deserialize(entry).ok())
        .collect())
}

/// The number that is there, if one is.
fn number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    let number = Value::deserialize(deserializer)?.as_u64();
    Ok(number.and_then(|number| u32::try_from(number).ok()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarginTable {
    margin_tiers: Vec<MarginTier>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarginTier {
    /// The worth it begins at, in US dollars.
    lower_bound: Figure,
    max_leverage: f64,
}

/// The first number of a margin table that is listed: one below it is a
/// single tier of that much leverage.
const LISTED_TABLES: u32 = 50;

impl Meta {
    /// What a position in `asset` must keep: half of what opening it at the
    /// most leverage takes, tier by tier. `None` for an asset whose table is
    /// not listed.
    fn tiers(&self, asset: &Asset) -> Option<Tiers> {
        let table = asset.margin_table_id?;
        let kept = |from: f64, most: f64| (from, most, 0.5 / most);
        if table < LISTED_TABLES {
            return Tiers::stepped([kept(0.0, f64::from(table))]);
        }
        let (_, table) = self.margin_tables.iter().find(|(id, _)| *id == table)?;
        Tiers::stepped(
            table
                .margin_tiers
                .iter()
                .map(|tier| kept(tier.lower_bound.0, tier.max_leverage)),
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Asset {
    name: String,
    /// The decimal places of a size.
    #[serde(default)]
    sz_decimals: u32,
    max_leverage: Option<u32>,
    #[serde(default, deserialize_with = "number")]
    margin_table_id: Option<u32>,
    #[serde(default)]
    is_delisted: bool,
    /// Traded with a position's own margin only.
    #[serde(default)]
    only_isolated: bool,
}

impl From<Meta> for Instruments {
    fn from(meta: Meta) -> Self {
        Self(
            meta.universe
                .iter()
                .map(|asset| Instrument {
                    tiers: meta.tiers(asset),
                    symbol: asset.name.clone(),
                    size_decimals: asset.sz_decimals,
                    max_leverage: asset.max_leverage,
                    tradable: !asset.is_delisted,
                    isolated_only: asset.only_isolated,
                })
                .collect(),
        )
    }
}

/// The reply to [`Info::AllMids`](super::Info): a mid price in decimal
/// text by name. What is no price is left out, not the whole reply.
#[derive(Debug, Deserialize)]
pub(super) struct AllMids(HashMap<String, Value>);

/// The mid price of everything Hyperliquid trades, by name: what a market
/// order is priced from, asked for when one is placed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mids(HashMap<String, f64>);

impl Mids {
    /// The mid price of `coin`.
    pub fn of(&self, coin: &str) -> Option<f64> {
        self.0.get(coin).copied()
    }
}

impl From<AllMids> for Mids {
    fn from(mids: AllMids) -> Self {
        Self(
            mids.0
                .into_iter()
                .filter_map(|(name, mid)| Some((name, Figure::of(&mid)?.0)))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_universe_reads_in_its_order_with_what_was_delisted() {
        // As Hyperliquid answered on 2026-11-22, cut to four.
        let meta: Meta = serde_json::from_value(json!({
            "universe": [
                { "szDecimals": 5, "name": "BTC", "maxLeverage": 40, "marginTableId": 56 },
                { "szDecimals": 4, "name": "ETH", "maxLeverage": 25, "marginTableId": 55 },
                { "szDecimals": 1, "name": "MATIC", "maxLeverage": 20, "isDelisted": true },
                { "szDecimals": 0, "name": "kPEPE", "maxLeverage": 10, "marginTableId": 52 },
                { "szDecimals": 3, "name": "UNIBOT", "maxLeverage": 3, "marginTableId": 3,
                  "onlyIsolated": true, "isDelisted": true, "marginMode": "strictIsolated" },
            ],
            "marginTables": [],
            "collateralToken": 0,
        }))
        .unwrap();
        let instruments = Instruments::from(meta);
        // A place in the list is the asset's index: delisted ones keep
        // theirs.
        let places: Vec<&str> = instruments
            .0
            .iter()
            .map(|listed| listed.symbol.as_str())
            .collect();
        assert_eq!(places, ["BTC", "ETH", "MATIC", "kPEPE", "UNIBOT"]);
        let pepe = instruments.find("kPEPE").unwrap();
        assert_eq!((pepe.size_decimals, pepe.max_leverage), (0, Some(10)));
        assert!(!instruments.find("MATIC").unwrap().tradable);
        assert!(instruments.find("BTC").unwrap().tradable);
        // What is traded with a position's own margin only says so.
        assert!(instruments.find("UNIBOT").unwrap().isolated_only);
        assert!(!instruments.find("BTC").unwrap().isolated_only);

        // A table that is not listed says nothing of its tiers; one under 50
        // is a single tier of that leverage.
        assert_eq!(instruments.find("BTC").unwrap().tiers, None);
        assert_eq!(
            instruments.find("UNIBOT").unwrap().tiers,
            Tiers::stepped([(0.0, 3.0, 0.5 / 3.0)])
        );

        // Nothing listed reads as nothing, not as a failure.
        let empty: Meta = serde_json::from_value(json!({})).unwrap();
        assert!(Instruments::from(empty).0.is_empty());
    }

    #[test]
    fn tiers_keep_half_of_what_their_leverage_takes() {
        // BTC as Hyperliquid answered on 2026-12-27.
        let meta: Meta = serde_json::from_value(json!({
            "universe": [
                { "szDecimals": 5, "name": "BTC", "maxLeverage": 40, "marginTableId": 56 },
            ],
            "marginTables": [
                [50, { "description": "", "marginTiers": [
                    { "lowerBound": "0.0", "maxLeverage": 50 } ] }],
                [56, { "description": "tiered 40x", "marginTiers": [
                    { "lowerBound": "0.0", "maxLeverage": 40 },
                    { "lowerBound": "150000000.0", "maxLeverage": 20 } ] }],
            ],
        }))
        .unwrap();
        assert_eq!(
            Instruments::from(meta).find("BTC").unwrap().tiers,
            Tiers::stepped([(0.0, 40.0, 0.0125), (150_000_000.0, 20.0, 0.025)])
        );
    }

    #[test]
    fn a_margin_table_that_does_not_read_takes_no_market_away() {
        let read = |tables: Value, id: Value| {
            let meta: Meta = serde_json::from_value(json!({
                "universe": [
                    { "szDecimals": 5, "name": "BTC", "maxLeverage": 40, "marginTableId": id },
                    { "szDecimals": 4, "name": "ETH", "maxLeverage": 25, "marginTableId": 55 },
                ],
                "marginTables": tables,
            }))
            .unwrap();
            let read = Instruments::from(meta);
            assert_eq!(read.0.len(), 2);
            assert!(read.find("BTC").unwrap().tradable);
            read.find("BTC")
                .unwrap()
                .tiers
                .clone()
                .zip(read.find("ETH").unwrap().tiers.clone())
        };
        let sound = json!([55, { "marginTiers": [{ "lowerBound": "0.0", "maxLeverage": 25 }] }]);
        let of = |table: Value| read(json!([[56, table], sound]), json!(56));
        let whole = json!({ "marginTiers": [{ "lowerBound": "0.0", "maxLeverage": 40 }] });
        assert!(of(whole.clone()).is_some());
        for damaged in [
            json!(null),
            json!({}),
            json!({ "marginTiers": null }),
            json!({ "marginTiers": [{ "lowerBound": "x", "maxLeverage": 40 }] }),
            json!({ "marginTiers": [{ "lowerBound": "0.0" }] }),
            json!({ "marginTiers": [{ "lowerBound": "0.0", "maxLeverage": 0 }] }),
        ] {
            assert_eq!(of(damaged.clone()), None, "{damaged}");
        }
        assert_eq!(read(json!(null), json!(56)), None);
        assert_eq!(read(json!({ "56": whole }), json!("56")), None);
    }

    #[test]
    fn mids_read_by_name_and_skip_what_is_no_price() {
        let mids: AllMids = serde_json::from_value(json!({
            "BTC": "61012.5",
            "@107": "22.4",
            "ODD": null,
        }))
        .unwrap();
        let mids = Mids::from(mids);
        assert_eq!(mids.of("BTC"), Some(61_012.5));
        assert_eq!(mids.of("@107"), Some(22.4));
        assert_eq!(mids.of("ODD"), None);
        assert_eq!(mids.of("ETH"), None);
    }
}
