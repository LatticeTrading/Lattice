//! `GET /v1/capabilities`: what each exchange supports.
//!
//! Every exchange lists its operations (`fetchMarkets`, `fetchOhlcv`, ...)
//! and realtime channels (`realtime.trades`, ...) with a state and the
//! products they cover. Missing metadata is `Unknown`, never support: an
//! older or failed discovery must not be read as proof either way. Unknown
//! states and products are kept as `Unknown` / `Other`, and a feature this
//! client cannot read is skipped, so a newer backend does not break the
//! whole document.
//!
//! Much waits for the document at a launch, so the last run's is used until
//! this one's arrives (at once asked for). An old document can be wrong
//! about what has changed since, so it only ever lets a request through,
//! which the server can still refuse: that something is not supported is
//! for this run's document to say ([`Ferris::refuses`]).

use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::Duration,
};

use nsh_core::prelude::timer;
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

use super::{Channel, Ferris, Metric, Operation, Timeframe};
use crate::data::net::{ApiError, Kept, QuerySpec, Subject, Watch};

/// How long the other requests that waited for the document let a chart's
/// candles go ahead: long enough for them to take the open connection.
const CANDLES_AHEAD: Duration = Duration::from_millis(5);

/// The whole capabilities document.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Capabilities {
    pub exchanges: Vec<ExchangeCapabilities>,
}

/// One exchange's capabilities.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeCapabilities {
    /// The exchange id, lower case (`binance`).
    pub exchange: String,
    #[serde(default)]
    pub features: Features,
    /// The statistics contract (scopes, fields, cadence, WS limits), kept
    /// raw until the statistics service types it.
    #[serde(default)]
    pub market_stats: Value,
    /// What it has a past of, by the metric's name
    /// ([`Metric::id`](super::Metric::id)); `None` where the server does not
    /// say (an older one, which has none).
    #[serde(
        default,
        deserialize_with = "histories",
        skip_serializing_if = "Option::is_none"
    )]
    pub history: Option<BTreeMap<String, HistoryOffer>>,
}

/// The past an exchange has of one metric.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct HistoryOffer {
    pub state: CapabilityState,
    /// Why it is as it is, for people.
    #[serde(default)]
    pub reason: Option<String>,
    /// The steps it comes in, shortest first; none for one of events.
    #[serde(default)]
    pub intervals: Vec<String>,
    #[serde(default)]
    pub products: Vec<Product>,
}

impl HistoryOffer {
    /// Whether there is such a past.
    pub(super) fn is_given(&self) -> bool {
        matches!(
            self.state,
            CapabilityState::Supported | CapabilityState::Partial
        )
    }
}

/// The metrics that read as a [`HistoryOffer`]; one that does not is
/// skipped, and what is no object is no list.
fn histories<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, HistoryOffer>>, D::Error> {
    let Value::Object(listed) = Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    let listed = listed.into_iter();
    let read = |(name, value)| Some((name, serde_json::from_value(value).ok()?));
    Ok(Some(listed.filter_map(read).collect()))
}

/// Operations and realtime channels, by name.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(from = "BTreeMap<String, Value>")]
pub struct Features {
    /// REST operations by feature name ([`Operation::feature`]).
    pub snapshot: BTreeMap<String, Feature>,
    /// Realtime channels by name (`trades`, `orderbook`, `ohlcv`,
    /// `liquidations`, `marketstats`).
    pub realtime: BTreeMap<String, Feature>,
}

impl From<BTreeMap<String, Value>> for Features {
    fn from(mut raw: BTreeMap<String, Value>) -> Self {
        let realtime = match raw.remove("realtime") {
            Some(Value::Object(channels)) => features(channels.into_iter()),
            _ => BTreeMap::new(),
        };
        Self {
            snapshot: features(raw.into_iter()),
            realtime,
        }
    }
}

