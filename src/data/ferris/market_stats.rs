//! Market statistics: `POST /v1/fetchMarketStats` returns every market of
//! one exchange scope with its prices, funding, 24h volume, open interest
//! and 24h price change, each field with its own state and timestamps.
//!
//! - What an exchange serves is in its capabilities' `marketStats`
//!   ([`ExchangeCapabilities::market_stats`]): the fields each product
//!   supports, the poll cadence and how long a value stays fresh, which a
//!   field Ferris reads market by market does for longer
//!   ([`StatsCapability::stale_after`]: Binance's and Aster's open
//!   interest).
//! - A *partition* is one complete request profile of an exchange (Bybit's
//!   linear perpetuals, its inverse futures, ...): the backend will list
//!   them in `marketStats.partitions`; until it does, they come from the
//!   venue's [`stats_profiles`](super::Venue::stats_profiles), ported from
//!   the old app's `marketPartitions.ts`.
//! - [`stats_scopes`] turns the capabilities into the scopes a consumer
//!   polls, and [`super::Ferris::market_stats_query`] into one shared query
//!   per scope, so every widget asking for a scope shares one request.
//!
//! Decimal values (prices, funding rates) stay the exact strings the API
//! sends ([`Decimal`]); volumes, open interest and the 24h price change
//! are JSON numbers.

use std::{collections::HashMap, rc::Rc, time::Duration};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::{
    Capabilities, CapabilityState, ExchangeCapabilities, Ferris, Operation, Product, Venue,
    protocol::{described, params_label},
    universe::KeptPart,
};
use crate::data::net::{QuerySpec, Subject, canonical_json};

/// A statistics field, as the API names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatsFieldName {
    Funding,
    IndexPrice,
    LastPrice,
    LastSettledFunding,
    MarkPrice,
    OpenInterest,
    PriceChange24h,
    Volume24h,
}

impl StatsFieldName {
    /// Every field, in the API's (alphabetical) order.
    pub const ALL: [Self; 8] = [
        Self::Funding,
        Self::IndexPrice,
        Self::LastPrice,
        Self::LastSettledFunding,
        Self::MarkPrice,
        Self::OpenInterest,
        Self::PriceChange24h,
        Self::Volume24h,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Funding => "funding",
            Self::IndexPrice => "indexPrice",
            Self::LastPrice => "lastPrice",
            Self::LastSettledFunding => "lastSettledFunding",
            Self::MarkPrice => "markPrice",
            Self::OpenInterest => "openInterest",
            Self::PriceChange24h => "priceChange24h",
            Self::Volume24h => "volume24h",
        }
    }

    /// Its name in a sentence (`open interest`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Funding => "funding",
            Self::IndexPrice => "index price",
            Self::LastPrice => "last price",
            Self::LastSettledFunding => "last settled funding",
            Self::MarkPrice => "mark price",
            Self::OpenInterest => "open interest",
            Self::PriceChange24h => "24h price change",
            Self::Volume24h => "24h volume",
        }
    }
}

impl Product {
    /// The API's name for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Perp => "perp",
            Self::Future => "future",
            Self::Spot => "spot",
            Self::Option => "option",
            Self::Other => "other",
        }
    }
}

// Capabilities.

/// An exchange's statistics contract (`marketStats` when supported).
#[derive(Clone, Debug, PartialEq)]
pub struct StatsCapability {
    /// The primary scope.
    pub scope: StatsScope,
    /// Every scope the exchange can serve; the primary one when not listed.
    pub supported_scopes: Vec<StatsScope>,
    /// The backend's own request profiles, once it sends them.
    pub partitions: Option<Vec<Partition>>,
    /// How often the backend refreshes the statistics.
    pub poll_interval: Duration,
    /// How long after its receipt a value counts as stale, in milliseconds,
    /// but for the fields with a time of their own: see
    /// [`Self::stale_after`].
    pub stale_after_ms: f64,
    /// The time of each field that has its own, by field name.
    pub field_stale_after_ms: HashMap<String, f64>,
    /// Field support by product name, then field name.
    fields: HashMap<String, HashMap<String, FieldSupport>>,
}

