//! The Ferris WebSocket protocol (`/v1/ws`): JSON text frames.
//!
//! Client frames:
//!
//! ```json
//! {"op":"subscribe","channel":"trades","exchange":"binance","symbol":"BTC/USDT","params":{}}
//! {"op":"subscribe","channel":"liquidations","exchange":"bybit","symbol":"BTC/USDT:USDT","params":{"category":"linear"}}
//! {"op":"subscribe","channel":"liquidations","exchange":"binance","params":{}}
//! {"op":"subscribe","channel":"marketstats","exchange":"binance","params":{},"marketIds":null,"fields":["funding"]}
//! {"op":"subscribe","channel":"orderbook","exchange":"bybit","symbol":"BTC/USDT:USDT","params":{"levels":200},"mode":"delta"}
//! {"op":"unsubscribe", ...the same members...}
//! {"op":"ping"}
//! ```
//!
//! A `liquidations` topic of a venue whose source is one stream for every
//! market (Binance) has no `symbol` ([`FerrisTopic::all_markets`]); the
//! server names it `"symbol":"*"`, and so does its key here.
//!
//! Server frames carry a `type`: `pong`; `subscribed` / `alreadySubscribed`
//! / `unsubscribed` with the `topic`; `warning` / `error` with `code`,
//! `message` and, when about one, the `topic`; `marketstats` envelopes
//! (snapshot or delta of a statistics projection). Market data frames name
//! their `channel` and echo the `topic` with the `data`.
//!
//! An `orderbook` topic asked for with `"mode":"delta"` ([`BookChanges`])
//! gets frames with a `mode` and a `revision` beside the `data`: the whole
//! book first (`snapshot`), then what changed in it (`delta`, with the
//! `previousRevision` it applies to). The order book feed puts them together.
//!
//! A frame is routed by the key of the topic it echoes, computed exactly as
//! for the subscription: exchange lower-cased, symbol as requested, params
//! canonical. A symbol alias (the server echoing `BTC/USDT:USDT` for a
//! `BTC/USDT` request) therefore does not route: repair aliases where the
//! market is selected, never by loosening routing here. The socket does
//! report it: the unrouted key, and the acknowledged topic of the same
//! channel and exchange it most likely belongs to, are in its status.
//!
//! An acknowledgement names no channel, so it is the one subscribed topic
//! with its exchange, symbol and params. When several are (a market's
//! `trades` and its `liquidations` differ by nothing else), it cannot say
//! which: the socket is given them all and marks the first still waiting
//! ([`Inbound::AcknowledgedOne`]), each of them getting one in its turn.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use serde_json::{Map, Value, json};

use nsh_core::websocket::WebSocketData;

use super::Capabilities;
use crate::data::net::{
    ApiError, Inbound, ReplacedBy, Route, SocketProtocol, Subject, canonical_json,
};

/// A market data channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Trades,
    OrderBook,
    Ohlcv,
    /// Rejected by the deployed backend today (no ticker capability); kept
    /// so capability checks can name it.
    Ticker,
    /// Forced executions (liquidations and deleverages), where the venue
    /// publishes them: one topic per market, or one for every market
    /// ([`FerrisTopic::all_markets`]). Since the backend of 2026-12-10.
    Liquidations,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trades => "trades",
            Self::OrderBook => "orderbook",
            Self::Ohlcv => "ohlcv",
            Self::Ticker => "ticker",
            Self::Liquidations => "liquidations",
        }
    }

    /// Its name for people (the connection panel).
    pub fn label(self) -> &'static str {
        match self {
            Self::Trades => "Trades",
            Self::OrderBook => "Order book",
            Self::Ohlcv => "Candles",
            Self::Ticker => "Price",
            Self::Liquidations => "Liquidations",
        }
    }

    pub const ALL: [Self; 5] = [
        Self::Trades,
        Self::OrderBook,
        Self::Ohlcv,
        Self::Ticker,
        Self::Liquidations,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|channel| channel.as_str() == name)
    }
}

/// The statistics channel, whose topics are scopes rather than symbols.
const MARKET_STATS: &str = "marketstats";
/// The symbol the server gives a topic of every market of an exchange.
pub const ALL_MARKETS: &str = "*";