/// As the document has them, which [`Features::from`] reads.
impl Serialize for Features {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut document = serializer.serialize_map(None)?;
        for (name, feature) in &self.snapshot {
            document.serialize_entry(name, feature)?;
        }
        document.serialize_entry("realtime", &self.realtime)?;
        document.end()
    }
}

/// The entries that read as features; one that does not is skipped.
fn features(entries: impl Iterator<Item = (String, Value)>) -> BTreeMap<String, Feature> {
    entries
        .filter_map(|(name, value)| match serde_json::from_value(value) {
            Ok(feature) => Some((name, feature)),
            Err(error) => {
                log::debug!("Ferris capabilities: skipping feature `{name}`: {error}");
                None
            }
        })
        .collect()
}

/// One operation's or channel's support.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Feature {
    pub state: CapabilityState,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub supported_products: Vec<Product>,
    /// `catalog`, `allMarkets`, `selectedMarkets` or `marketSpecific`.
    #[serde(default)]
    pub market_scope: Option<String>,
    /// How a realtime channel is served upstream.
    #[serde(default)]
    pub mode: Option<DeliveryMode>,
    /// A polled channel's cadence.
    #[serde(default)]
    pub poll_interval_ms: Option<u64>,
    /// How a realtime channel's updates can be asked for (`orderbook`).
    #[serde(default)]
    pub update_modes: Vec<UpdateMode>,
    /// The bar lengths candles come in, by product; `None` where the server
    /// does not say ([`Self::timeframes`]).
    #[serde(
        default,
        deserialize_with = "readable",
        skip_serializing_if = "Option::is_none"
    )]
    timeframes: Option<HashMap<Product, Vec<String>>>,
}

/// A member that is `None` where it cannot be read, rather than its whole
/// feature.
fn readable<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// How a realtime channel's updates come.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Everything, each time.
    Snapshot,
    /// Everything once, then what changed.
    Delta,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CapabilityState {
    Supported,
    /// Supported for the listed products only.
    Partial,
    Unsupported,
    NotApplicable,
    #[serde(other)]
    Unknown,
}

/// A market's product type.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Product {
    Perp,
    Future,
    Spot,
    Option,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeliveryMode {
    Polling,
    Websocket,
    Hybrid,
    #[serde(other)]
    Other,
}

/// Whether something may be offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Availability {
    Supported,
    Unsupported,
    /// No metadata says either way: keep what already works, do not offer
    /// what does not exist yet.
    Unknown,
}

impl Feature {
    /// The bar lengths `product`'s candles come in, those this client can
    /// read; `None` where the server does not say (an older one).
    pub fn timeframes(&self, product: Product) -> Option<Vec<Timeframe>> {
        let listed = self.timeframes.as_ref()?.get(&product);
        let names = listed.map_or(&[][..], Vec::as_slice);
        Some(
            names
                .iter()
                .filter_map(|name| Timeframe::parse(name))
                .collect(),
        )
    }

    /// Its availability, for `product` when given.
    pub fn availability(&self, product: Option<Product>) -> Availability {
        match self.state {
            CapabilityState::Unsupported | CapabilityState::NotApplicable => {
                Availability::Unsupported
            }
            _ if product.is_some_and(|product| !self.supported_products.contains(&product)) => {
                Availability::Unsupported
            }
            CapabilityState::Supported | CapabilityState::Partial => Availability::Supported,
            CapabilityState::Unknown => Availability::Unknown,
        }
    }
}

impl ExchangeCapabilities {
    /// Whether its order books can be asked for as changes.
    pub fn book_changes(&self) -> bool {
        self.features
            .realtime
            .get(Channel::OrderBook.as_str())
            .is_some_and(|feature| feature.update_modes.contains(&UpdateMode::Delta))
    }
}

impl Capabilities {
    /// The exchange `id` (any case).
    pub fn exchange(&self, id: &str) -> Option<&ExchangeCapabilities> {
        let id = id.trim();
        self.exchanges
            .iter()
            .find(|exchange| exchange.exchange.eq_ignore_ascii_case(id))
    }