/// Whether a product's field is served.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FieldSupport {
    pub state: CapabilityState,
    #[serde(default)]
    pub reason: Option<String>,
}

/// An exchange and the request parameters of one of its scopes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StatsScope {
    pub exchange: String,
    #[serde(default)]
    pub params: Map<String, Value>,
}

/// `marketStats` as sent, before it is checked.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCapability {
    state: CapabilityState,
    scope: StatsScope,
    #[serde(default)]
    supported_scopes: Option<Vec<StatsScope>>,
    #[serde(default)]
    partitions: Option<Vec<Partition>>,
    #[serde(default)]
    fields: HashMap<String, HashMap<String, FieldSupport>>,
    poll_interval_ms: u64,
    stale_after_ms: u64,
    #[serde(default)]
    field_stale_after_ms: HashMap<String, f64>,
}

impl ExchangeCapabilities {
    /// Its statistics contract, when the exchange serves statistics.
    /// `None` when it does not, or when the contract cannot be read
    /// (logged): a scope with no usable cadence is not offered.
    pub fn market_stats(&self) -> Option<StatsCapability> {
        let state = self.market_stats.get("state").and_then(Value::as_str);
        if state != Some("supported") {
            return None;
        }
        let raw = match RawCapability::deserialize(&self.market_stats) {
            Ok(raw) => raw,
            Err(error) => {
                log::warn!(
                    "Ferris capabilities: unreadable marketStats for `{}`: {error}",
                    self.exchange
                );
                return None;
            }
        };
        if raw.state != CapabilityState::Supported
            || raw.poll_interval_ms == 0
            || raw.stale_after_ms == 0
        {
            log::warn!(
                "Ferris capabilities: `{}` statistics need positive poll and stale intervals",
                self.exchange
            );
            return None;
        }
        let supported_scopes = raw
            .supported_scopes
            .filter(|scopes| !scopes.is_empty())
            .unwrap_or_else(|| vec![raw.scope.clone()]);
        Some(StatsCapability {
            scope: raw.scope,
            supported_scopes,
            partitions: raw.partitions,
            poll_interval: Duration::from_millis(raw.poll_interval_ms),
            stale_after_ms: raw.stale_after_ms as f64,
            field_stale_after_ms: raw.field_stale_after_ms,
            fields: raw.fields,
        })
    }
}

impl StatsCapability {
    /// Whether `product`'s `field` is served (`None`: not described).
    pub fn field(&self, product: Product, field: StatsFieldName) -> Option<&FieldSupport> {
        self.fields.get(product.as_str())?.get(field.as_str())
    }

    /// Whether `product`'s `field` is supported.
    pub fn serves(&self, product: Product, field: StatsFieldName) -> bool {
        self.field(product, field)
            .is_some_and(|support| support.state == CapabilityState::Supported)
    }

    /// How long after its receipt `product`'s `field` counts as stale, in
    /// milliseconds: the field's own time where it has one. That is of what
    /// Ferris reads market by market, which options are not, so theirs keep
    /// the general one.
    pub fn stale_after(&self, product: Product, field: StatsFieldName) -> f64 {
        self.field_stale_after_ms
            .get(field.as_str())
            .filter(|_| product != Product::Option)
            .copied()
            .unwrap_or(self.stale_after_ms)
    }
}

// Partitions.

/// One complete request profile of an exchange: its own identity, label,
/// product and statistics parameters (`None`: it has no statistics).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Partition {
    pub id: String,
    pub label: String,
    pub product: Product,
    #[serde(default)]
    pub stats_params: Option<Map<String, Value>>,
}