/// What can be subscribed to.
#[derive(Clone, Debug, PartialEq)]
pub enum FerrisTopic {
    /// One market's channel. Every param that changes what the server sends
    /// (book `levels`, candle `timeframe`, `category`) belongs in `params`.
    Market {
        channel: Channel,
        exchange: String,
        symbol: String,
        params: Map<String, Value>,
    },
    /// A statistics projection: an exchange scope's markets (all of them, or
    /// the selected ids) and fields.
    MarketStats {
        exchange: String,
        params: Map<String, Value>,
        market_ids: Option<Vec<String>>,
        fields: Vec<String>,
    },
}

impl FerrisTopic {
    /// `channel` of `symbol` on `exchange`; `params` is an object or null.
    pub fn market(
        channel: Channel,
        exchange: &str,
        symbol: &str,
        params: Value,
    ) -> Result<Self, ApiError> {
        let symbol = symbol.trim();
        if symbol.is_empty() {
            return Err(ApiError::invalid_request("a Ferris topic needs a symbol"));
        }
        Ok(Self::Market {
            channel,
            exchange: exchange_id(exchange)?,
            symbol: symbol.to_owned(),
            params: params_object(params)?,
        })
    }

    /// `channel` of every market of `exchange` at once, for a channel a
    /// venue serves as one stream (Binance's `liquidations`): a market
    /// topic with no symbol of its own, which the server names
    /// [`ALL_MARKETS`].
    pub fn all_markets(channel: Channel, exchange: &str, params: Value) -> Result<Self, ApiError> {
        Self::market(channel, exchange, ALL_MARKETS, params)
    }

    /// The statistics projection of `fields` for the `market_ids` (none:
    /// every market) of `exchange`'s scope `params`. Ids and fields are
    /// sorted and deduplicated, as the server keys its projections.
    pub fn market_stats(
        exchange: &str,
        params: Value,
        market_ids: impl IntoIterator<Item = String>,
        fields: impl IntoIterator<Item = String>,
    ) -> Result<Self, ApiError> {
        let fields = sorted(fields);
        if fields.is_empty() {
            return Err(ApiError::invalid_request("a statistics topic needs fields"));
        }
        let market_ids = sorted(market_ids);
        Ok(Self::MarketStats {
            exchange: exchange_id(exchange)?,
            params: params_object(params)?,
            // The server rejects an empty list; omitting it means all markets.
            market_ids: (!market_ids.is_empty()).then_some(market_ids),
            fields,
        })
    }

    pub fn exchange(&self) -> &str {
        match self {
            Self::Market { exchange, .. } | Self::MarketStats { exchange, .. } => exchange,
        }
    }

    pub fn channel(&self) -> &str {
        match self {
            Self::Market { channel, .. } => channel.as_str(),
            Self::MarketStats { .. } => MARKET_STATS,
        }
    }

    /// The channel and exchange of a [`Self::key`] (`trades:binance`): what
    /// an alias of the same market keeps while its symbol or params differ.
    /// Neither contains a `:` (channels are fixed names, exchanges ids),
    /// so they are the key's first two fields.
    pub fn scope_of(key: &str) -> Option<&str> {
        let (end, _) = key.match_indices(':').nth(1)?;
        Some(&key[..end])
    }

    /// The identity two equal subscriptions share.
    pub fn key(&self) -> String {
        match self {
            Self::Market {
                channel,
                exchange,
                symbol,
                params,
            } => format!(
                "{}:{exchange}:{symbol}:{}",
                channel.as_str(),
                canonical_json(&Value::Object(params.clone()))
            ),
            Self::MarketStats {
                exchange,
                params,
                market_ids,
                fields,
            } => format!(
                "{MARKET_STATS}:{exchange}:{}:{}:{}",
                canonical_json(&Value::Object(params.clone())),
                json!(market_ids),
                json!(fields)
            ),
        }
    }

    /// What the connection panel calls it: its exchange, its symbol (or
    /// how many markets a statistics projection covers) and what is asked
    /// of it (`Order book · 50 levels`).
    pub fn subject(&self) -> Subject {
        match self {
            Self::Market {
                channel,
                exchange,
                symbol,
                params,
            } => Subject {
                exchange: exchange.clone(),
                name: if symbol == ALL_MARKETS {
                    "All markets".to_owned()
                } else {
                    symbol.clone()
                },
                detail: described([channel.label().to_owned(), params_label(params)]),
            },
            Self::MarketStats {
                exchange,
                params,
                market_ids,
                fields,
            } => Subject {
                exchange: exchange.clone(),
                name: match market_ids {
                    None => "All markets".to_owned(),
                    Some(ids) if ids.len() == 1 => "1 market".to_owned(),
                    Some(ids) => format!("{} markets", ids.len()),
                },
                detail: described([
                    "Statistics stream".to_owned(),
                    fields.join(", "),
                    params_label(params),
                ]),
            },
        }
    }