    /// Whether `exchange` serves `operation` (for `product` when given).
    pub fn snapshot(
        &self,
        exchange: &str,
        operation: Operation,
        product: Option<Product>,
    ) -> Availability {
        self.exchange(exchange)
            .and_then(|exchange| exchange.features.snapshot.get(operation.feature()))
            .map_or(Availability::Unknown, |feature| {
                feature.availability(product)
            })
    }

    /// Whether `exchange` streams `channel` (for `product` when given).
    pub fn realtime(
        &self,
        exchange: &str,
        channel: Channel,
        product: Option<Product>,
    ) -> Availability {
        self.exchange(exchange)
            .and_then(|exchange| exchange.features.realtime.get(channel.as_str()))
            .map_or(Availability::Unknown, |feature| {
                feature.availability(product)
            })
    }

    /// Whether live candles of `product` can be had on `exchange`: it streams
    /// them, or trades, which candles are made of ([`Ferris::candles`]).
    fn live_candles(&self, exchange: &str, product: Product) -> Availability {
        match self.realtime(exchange, Channel::Ohlcv, Some(product)) {
            Availability::Unsupported
                if self.realtime(exchange, Channel::Trades, Some(product))
                    == Availability::Supported =>
            {
                Availability::Supported
            }
            streamed => streamed,
        }
    }

    /// Whether the last days of `exchange`'s liquidations can be asked for
    /// ([`Ferris::recorded_liquidations`]): it has a history of them.
    pub fn records_liquidations(&self, exchange: &str) -> bool {
        let listed = self.exchange(exchange);
        let history = listed.and_then(|listed| listed.history.as_ref());
        history
            .and_then(|history| history.get(Metric::Liquidations.id()))
            .is_some_and(HistoryOffer::is_given)
    }

    /// Where `exchange`'s liquidations are read from (for markets of
    /// `product` when given), by what its `liquidations` channel says:
    ///
    /// - advertised (`supported`, or `partial`: Binance, whose stream
    ///   undercounts): the channel, one topic for every market where its
    ///   `marketScope` is `allMarkets`, else one per market;
    /// - denied, or not described at all: none, with the reason the
    ///   backend gives where it gives one. That includes a venue whose
    ///   prints are marked in its REST history alone (Phoenix): its live
    ///   trades never will be.
    pub fn liquidations(&self, exchange: &str, product: Option<Product>) -> LiquidationSource {
        let feature = self.exchange(exchange).and_then(|exchange| {
            exchange
                .features
                .realtime
                .get(Channel::Liquidations.as_str())
        });
        let Some(feature) = feature else {
            return LiquidationSource::None(None);
        };
        match feature.availability(product) {
            Availability::Supported => LiquidationSource::Channel {
                every_market: feature.market_scope.as_deref() == Some("allMarkets"),
                partial: feature.state == CapabilityState::Partial,
                note: feature.message.clone(),
            },
            Availability::Unknown | Availability::Unsupported => {
                LiquidationSource::None(feature.message.clone().or_else(|| feature.reason.clone()))
            }
        }
    }
}

/// Where an exchange's liquidations are read from
/// ([`Capabilities::liquidations`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiquidationSource {
    /// Ferris's `liquidations` channel.
    Channel {
        /// One topic carries every market's
        /// ([`Ferris::exchange_liquidations`]), and a topic that names a
        /// market is refused; else each market has its own
        /// ([`Ferris::liquidations`]).
        every_market: bool,
        /// The channel does not carry every liquidation (Binance
        /// publishes at most one per market per second).
        partial: bool,
        /// What the backend says of the source and its limits.
        note: Option<String>,
    },
    /// The exchange publishes none, and why where the backend says.
    None(Option<String>),
}

/// What a feature needs of a market's exchange: an operation, a realtime
/// channel, or both (the old app's `FerrisCapabilityRequirement`). The
/// Trade Stream needs realtime `trades` only; its REST history is an
/// optional head start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Requirement {
    pub snapshot: Option<Operation>,
    pub realtime: Option<Channel>,
}