/// `exchange`'s partitions: the backend's when it lists them, else the
/// venue's fallback profiles once per advertised scope dimension (scope parameters
/// other than `category` and `type`, which the profiles already say).
fn partitions(exchange: &str, capability: &StatsCapability) -> Vec<Partition> {
    if let Some(partitions) = &capability.partitions {
        return partitions.clone();
    }
    let mut dimensions: Vec<(String, Map<String, Value>)> = Vec::new();
    for scope in &capability.supported_scopes {
        let params: Map<String, Value> = scope
            .params
            .iter()
            .filter(|(key, _)| *key != "category" && *key != "type")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let key = canonical_json(&Value::Object(params.clone()));
        if !dimensions.iter().any(|(seen, _)| *seen == key) {
            dimensions.push((key, params));
        }
    }
    if dimensions.is_empty() {
        dimensions.push(("{}".to_owned(), Map::new()));
    }
    let mut result = Vec::new();
    for &(id, label, product, params) in Venue::of(exchange).stats_profiles {
        for (key, dimension) in &dimensions {
            let mut stats: Map<String, Value> = params
                .iter()
                .map(|&(name, value)| (name.to_owned(), Value::from(value)))
                .collect();
            stats.extend(dimension.clone());
            let mut names: Vec<&String> = dimension.keys().collect();
            names.sort();
            let suffix = names
                .iter()
                .map(|name| format!("{name}={}", dimension[*name]))
                .collect::<Vec<_>>()
                .join(", ");
            result.push(Partition {
                id: if key == "{}" {
                    format!("{exchange}:{id}")
                } else {
                    format!("{exchange}:{id}:{key}")
                },
                label: if suffix.is_empty() {
                    label.to_owned()
                } else {
                    format!("{label} · {suffix}")
                },
                product,
                stats_params: Some(stats),
            });
        }
    }
    result
}

/// One partition to poll: what to ask for and how to read the answer.
#[derive(Debug, PartialEq)]
pub struct MarketStatsScope {
    /// The exchange id (`bybit`).
    pub exchange: String,
    pub partition: Partition,
    /// The exchange's statistics contract.
    pub capability: Rc<StatsCapability>,
    /// The fields requested: those wanted that the scope serves.
    pub fields: Vec<StatsFieldName>,
    /// The request's parameters.
    pub params: Map<String, Value>,
    /// The request's identity, shared by everyone polling this scope.
    pub key: String,
}

/// Every scope of `capabilities` with statistics for one of `products`,
/// asking for those of `fields` it serves, in the capabilities' exchange
/// order. A partition with no statistics or none of the fields is left
/// out, and so is one listed twice (the first wins).
pub fn stats_scopes(
    capabilities: &Capabilities,
    products: &[Product],
    fields: &[StatsFieldName],
) -> Vec<MarketStatsScope> {
    let mut scopes: Vec<MarketStatsScope> = Vec::new();
    for entry in &capabilities.exchanges {
        let Some(capability) = entry.market_stats() else {
            continue;
        };
        let exchange = entry.exchange.trim().to_ascii_lowercase();
        let capability = Rc::new(capability);
        for partition in partitions(&exchange, &capability) {
            let Some(params) = partition.stats_params.clone() else {
                continue;
            };
            if !products.contains(&partition.product)
                || scopes
                    .iter()
                    .any(|scope| scope.partition.id == partition.id)
            {
                continue;
            }
            let fields: Vec<StatsFieldName> = fields
                .iter()
                .copied()
                .filter(|&field| capability.serves(partition.product, field))
                .collect();
            if fields.is_empty() {
                continue;
            }
            let params = request_params(&exchange, params);
            let key = format!(
                "ferris:fetchMarketStats:{}",
                canonical_json(&request_body(&exchange, &params, &fields))
            );
            scopes.push(MarketStatsScope {
                exchange: exchange.clone(),
                partition,
                capability: capability.clone(),
                fields,
                params,
                key,
            });
        }
    }
    scopes
}