    fn frame(&self, op: &str) -> Value {
        match self {
            Self::Market {
                channel,
                exchange,
                symbol,
                params,
            } if symbol == ALL_MARKETS => json!({
                "op": op,
                "channel": channel.as_str(),
                "exchange": exchange,
                "params": params,
            }),
            Self::Market {
                channel,
                exchange,
                symbol,
                params,
            } => json!({
                "op": op,
                "channel": channel.as_str(),
                "exchange": exchange,
                "symbol": symbol,
                "params": params,
            }),
            Self::MarketStats {
                exchange,
                params,
                market_ids,
                fields,
            } => json!({
                "op": op,
                "channel": MARKET_STATS,
                "exchange": exchange,
                "params": params,
                "marketIds": market_ids,
                "fields": fields,
            }),
        }
    }
}

/// An exchange id as Ferris reads it: trimmed, lower case, not empty.
pub(super) fn exchange_id(exchange: &str) -> Result<String, ApiError> {
    let id = exchange.trim().to_ascii_lowercase();
    if id.is_empty() {
        return Err(ApiError::invalid_request(
            "a Ferris topic needs an exchange",
        ));
    }
    Ok(id)
}

/// Request params as Ferris reads them: an object (null is none).
pub(super) fn params_object(params: Value) -> Result<Map<String, Value>, ApiError> {
    match params {
        Value::Null => Ok(Map::new()),
        Value::Object(params) => Ok(params),
        _ => Err(ApiError::invalid_request("Ferris params must be an object")),
    }
}

/// Request params in a few words, for people: `50 levels`, `1m`,
/// `linear`, and `name=value` for the rest.
pub(super) fn params_label(params: &Map<String, Value>) -> String {
    let words = params.iter().map(|(name, value)| {
        let value = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        match name.as_str() {
            "levels" => format!("{value} levels"),
            "timeframe" | "category" | "type" => value,
            _ => format!("{name}={value}"),
        }
    });
    described(words)
}