impl Requirement {
    /// Candles as [`Ferris::candles`] gives them: their history, and live
    /// ones, streamed or made of streamed trades.
    pub fn candles() -> Self {
        Self {
            snapshot: Some(Operation::FetchOhlcv),
            realtime: Some(Channel::Ohlcv),
        }
    }

    /// Realtime `channel` only.
    pub fn realtime(channel: Channel) -> Self {
        Self {
            snapshot: None,
            realtime: Some(channel),
        }
    }

    /// REST `operation` only.
    pub fn snapshot(operation: Operation) -> Self {
        Self {
            snapshot: Some(operation),
            realtime: None,
        }
    }

    /// Whether markets of `product` on `exchange` meet it (the old
    /// `getCapabilityRequirementAvailability`): an explicit denial of either
    /// part wins over unknown metadata, which wins over support. Callers
    /// that must stay backward compatible exclude only `Unsupported`.
    pub fn availability(
        &self,
        capabilities: &Capabilities,
        exchange: &str,
        product: Product,
    ) -> Availability {
        let snapshot = self.snapshot.map_or(Availability::Supported, |operation| {
            capabilities.snapshot(exchange, operation, Some(product))
        });
        let realtime = match self.realtime {
            None => Availability::Supported,
            Some(Channel::Ohlcv) => capabilities.live_candles(exchange, product),
            Some(channel) => capabilities.realtime(exchange, channel, Some(product)),
        };
        match (snapshot, realtime) {
            (Availability::Unsupported, _) | (_, Availability::Unsupported) => {
                Availability::Unsupported
            }
            (Availability::Unknown, _) | (_, Availability::Unknown) => Availability::Unknown,
            _ => Availability::Supported,
        }
    }
}

/// The key the capabilities are asked for by.
pub(super) const CAPABILITIES: &str = "ferris:capabilities";

/// How often capabilities are refetched while something watches them.
const REFRESH: Duration = Duration::from_secs(5 * 60);

impl Ferris {
    /// The capabilities request: shared, cached and refreshed every five
    /// minutes while watched.
    pub fn capabilities_query(&self) -> QuerySpec<Capabilities> {
        let (http, books) = (self.http.clone(), self.books.clone());
        QuerySpec::new(CAPABILITIES, move || {
            let (http, books) = (http.clone(), books.clone());
            async move {
                let capabilities = http.get::<Capabilities>("/v1/capabilities").await?;
                books.learn(&capabilities);
                Ok(capabilities)
            }
        })
        .refresh_every(REFRESH)
        .keep_equal()
        .kept_on(
            &self.shelf,
            self.shelved("capabilities"),
            Kept {
                write: |document| serde_json::to_vec(document).ok(),
                read: |bytes| serde_json::from_slice(bytes).ok(),
                make: |document: Capabilities| document,
                for_its_interval: false,
            },
        )
        .subject(Subject {
            exchange: String::new(),
            name: "Capabilities".to_owned(),
            detail: "What each exchange supports".to_owned(),
        })
    }

    /// The capabilities: the cached copy while fresh, else fetched.
    pub async fn capabilities(&self) -> Result<Rc<Capabilities>, ApiError> {
        self.queries.get(self.capabilities_query()).await
    }

    /// Whether the capabilities say that `exchange` does not serve
    /// `requirement` for `product`. Unread capabilities refuse nothing, and
    /// the last run's do not either: what they let through is not waited
    /// for, what they would refuse is asked of this run's.
    pub async fn refuses(
        &self,
        requirement: Requirement,
        exchange: &str,
        product: Product,
    ) -> bool {
        let refused = |document: &Capabilities| {
            requirement.availability(document, exchange, product) == Availability::Unsupported
        };
        let last = self.queries.recalled(self.capabilities_query()).await;
        if last.is_some_and(|document| !refused(&document)) {
            return false;
        }
        let known = self.capabilities().await;
        // All that waited go now, a chart's candles first: the connection the
        // capabilities came by is free, and one of its own takes another
        // several round trips to open.
        if requirement != Requirement::snapshot(Operation::FetchOhlcv) {
            timer(CANDLES_AHEAD).await;
        }
        known.is_ok_and(|document| refused(&document))
    }