/// The params sent for a scope: its own, or its venue's default when it
/// has none ([`Venue::stats_default_params`]: Bybit's linear category).
fn request_params(exchange: &str, params: Map<String, Value>) -> Map<String, Value> {
    let defaults = Venue::of(exchange).stats_default_params;
    if params.is_empty() && !defaults.is_empty() {
        return defaults
            .iter()
            .map(|&(name, value)| (name.to_owned(), Value::from(value)))
            .collect();
    }
    params
}

fn request_body(exchange: &str, params: &Map<String, Value>, fields: &[StatsFieldName]) -> Value {
    serde_json::json!({
        "exchange": exchange,
        "params": params,
        "fields": fields.iter().map(|field| field.as_str()).collect::<Vec<_>>(),
    })
}

/// How long a statistics request may take: whole-exchange scopes of many
/// fields are slow on the largest venues (old app measurements: 20-30s).
/// Some venues' typed scopes are large whatever they ask for, and some
/// allow a large request longer ([`Venue::stats_typed_scopes_large`],
/// [`Venue::stats_large_timeout`]: Hyperliquid).
fn request_timeout(exchange: &str, params: &Map<String, Value>, fields: usize) -> Duration {
    let venue = Venue::of(exchange);
    let large = fields >= 5 || (venue.stats_typed_scopes_large && params.contains_key("type"));
    if large {
        venue.stats_large_timeout
    } else {
        Duration::from_secs(15)
    }
}

impl Ferris {
    /// The statistics of `scope`: one shared request per scope, refetched on
    /// the scope's poll interval while watched.
    pub fn market_stats_query(&self, scope: &MarketStatsScope) -> QuerySpec<StatsSnapshot> {
        self.post_query(
            scope.key.clone(),
            Operation::FetchMarketStats,
            &request_body(&scope.exchange, &scope.params, &scope.fields),
            request_timeout(&scope.exchange, &scope.params, scope.fields.len()),
            scope.capability.poll_interval,
            Ok::<StatsSnapshot, _>,
        )
        .subject(Subject {
            exchange: scope.exchange.clone(),
            name: "All markets".to_owned(),
            detail: described([
                "Market statistics".to_owned(),
                scope
                    .fields
                    .iter()
                    .map(|field| field.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                params_label(&scope.params),
            ]),
        })
    }
}

// Snapshots.

/// One scope's statistics.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    /// When the backend made it (Unix milliseconds).
    pub timestamp: f64,
    pub markets: Vec<StatsMarket>,
    pub coverage: Coverage,
    /// What the universes of it share.
    #[serde(skip)]
    pub(super) part: KeptPart,
}

/// How complete a snapshot is.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    #[serde(default)]
    pub expected_markets: Option<f64>,
    pub returned_markets: f64,
    pub enumeration_complete: bool,
    #[serde(default)]
    pub source_failures: Vec<SourceFailure>,
}

/// A source the backend could not read for this snapshot.
#[derive(Debug, Deserialize)]
pub struct SourceFailure {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub message: String,
}

/// What a market is a price of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AssetClass {
    Crypto,
    /// A company's share, or a fund of them.
    Stock,
    Index,
    Commodity,
    Fx,
    /// A company that is not listed yet.
    PreIpo,
    Rates,
}

/// What a market's statistics say of its [`AssetClass`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filed {
    As(AssetClass),
    /// Its exchange does not say.
    Unknown,
    /// Nothing: the server is older than the classes.
    #[default]
    Unsaid,
}

impl Filed {
    pub fn class(self) -> Option<AssetClass> {
        match self {
            Self::As(class) => Some(class),
            Self::Unknown | Self::Unsaid => None,
        }
    }
}

impl<'de> Deserialize<'de> for Filed {
    /// Leniently: a class of another name is one not known here, never a
    /// snapshot that fails.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(AssetClass::deserialize(value).map_or(Self::Unknown, Self::As))
    }
}