/// The parts that say something, joined as the connection panel shows them.
pub(super) fn described(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn sorted(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut items: Vec<String> = items.into_iter().collect();
    items.sort_unstable();
    items.dedup();
    items
}

/// One data frame as every subscriber of its topic receives it.
#[derive(Clone, Debug)]
pub struct FerrisPush {
    channel: String,
    envelope: Value,
}

impl FerrisPush {
    /// `trades`, `orderbook`, `ohlcv`, `liquidations` or `marketstats`.
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// The payload of a market data frame (`data`); null when absent.
    pub fn data(&self) -> &Value {
        self.envelope.get("data").unwrap_or(&Value::Null)
    }

    /// The whole frame. A statistics envelope's members (`mode`,
    /// `generation`, `revision`, `previousRevision`, `markets`, `updates`,
    /// `removedMarketIds`) are read from here, and an order book's `mode` and
    /// revisions.
    pub fn envelope(&self) -> &Value {
        &self.envelope
    }
}

/// Which `orderbook` topics are asked for as changes (`"mode":"delta"`),
/// which is no part of a topic's key: the server names the topic without it.
///
/// Every one is, until the capabilities have answered, so the first book of a
/// start needs no second request; after that, those of the exchanges they
/// offer it for. A server that does not know the member ignores it and sends
/// whole books; one that refuses the topic is asked for it without. Cloning
/// is cheap: every clone is the same knowledge.
#[derive(Clone, Default)]
pub struct BookChanges(Rc<RefCell<Offer>>);

enum Offer {
    /// The capabilities have not answered: the topics refused meanwhile, by
    /// their key.
    Unknown { refused: BTreeSet<String> },
    /// The exchanges it is offered for.
    Known { exchanges: BTreeSet<String> },
}

impl Default for Offer {
    fn default() -> Self {
        Self::Unknown {
            refused: BTreeSet::new(),
        }
    }
}

impl BookChanges {
    /// Takes in what the capabilities say now.
    pub(super) fn learn(&self, capabilities: &Capabilities) {
        let exchanges = capabilities
            .exchanges
            .iter()
            .filter(|exchange| exchange.book_changes())
            .map(|exchange| exchange.exchange.trim().to_ascii_lowercase())
            .collect();
        *self.0.borrow_mut() = Offer::Known { exchanges };
    }

    /// Whether `topic` is asked for as changes now.
    pub(super) fn asks(&self, topic: &FerrisTopic) -> bool {
        topic.channel() == Channel::OrderBook.as_str()
            && match &*self.0.borrow() {
                Offer::Unknown { refused } => !refused.contains(&topic.key()),
                Offer::Known { exchanges } => exchanges.contains(topic.exchange()),
            }
    }

    /// Whether the capabilities are known to offer `topic` as changes.
    pub(super) fn offered(&self, topic: &FerrisTopic) -> bool {
        matches!(&*self.0.borrow(), Offer::Known { .. }) && self.asks(topic)
    }

    /// The server refused `topic`. True if it may have been for being asked
    /// for as changes, which nothing says it knows: it is not, from now on.
    pub(super) fn refuse(&self, topic: &FerrisTopic) -> bool {
        match &mut *self.0.borrow_mut() {
            Offer::Unknown { refused } => refused.insert(topic.key()),
            Offer::Known { .. } => false,
        }
    }
}

/// The Ferris wire format for [`crate::data::net::SharedSocket`].
#[derive(Default)]
pub struct FerrisProtocol {
    books: BookChanges,
}

impl FerrisProtocol {
    pub fn new(books: BookChanges) -> Self {
        Self { books }
    }
}

impl SocketProtocol for FerrisProtocol {
    type Topic = FerrisTopic;
    type Message = FerrisPush;
    const REPLACED_BY: Option<ReplacedBy> = Some(whole_book);

    fn key(&self, topic: &FerrisTopic) -> String {
        topic.key()
    }

    fn channel<'a>(&self, topic: &'a FerrisTopic) -> &'a str {
        topic.channel()
    }

    fn subscribe_frame(&self, topic: &FerrisTopic) -> String {
        let mut frame = topic.frame("subscribe");
        if self.books.asks(topic) {
            frame["mode"] = json!("delta");
        }
        frame.to_string()
    }

    fn unsubscribe_frame(&self, topic: &FerrisTopic) -> String {
        topic.frame("unsubscribe").to_string()
    }

    fn ping_frame(&self) -> Option<String> {
        Some(r#"{"op":"ping"}"#.to_owned())
    }

    fn alias_scope<'k>(&self, key: &'k str) -> Option<&'k str> {
        FerrisTopic::scope_of(key)
    }

    fn subject(&self, topic: &FerrisTopic) -> Subject {
        topic.subject()
    }

    fn decode(&self, frame: &WebSocketData, known: &dyn Fn(&str) -> bool) -> Inbound<FerrisPush> {
        let WebSocketData::Text(text) = frame else {
            return Inbound::Malformed;
        };
        let Ok(Value::Object(frame)) = serde_json::from_str::<Value>(text) else {
            return Inbound::Malformed;
        };
        let text_of = |name: &str| {
            frame
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let kind = frame.get("type").and_then(Value::as_str);
        // A data frame names its channel in `type` (`"type":"trades"`).
        let channel = frame
            .get("channel")
            .and_then(Value::as_str)
            .or(kind)
            .and_then(Channel::parse);
        let mut keys = incoming_keys(&frame, channel, known);
        // The one topic a frame is about; none when it fits several.
        let single = |keys: &mut Vec<String>| match keys.len() {
            1 => keys.pop(),
            _ => None,
        };
        match kind {
            Some("pong") => Inbound::Pong,
            Some("subscribed" | "alreadySubscribed") => match keys.len() {
                0 => Inbound::Ignored,
                1 => Inbound::Acknowledged(keys.remove(0)),
                _ => Inbound::AcknowledgedOne(keys),
            },
            Some("unsubscribed") => match keys.len() {
                0 => Inbound::Ignored,
                1 => Inbound::Dropped(keys.remove(0)),
                _ => Inbound::DroppedOne(keys),
            },
            Some(kind @ ("warning" | "error")) => Inbound::Issue {
                key: single(&mut keys),
                fatal: kind == "error",
                code: text_of("code"),
                message: text_of("message"),
            },
            Some(MARKET_STATS) => data(MARKET_STATS, single(&mut keys), frame),
            _ => match channel {
                Some(channel) => data(channel.as_str(), single(&mut keys), frame),
                None => Inbound::Ignored,
            },
        }
    }
}