    /// Watches the capabilities (refreshed while watched).
    pub fn watch_capabilities(&self) -> Watch<Capabilities> {
        self.queries.watch(self.capabilities_query())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_document_kept_for_the_next_run_reads_as_the_one_it_was() {
        let document: Capabilities = serde_json::from_value(json!({ "exchanges": [{
            "exchange": "bybit",
            "features": {
                "fetchMarkets": { "state": "supported", "supportedProducts": ["perp", "warrant"] },
                "fetchTrades": { "state": "someday", "reason": "why", "message": "what" },
                "unread": 5,
                "realtime": {
                    "trades": {
                        "state": "partial", "marketScope": "allMarkets",
                        "mode": "polling", "pollIntervalMs": 500,
                        "updateModes": ["snapshot", "delta", "someday"],
                        "timeframes": { "perp": ["1m", "1M", "a while"], "warrant": [] },
                    },
                    "news": {
                        "state": "notApplicable", "mode": "pigeon", "timeframes": ["1m"],
                    },
                },
            },
            "marketStats": { "fields": { "perp": ["funding"] }, "pollIntervalMs": 15_000 },
            "history": {
                "openInterest": {
                    "state": "partial", "reason": "recorded by Ferris", "from": 1_798_700_000_000_i64,
                    "intervals": ["5m", "2d"], "products": ["perp"],
                },
                "mood": { "state": "someday" },
                "unread": 5,
            },
        }, { "exchange": "bare" }] }))
        .unwrap();
        let kept = serde_json::to_vec(&document).unwrap();
        assert_eq!(
            serde_json::from_slice::<Capabilities>(&kept).unwrap(),
            document
        );
        // What it says is told from what it does not.
        let bybit = &document.exchanges[0].features;
        assert_eq!((bybit.snapshot.len(), bybit.realtime.len()), (2, 2));
        let pasts = |at: usize| document.exchanges[at].history.as_ref().map(BTreeMap::len);
        assert_eq!((pasts(0), pasts(1)), (Some(2), None));
        // The bar lengths it can read, none of a product it leaves out, and
        // nothing said where there is no such list.
        let listed = |name: &str, product| bybit.realtime[name].timeframes(product);
        let month = Timeframe::parse("1M").expect("a month");
        assert_eq!(
            listed("trades", Product::Perp),
            Some(vec![Timeframe::M1, month])
        );
        assert_eq!(listed("trades", Product::Spot), Some(Vec::new()));
        assert_eq!(listed("news", Product::Perp), None);
    }

    #[test]
    fn live_candles_can_be_had_where_trades_stream() {
        let every = json!({ "state": "supported", "supportedProducts": ["perp"] });
        let none = json!({ "state": "unsupported" });
        let exchange = |name: &str, ohlcv: &Value, trades: &Value| {
            json!({ "exchange": name, "features": {
                "fetchOhlcv": every, "realtime": { "ohlcv": ohlcv, "trades": trades },
            } })
        };
        let document: Capabilities = serde_json::from_value(json!({ "exchanges": [
            exchange("lighterxyz", &none, &every),
            exchange("nado", &none, &none),
            exchange("bybit", &every, &every),
        ] }))
        .unwrap();
        let candles = |exchange: &str| {
            Requirement::candles().availability(&document, exchange, Product::Perp)
        };
        assert_eq!(candles("lighterxyz"), Availability::Supported);
        assert_eq!(candles("nado"), Availability::Unsupported);
        assert_eq!(candles("bybit"), Availability::Supported);
        // It still streams no candles of its own.
        assert_eq!(
            document.realtime("lighterxyz", Channel::Ohlcv, None),
            Availability::Unsupported
        );
    }
}