/// One market and its statistics.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsMarket {
    pub exchange: String,
    pub symbol: String,
    pub base: String,
    pub quote: String,
    /// The market's identity across Ferris (opaque).
    pub market_id: String,
    #[serde(rename = "type")]
    pub product: Product,
    pub active: bool,
    #[serde(default)]
    pub category: Option<String>,
    /// What it is a price of: crypto, a stock, a commodity.
    #[serde(default)]
    pub asset_class: Filed,
    /// The settlement asset (`USDT`; the base for inverse contracts).
    #[serde(default)]
    pub settle: Option<String>,
    /// What its exchange calls it (`BTCUSDT_270326`; `kPEPE`, whose base
    /// reads `KPEPE`).
    #[serde(default)]
    pub exchange_market_id: Option<String>,
    /// When it expires (Unix milliseconds); none for one that does not, and
    /// from a server that does not say.
    #[serde(default, deserialize_with = "lenient_time")]
    pub expiry: Option<f64>,
    #[serde(default)]
    pub fields: StatsFields,
}

/// A market's fields; one the request did not ask for is absent.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsFields {
    #[serde(default)]
    pub funding: Option<StatsField<Funding>>,
    #[serde(default)]
    pub index_price: Option<StatsField<Price>>,
    #[serde(default)]
    pub last_price: Option<StatsField<Price>>,
    #[serde(default)]
    pub last_settled_funding: Option<StatsField<Funding>>,
    #[serde(default)]
    pub mark_price: Option<StatsField<Price>>,
    #[serde(default)]
    pub open_interest: Option<StatsField<OpenInterest>>,
    #[serde(default)]
    pub price_change24h: Option<StatsField<PriceChange>>,
    #[serde(default)]
    pub volume24h: Option<StatsField<Volume>>,
}

impl StatsFields {
    /// A price field.
    pub fn price(&self, field: StatsFieldName) -> Option<&StatsField<Price>> {
        match field {
            StatsFieldName::IndexPrice => self.index_price.as_ref(),
            StatsFieldName::LastPrice => self.last_price.as_ref(),
            StatsFieldName::MarkPrice => self.mark_price.as_ref(),
            _ => None,
        }
    }

    /// A funding field.
    pub fn funding(&self, field: StatsFieldName) -> Option<&StatsField<Funding>> {
        match field {
            StatsFieldName::Funding => self.funding.as_ref(),
            StatsFieldName::LastSettledFunding => self.last_settled_funding.as_ref(),
            _ => None,
        }
    }

    /// Any field's envelope, without its value.
    pub fn meta(&self, field: StatsFieldName) -> Option<FieldMeta<'_>> {
        match field {
            StatsFieldName::Funding | StatsFieldName::LastSettledFunding => {
                self.funding(field).map(StatsField::meta)
            }
            StatsFieldName::IndexPrice | StatsFieldName::LastPrice | StatsFieldName::MarkPrice => {
                self.price(field).map(StatsField::meta)
            }
            StatsFieldName::OpenInterest => self.open_interest.as_ref().map(StatsField::meta),
            StatsFieldName::PriceChange24h => self.price_change24h.as_ref().map(StatsField::meta),
            StatsFieldName::Volume24h => self.volume24h.as_ref().map(StatsField::meta),
        }
    }
}

/// The reason Ferris gives for a field it reads market by market and has not
/// read of this one yet: it starts with the most traded and is through
/// within minutes of its own start.
const NOT_READ_YET: &str = "not-read-yet";

/// What every field says besides its value.
#[derive(Clone, Copy, Debug)]
pub struct FieldMeta<'a> {
    pub state: FieldState,
    pub received_timestamp: Option<f64>,
    reason: Option<&'a str>,
}

impl<'a> FieldMeta<'a> {
    /// Whether Ferris has yet to read it, so that it only has to be waited
    /// for.
    pub fn not_read_yet(&self) -> bool {
        self.reason == Some(NOT_READ_YET)
    }