/// The topic of a frame with a whole order book, which a newer book of the
/// topic replaces: `{"type":"orderbook","topic":{..},"data":{..}}`. Not one
/// sent in changes (`mode` stands between the two), which the next change
/// builds on; and not one of a single level, whose every price the Premium /
/// Arb Chart draws.
fn whole_book(frame: &str) -> Option<&str> {
    let rest = frame.strip_prefix(r#"{"type":"orderbook","topic":"#)?;
    let (topic, _) = rest.split_once(r#","data":{"#)?;
    let single = [r#""levels":1,"#, r#""levels":1}"#];
    (topic.ends_with('}')
        && !topic.contains(r#","mode":"#)
        && !single.iter().any(|levels| topic.contains(levels)))
    .then_some(topic)
}

fn data(channel: &str, key: Option<String>, frame: Map<String, Value>) -> Inbound<FerrisPush> {
    Inbound::Data {
        route: key.map_or_else(|| Route::Channel(channel.to_owned()), Route::Topic),
        message: FerrisPush {
            channel: channel.to_owned(),
            envelope: Value::Object(frame),
        },
    }
}

/// The keys of the topics a server frame may be about, normalized as
/// subscriptions are: none when it echoes no topic (or one that is not
/// valid), and one when it names its channel or is a statistics topic. A
/// market topic in a frame without a channel (acknowledgements, issues)
/// is every `known` topic with its exchange, symbol and params, in the
/// channels' order: usually one, and several when a market's topics
/// differ by channel alone (its `trades` and its `liquidations`).
fn incoming_keys(
    frame: &Map<String, Value>,
    channel: Option<Channel>,
    known: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let read = || -> Option<Vec<String>> {
        let topic = frame.get("topic")?.as_object()?;
        let exchange = topic.get("exchange")?.as_str()?;
        let params = topic.get("params").cloned().unwrap_or(Value::Null);
        // Statistics topics carry fields and never a symbol.
        if let Some(fields) = topic.get("fields").and_then(Value::as_array)
            && !topic.contains_key("symbol")
        {
            let strings = |items: &Vec<Value>| -> Option<Vec<String>> {
                items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect()
            };
            let market_ids = match topic.get("marketIds") {
                None | Some(Value::Null) => Vec::new(),
                Some(ids) => strings(ids.as_array()?)?,
            };
            let stats = FerrisTopic::market_stats(exchange, params, market_ids, strings(fields)?);
            return Some(stats.ok().map(|topic| topic.key()).into_iter().collect());
        }
        let symbol = topic.get("symbol")?.as_str()?;
        let key_on = |channel: Channel| {
            FerrisTopic::market(channel, exchange, symbol, params.clone())
                .ok()
                .map(|topic| topic.key())
        };
        let channel = channel.or_else(|| {
            topic
                .get("channel")
                .and_then(Value::as_str)
                .and_then(Channel::parse)
        });
        Some(match channel {
            Some(channel) => key_on(channel).into_iter().collect(),
            None => Channel::ALL
                .into_iter()
                .filter_map(key_on)
                .filter(|key| known(key))
                .collect(),
        })
    };
    read().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(frame: &Value, known: &[&str]) -> Inbound<FerrisPush> {
        let known = |key: &str| known.contains(&key);
        FerrisProtocol::default().decode(&WebSocketData::Text(frame.to_string()), &known)
    }

    #[test]
    fn only_a_whole_book_of_more_than_one_level_is_replaced_by_a_newer_one() {
        let frame = |kind: &str, params: &str, between: &str| {
            format!(
                r#"{{"type":"{kind}","topic":{{"exchange":"bybit","symbol":"BTC/USDT:USDT","params":{params}}}{between},"data":{{"bids":[[1.0,2.0]],"asks":[]}}}}"#
            )
        };
        let deep = r#"{"category":"linear","levels":1000}"#;
        let book = frame("orderbook", deep, "");
        let topic = whole_book(&book).expect("a whole book");
        assert_eq!(
            serde_json::from_str::<Value>(topic).unwrap()["params"]["levels"],
            1000
        );
        assert!(whole_book(&frame("orderbook", "{}", "")).is_some());
        // Another market's book is another topic.
        assert_ne!(whole_book(&book.replace("BTC", "ETH")), Some(topic));
        for kept in [
            frame("trades", deep, ""),
            frame("ohlcv", deep, ""),
            // The Premium / Arb Chart draws every price of these.
            frame("orderbook", r#"{"levels":1}"#, ""),
            frame("orderbook", r#"{"levels":1,"type":"perp"}"#, ""),
            // A later change builds on these.
            frame("orderbook", deep, r#","mode":"snapshot","revision":1"#),
            frame(
                "orderbook",
                deep,
                r#","mode":"delta","previousRevision":1,"revision":2"#,
            ),
        ] {
            assert_eq!(whole_book(&kept), None, "{kept}");
        }
    }

    #[test]
    fn a_liquidations_topic_names_its_market_or_every_market() {
        let market = FerrisTopic::market(
            Channel::Liquidations,
            "Bybit",
            "BTC/USDT:USDT",
            json!({ "category": "linear" }),
        )
        .unwrap();
        assert_eq!(
            market.key(),
            r#"liquidations:bybit:BTC/USDT:USDT:{"category":"linear"}"#
        );
        let frame = market.frame("subscribe");
        assert_eq!(
            frame,
            json!({
                "op": "subscribe", "channel": "liquidations", "exchange": "bybit",
                "symbol": "BTC/USDT:USDT", "params": { "category": "linear" },
            })
        );

        // One stream for every market: no symbol is sent, and the server
        // names the topic `*` (as production acknowledged it, 2026-12-10).
        let all = FerrisTopic::all_markets(Channel::Liquidations, "binance", Value::Null).unwrap();
        assert_eq!(all.key(), "liquidations:binance:*:{}");
        let frame = all.frame("unsubscribe");
        assert_eq!(
            frame,
            json!({
                "op": "unsubscribe", "channel": "liquidations", "exchange": "binance",
                "params": {},
            })
        );
        assert_eq!(all.subject().name, "All markets");
        let topic = json!({ "exchange": "binance", "symbol": "*", "params": {} });
        let acknowledged = json!({ "type": "subscribed", "op": "subscribe", "topic": topic });
        assert!(matches!(
            decoded(&acknowledged, &["liquidations:binance:*:{}"]),
            Inbound::Acknowledged(key) if key == all.key()
        ));
        // Its frames route by that key, snapshot and update alike.
        let frame = json!({
            "type": "liquidations", "topic": topic, "mode": "snapshot", "data": [],
        });
        match decoded(&frame, &[]) {
            Inbound::Data {
                route: Route::Topic(key),
                message,
            } => {
                assert_eq!(key, all.key());
                assert_eq!(message.channel(), "liquidations");
                assert_eq!(message.envelope()["mode"], "snapshot");
            }
            _ => panic!("a liquidations frame is data for its topic"),
        }
    }

    #[test]
    fn an_acknowledgement_that_fits_two_channels_names_both() {
        // A market's trades and its liquidations differ by channel alone,
        // which an acknowledgement does not say.
        let topic = json!({ "exchange": "extended", "symbol": "BTC/USDC:USDC", "params": { "type": "perp" } });
        let trades = r#"trades:extended:BTC/USDC:USDC:{"type":"perp"}"#;
        let liquidations = r#"liquidations:extended:BTC/USDC:USDC:{"type":"perp"}"#;
        let acknowledged = json!({ "type": "subscribed", "op": "subscribe", "topic": topic });
        let dropped = json!({ "type": "unsubscribed", "op": "unsubscribe", "topic": topic });

        // One of them subscribed: it is that one's.
        assert!(matches!(
            decoded(&acknowledged, &[liquidations]),
            Inbound::Acknowledged(key) if key == liquidations
        ));
        assert!(matches!(
            decoded(&dropped, &[trades]),
            Inbound::Dropped(key) if key == trades
        ));
        // Both: either's, for the socket to give to the one still waiting.
        assert!(matches!(
            decoded(&acknowledged, &[trades, liquidations]),
            Inbound::AcknowledgedOne(keys) if keys == [trades, liquidations]
        ));
        assert!(matches!(
            decoded(&dropped, &[liquidations, trades]),
            Inbound::DroppedOne(keys) if keys == [trades, liquidations]
        ));
        // Neither: nobody's.
        assert!(matches!(decoded(&acknowledged, &[]), Inbound::Ignored));
        // An issue is pinned on a topic only when it can be just one.
        let refused =
            json!({ "type": "error", "code": "UPSTREAM_ERROR", "message": "down", "topic": topic });
        assert!(matches!(
            decoded(&refused, &[trades, liquidations]),
            Inbound::Issue {
                key: None,
                fatal: true,
                ..
            }
        ));
        assert!(matches!(
            decoded(&refused, &[trades]),
            Inbound::Issue { key: Some(key), .. } if key == trades
        ));
    }
}