    /// Why there is no value, for people, when the API says.
    pub fn why(&self) -> Option<&'a str> {
        if self.not_read_yet() {
            return Some("not read yet; it comes in the first minutes, the largest markets first");
        }
        self.reason.map(str::trim).filter(|why| !why.is_empty())
    }
}

/// One field of a market.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsField<T> {
    pub state: FieldState,
    pub value: Option<T>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    /// When the exchange produced it (Unix milliseconds), if it says.
    #[serde(default)]
    pub exchange_timestamp: Option<f64>,
    /// When the backend received it (Unix milliseconds).
    #[serde(default)]
    pub received_timestamp: Option<f64>,
}

impl<T> StatsField<T> {
    /// What it says besides its value.
    pub fn meta(&self) -> FieldMeta<'_> {
        FieldMeta {
            state: self.state,
            received_timestamp: self.received_timestamp,
            reason: self.reason.as_deref(),
        }
    }

    /// Its value, when the field is available (or stale).
    pub fn usable(&self) -> Option<&T> {
        matches!(self.state, FieldState::Available | FieldState::Stale)
            .then_some(self.value.as_ref())
            .flatten()
    }
}

/// A field's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldState {
    Available,
    Stale,
    Unavailable,
    Unsupported,
    NotApplicable,
    #[serde(other)]
    Unknown,
}

/// A funding rate and its period equivalents (percent).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Funding {
    pub rate: Decimal,
    #[serde(default)]
    pub rate_unit: Option<String>,
    #[serde(default)]
    pub equivalents: Option<FundingEquivalents>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub payment_interval_ms: Option<f64>,
    /// When the venue says it is next paid (Unix milliseconds). Several
    /// venues say nothing (Hyperliquid, Extended, Lighter), and
    /// anything that is no time reads as nothing: see
    /// [`Self::next_payment`].
    #[serde(default, deserialize_with = "lenient_time")]
    pub next_payment_timestamp: Option<f64>,
}

/// A time in Unix milliseconds, read leniently: a positive number, or
/// text that is one; anything else is none, never an error (a statistics
/// snapshot must not fail for a member only a countdown reads).
fn lenient_time<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    let time = match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    };
    Ok(time.filter(|time| time.is_finite() && *time > 0.0))
}

/// A day, in milliseconds.
const DAY_MS: f64 = 86_400_000.0;

/// When funding paid every `interval_ms` is next paid after `now` (both
/// Unix milliseconds) on the schedule venues keep: the next multiple of
/// the interval from midnight UTC (00:00, 08:00 and 16:00 for eight hours;
/// the top of the hour for one). `None` for an interval that does not
/// divide a day, whose schedule is not known.
pub fn scheduled_payment(interval_ms: f64, now: f64) -> Option<f64> {
    let scheduled =
        interval_ms.is_finite() && interval_ms >= 1_000.0 && DAY_MS % interval_ms == 0.0;
    (scheduled && now.is_finite()).then(|| ((now / interval_ms).floor() + 1.0) * interval_ms)
}

/// When a funding is next paid, and who says so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NextPayment {
    /// The venue's own time (`nextPaymentTimestamp`).
    Published(f64),
    /// Counted from the payment interval ([`scheduled_payment`]).
    Scheduled(f64),
}

impl NextPayment {
    /// The time, in Unix milliseconds.
    pub fn at(self) -> f64 {
        match self {
            Self::Published(at) | Self::Scheduled(at) => at,
        }
    }
}

impl Funding {
    /// When it is next paid after `now` (Unix milliseconds): the venue's
    /// own time while that is still ahead, else the next payment its
    /// interval makes on the UTC schedule. A published time that has
    /// passed is a figure not refreshed since, not a payment to count
    /// down to. `None` when the venue says neither a time nor an interval
    /// with a known schedule.
    pub fn next_payment(&self, now: f64) -> Option<NextPayment> {
        self.next_payment_timestamp
            .filter(|at| *at > now)
            .map(NextPayment::Published)
            .or_else(|| {
                self.payment_interval_ms
                    .and_then(|interval| scheduled_payment(interval, now))
                    .map(NextPayment::Scheduled)
            })
    }
}

/// A funding rate restated per period, in percent (API-supplied; the
/// annual rate is simple, not compounded).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FundingEquivalents {
    #[serde(default)]
    pub one_hour_percent: Option<Decimal>,
    #[serde(default)]
    pub eight_hour_percent: Option<Decimal>,
    #[serde(default)]
    pub one_day_percent: Option<Decimal>,
    #[serde(default)]
    pub annualized_percent: Option<Decimal>,
}

/// A price of the base asset in the quote asset.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    pub amount: Decimal,
    pub base_asset: String,
    pub quote_asset: String,
}

/// 24h volume in the base and the quote denomination.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    #[serde(default)]
    pub base_volume: Option<f64>,
    #[serde(default)]
    pub quote_volume: Option<f64>,
}

/// Open interest as the venue reports it: an amount (base or contracts)
/// and/or a value (quote).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenInterest {
    #[serde(default)]
    pub open_interest_amount: Option<f64>,
    #[serde(default)]
    pub open_interest_value: Option<f64>,
}

/// A market's last 24 hours as one ticker observation of its venue gives
/// them. Each member is a number or null: a venue fills the ones it
/// publishes (Hyperliquid the open alone, Nado the percentage
/// alone, Bybit's options the high and low), and Ferris derives none.
/// Decoded as [`Volume`] and [`OpenInterest`] are: a member that is
/// neither a number nor null fails the snapshot.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceChange {
    /// The last traded price against the price 24 hours ago, signed, in
    /// percent (`5.771` is +5.771%).
    #[serde(default)]
    pub change_percent: Option<f64>,
    /// The highest and the lowest price traded in the 24 hours.
    #[serde(default)]
    pub high_price: Option<f64>,
    #[serde(default)]
    pub low_price: Option<f64>,
    /// The price at the start of the 24 hours.
    #[serde(default)]
    pub open_price: Option<f64>,
    /// The last trade before them.
    #[serde(default)]
    pub previous_close_price: Option<f64>,
}

/// A number that can be a price: finite and above zero.
fn priced(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value > 0.0)
}

impl PriceChange {
    /// How far the price is from where it was 24 hours ago, as a fraction
    /// (`0.05`: five percent up): the venue's own percentage, else, for a
    /// venue that publishes the day's opening price and no percentage
    /// (Hyperliquid), `mark` against that open, which is how
    /// Hyperliquid's own site measures it. `None` when the venue gives
    /// neither, or no mark price to hold against the open.
    pub fn change(&self, mark: Option<f64>) -> Option<f64> {
        if let Some(percent) = self.change_percent.filter(|percent| percent.is_finite()) {
            return Some(percent / 100.0);
        }
        let (open, mark) = (priced(self.open_price)?, priced(mark)?);
        Some((mark - open) / open).filter(|change| change.is_finite())
    }

    /// The highest price of the 24 hours, where the venue publishes it.
    pub fn high(&self) -> Option<f64> {
        priced(self.high_price)
    }

    /// The lowest price of the 24 hours, where the venue publishes it.
    pub fn low(&self) -> Option<f64> {
        priced(self.low_price)
    }
}

/// A decimal kept exactly as sent (`"0.00005"`). A number is accepted too
/// and kept as Rust writes it, which never uses an exponent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decimal(pub String);

impl Decimal {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::String(text) => Ok(Self(text)),
            Value::Number(number) => Ok(Self(
                number
                    .as_f64()
                    .map_or_else(|| number.to_string(), |n| n.to_string()),
            )),
            other => Err(serde::de::Error::custom(format!(
                "expected a decimal, found {other}"
            ))),
        }
    }
}
