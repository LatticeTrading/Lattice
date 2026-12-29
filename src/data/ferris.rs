//! Ferris: Lattice's market data backend, used like any external API.
//!
//! Ferris serves public market data from many exchanges through one HTTP
//! API and one multiplexed WebSocket; the app never connects to exchanges
//! for public data itself. No credentials are sent.
//!
//! - REST: `GET /v1/capabilities` and JSON `POST /v1/<operation>`
//!   ([`Operation`]). Errors come back as `{"error":{"code","message"}}`
//!   (or the same members at the top level) with the HTTP status.
//! - WebSocket: `/v1/ws`, frames described in [`protocol`].
//! - Capabilities say, per exchange, which operations, channels and
//!   products are available; check them before offering a feature
//!   ([`Capabilities::snapshot`], [`Capabilities::realtime`]).
//! - Market statistics ([`market_stats`]): every market of a scope with
//!   prices, funding, volume, open interest and 24h price change, polled
//!   through one shared query per scope ([`Ferris::market_stats_query`]);
//!   [`universe`] is the scopes polled as of one moment, with their USD
//!   volume estimates and what they say of each market's last 24 hours.
//! - Market catalogs ([`catalog`]): every market of an exchange, one
//!   shared request per listing scope ([`Ferris::catalog_query`]), which
//!   pickers offer as [`MarketSelection`]s.
//! - Trades ([`trades`]): one market's recent prints, a live topic and a
//!   snapshot shared by every widget watching it ([`Ferris::trades`]);
//!   markets are [`MarketSelection`]s, which know their topics.
//! - Liquidations ([`liquidations`]): the forced executions a venue
//!   publishes, one live topic per market or per exchange shared by every
//!   widget watching it ([`Ferris::liquidations`],
//!   [`Ferris::exchange_liquidations`]), and the ones Ferris recorded
//!   before ([`Ferris::recorded_liquidations`]); which of the two an exchange has,
//!   if any, is its capabilities' to say ([`Capabilities::liquidations`]).
//! - Candles ([`candles`]): one market's OHLCV bars at one timeframe, a
//!   live topic and its history shared by every widget charting it
//!   ([`Ferris::candles`]).
//! - Market history ([`market_history`]): the past of a market's funding,
//!   open interest, premium, ratios and liquidations, read page by page and
//!   shared by every widget showing it ([`Ferris::market_history`]); what an
//!   exchange has a past of is its capabilities' to say
//!   ([`Capabilities::history`]).
//! - The recorder ([`recorder`]): every market's open interest, price,
//!   funding and depth as Ferris last recorded them, and how far its open
//!   interest and price moved over an hour up to a week, one shared query
//!   per set of exchanges ([`Ferris::recorder_query`]).
//! - Open interest by price ([`oi_profile`]): how much of a market's was
//!   added and removed at each price over a stretch of time
//!   ([`Ferris::oi_profile_query`]).
//! - The census ([`census`]): the positions of the large accounts Ferris
//!   follows on the exchanges that publish them, with their liquidation
//!   prices, and how much of the open interest they are
//!   ([`Ferris::census_query`], [`Ferris::census_positions_query`]).
//! - Events ([`events`]): what is dated, from economic releases to exchanges'
//!   notices, around now or in a stretch of time ([`Ferris::events_query`]).
//! - What a contract is ([`contract`]): its steps, its funding, its leverage
//!   tiers, its index and what insures it ([`Ferris::watch_contract`]).
//! - How exchanges are doing ([`exchange_status`]): whether each trades by its
//!   own word, and which coins cannot be moved there
//!   ([`Ferris::exchange_status_query`]).
//! - Order books ([`order_book`]): one market's bids and asks at a depth,
//!   a live topic and a snapshot shared by every widget showing them
//!   ([`Ferris::order_book`]).
//! - Slippage ([`impact`]): what a market order of a size costs against the
//!   mid price, of up to fifty markets at once, read by Ferris from their
//!   books ([`Ferris::impact_query`]).
//! - Price pairs ([`price_pair`]): two markets' mid prices sampled
//!   together from their books, one history shared by every widget
//!   charting the pair ([`Ferris::price_pair`]).
//! - New York's close ([`us_close`]): the mark price of each of an
//!   exchange's markets when the stock exchanges there last closed
//!   ([`Ferris::us_close_query`]).
//! - Hyperliquid's wallets and vaults ranked by what they earn
//!   ([`rankings`]): the top of either list in one order, each a shared
//!   query ([`Ferris::watch_ranked`]).
//! - Hyperliquid's TWAP orders in progress ([`twaps`]): everybody's, with how
//!   much of each is filled ([`Ferris::watch_twaps`]).
//! - The apps people trade on Hyperliquid through ([`hyperliquid_apps`]):
//!   what each traded and charged over a day, a week or 30 days, a shared
//!   query each ([`Ferris::watch_hyperliquid_apps`]).
//! - Hyperliquid's own business ([`hyperliquid_network`]): its Assistance
//!   Fund, HYPE's supply and staking, its revenue and its listing auctions,
//!   one shared query ([`Ferris::watch_hyperliquid_network`]).
//! - A coin's largest pools on decentralized exchanges ([`dex_pools`]), as
//!   GeckoTerminal reports them, a shared query a coin
//!   ([`Ferris::watch_dex_pools`]).
//! - Outcome markets ([`outcomes`]): what Hyperliquid's markets say of the
//!   Fed's decisions, coins' levels and other events, and one outcome's
//!   price over time, each a shared query ([`Ferris::watch_outcomes`],
//!   [`Ferris::watch_outcome_history`]).
//! - DefiLlama ([`defillama`]): protocols and what is locked in them
//!   (TVL), which Ferris proxies and caches: the protocol list, a shared
//!   query ([`Ferris::defillama_protocols_query`]).
//! - Series ([`series`]): published figures over time from many sources in
//!   one catalog (protocols' revenue, stablecoins, yields): what there is,
//!   one series' past, and the newest values of several
//!   ([`Ferris::series_catalog_query`], [`Ferris::series_query`],
//!   [`Ferris::series_latest_query`]).
//! - Options ([`options`]): what Deribit, Bybit and Binance list, and one
//!   underlying's chain with its expiries' volatilities and max pain, in one
//!   shape for all three ([`Ferris::options_list_query`],
//!   [`Ferris::options_chain_query`]).
//! - Ethos Network ([`ethos`]): reputation markets and people's
//!   credibility scores, which Ferris proxies and caches: every market,
//!   one market's price over time, one person and their score's history,
//!   and a search of people, each a shared query
//!   ([`Ferris::ethos_markets_query`], [`Ferris::ethos_candles_query`],
//!   [`Ferris::ethos_user_query`], [`Ferris::ethos_score_query`],
//!   [`Ferris::ethos_people_query`]).
//! - The Fear & Greed Index ([`fear_greed`]): alternative.me's daily
//!   score of the crypto market's mood, which Ferris proxies and caches:
//!   the latest reading, the ones a day, a week and a month before it, and
//!   every day's since 2018, one shared query
//!   ([`Ferris::fear_greed_query`]).
//! - Shared layouts ([`layouts`]): workspaces people share under a short code,
//!   those listed in Community, a shared query ([`Ferris::community_layouts_query`]),
//!   and sharing one, fetching one, saying it was opened and removing it, each
//!   asked once ([`Ferris::share_layout`], [`Ferris::shared_layout`],
//!   [`Ferris::layout_opened`], [`Ferris::remove_layout`]).
//! - Bitcoin's network ([`bitcoin`]): fees, the mempool, mining pools,
//!   hashrate and difficulty as mempool.space reports them, which Ferris
//!   proxies and caches, each a shared query ([`Ferris::watch_bitcoin_fees`],
//!   [`Ferris::watch_bitcoin_mempool`],
//!   [`Ferris::watch_bitcoin_mempool_history`],
//!   [`Ferris::watch_bitcoin_blocks`], [`Ferris::watch_bitcoin_mining`],
//!   [`Ferris::watch_bitcoin_rewards`], [`Ferris::watch_bitcoin_overview`],
//!   [`Ferris::watch_bitcoin_epoch`], [`Ferris::watch_bitcoin_pools`],
//!   [`Ferris::watch_bitcoin_dominance`]).
//!
//! Ferris descends from a CCXT-compatible client, so its vocabulary
//! (`fetchMarkets`, unified market/ticker/trade/book/candle shapes) is
//! CCXT's; the shapes are typed by the services that use them.

pub mod bitcoin;
pub mod candles;
mod capabilities;
pub mod catalog;
pub mod census;
pub mod coin;
#[cfg(test)]
mod comeback;
pub mod contract;
pub mod correlations;
pub mod defillama;
pub mod dex_pools;
pub mod ethos;
pub mod events;
pub mod exchange_comparison;
pub mod exchange_status;
pub mod fear_greed;
pub mod funding_history;
pub mod hyperliquid_apps;
pub mod hyperliquid_network;
pub mod impact;
pub mod layouts;
pub mod liquidations;
mod market;
pub mod market_history;
pub mod market_stats;
pub mod market_totals;
pub mod oi_profile;
pub mod options;
pub mod order_book;
pub mod outcomes;
pub mod price_pair;
mod protocol;
pub mod rankings;
pub mod recorder;
mod reply;
pub mod sectors;
pub mod series;
pub mod trades;
pub mod twaps;
pub mod universe;
pub mod unusual;
pub mod us_close;
mod venues;
pub mod yields;

use std::{fmt, rc::Rc, sync::Arc, time::Duration};

use nsh_core::{time::unix_ms, websocket::WebSocketTransport};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub use candles::{Candle, CandleFeed, Timeframe, Unit, added_after};
pub use capabilities::{
    Availability, Capabilities, CapabilityState, DeliveryMode, ExchangeCapabilities, Feature,
    Features, HistoryOffer, LiquidationSource, Product, Requirement, UpdateMode,
};
pub use catalog::{
    Catalog, CatalogMarket, CatalogScope, Fees, SymbolQuery, catalog_scopes,
    merge as merge_catalogs,
};
pub use layouts::{
    CommunityLayouts, CommunityQuery, LayoutOrder, LayoutPreview, LayoutSummary, NewLayout, Period,
    PreviewPane, SharedLayout, Sharing,
};
pub use liquidations::{
    Began, Liquidation, LiquidationFeed, LiquidationRow, PositionSide, PriceKind, RecordedPage,
};
pub use market::{MarketKey, MarketSelection, MarketType, RestTarget, expires_at};
pub use market_history::{History, HistoryFeed, HistoryInterval, HistoryPoint, Metric, Past};
pub use market_stats::{
    AssetClass, Filed, MarketStatsScope, StatsFieldName, StatsSnapshot, stats_scopes,
};
pub use order_book::{
    AmountUnit, BookLevel, BookTraits, Figures, Liquidity, OrderBook, OrderBookFeed,
};
pub use price_pair::{PairSample, PricePairFeed};
pub use protocol::{ALL_MARKETS, BookChanges, Channel, FerrisProtocol, FerrisPush, FerrisTopic};
pub use reply::Credit;
pub use trades::{Forced, OrderId, Party, Side, Trade, TradeFeed, TradeRow, names_traders};
pub use venues::{CatalogProfile, SettlementVolume, StatsProfile, VENUES, Venue};

use super::net::{
    ApiError, FeedHubs, HttpClient, HttpOptions, Keep, Line, Queries, QuerySpec, Request,
    SharedSocket, Shelf, SocketConfig, SourceDetails, StatusBoard, Subscription, TaskHandle,
    TopicPhase, Turns,
};

/// The production API.
pub const PRODUCTION_HTTP: &str = "https://api.latticeterminal.com";
/// The production WebSocket.
pub const PRODUCTION_WS: &str = "wss://api.latticeterminal.com/v1/ws";

/// Where Ferris is and how long to wait for it.
#[derive(Clone)]
pub struct FerrisConfig {
    /// The HTTP origin.
    pub http_base: String,
    /// The WebSocket URL.
    pub ws_url: String,
    /// The default deadline for one request (headers and body).
    pub request_timeout: Duration,
    /// A stand-in for the platform's WebSocket stack (a test's).
    pub(crate) transport: Option<Arc<dyn WebSocketTransport>>,
}

impl fmt::Debug for FerrisConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let transport = if self.transport.is_some() {
            "a stand-in"
        } else {
            "the platform's"
        };
        formatter
            .debug_struct("FerrisConfig")
            .field("http_base", &self.http_base)
            .field("ws_url", &self.ws_url)
            .field("request_timeout", &self.request_timeout)
            .field("transport", &transport)
            .finish()
    }
}

impl FerrisConfig {
    pub fn production() -> Self {
        Self {
            http_base: PRODUCTION_HTTP.to_owned(),
            ws_url: PRODUCTION_WS.to_owned(),
            request_timeout: Duration::from_secs(15),
            transport: None,
        }
    }

    /// Production, unless the build set `LATTICE_FERRIS_HTTP` and/or
    /// `LATTICE_FERRIS_WS` (a local or staging backend). They are read at
    /// compile time, so they work in the web build too.
    pub fn from_build_env() -> Self {
        let mut config = Self::production();
        if let Some(http) = option_env!("LATTICE_FERRIS_HTTP") {
            http.clone_into(&mut config.http_base);
        }
        if let Some(ws) = option_env!("LATTICE_FERRIS_WS") {
            ws.clone_into(&mut config.ws_url);
        }
        config
    }
}

impl Default for FerrisConfig {
    fn default() -> Self {
        Self::from_build_env()
    }
}

/// A Ferris REST operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Operation {
    FetchMarkets,
    FetchMarketStats,
    FetchOrderBook,
    FetchImpact,
    FetchTrades,
    FetchOhlcv,
}

impl Operation {
    /// Its endpoint.
    pub fn path(self) -> &'static str {
        match self {
            Self::FetchMarkets => "/v1/fetchMarkets",
            Self::FetchMarketStats => "/v1/fetchMarketStats",
            Self::FetchOrderBook => "/v1/fetchOrderBook",
            Self::FetchImpact => "/v1/fetchImpact",
            Self::FetchTrades => "/v1/fetchTrades",
            Self::FetchOhlcv => "/v1/fetchOHLCV",
        }
    }

    /// Its name in an exchange's capability features.
    pub fn feature(self) -> &'static str {
        match self {
            Self::FetchMarkets => "fetchMarkets",
            Self::FetchMarketStats => "fetchMarketStats",
            Self::FetchOrderBook => "fetchOrderBook",
            Self::FetchImpact => "fetchImpact",
            Self::FetchTrades => "fetchTrades",
            Self::FetchOhlcv => "fetchOhlcv",
        }
    }
}

/// How much later than what the widgets show a market catalog takes its place
/// on a line that carries little: it is large, and rarely looked at.
const CATALOGS_BEHIND: Duration = Duration::from_secs(10);
/// What the shelf has of a line that was quick.
const QUICK: &[u8] = b"quick";

/// The Ferris client. Cloning is cheap: every clone shares one HTTP
/// client, one socket, one query hub and one set of feed hubs.
///
/// Each service module owns its part of the client (`impl Ferris` in
/// `capabilities.rs`, `catalog.rs`, `market_stats.rs`, `trades.rs`,
/// `liquidations.rs`, `candles.rs`, `order_book.rs`, `price_pair.rs`,
/// `impact.rs`): a
/// polled one makes its queries with [`Self::post_query`], or with
/// [`Self::get_query`] for a route Ferris proxies, a streaming one
/// keeps its feeds in its own hub of `feeds`, so a new service adds no
/// field here.
#[derive(Clone)]
pub struct Ferris {
    config: Rc<FerrisConfig>,
    http: HttpClient,
    line: Line,
    socket: SharedSocket<FerrisProtocol>,
    /// Shared with the socket's protocol.
    books: BookChanges,
    queries: Queries,
    feeds: FeedHubs,
    /// What the streams missed while they were cut goes out by.
    catching_up: Rc<Turns>,
    /// What candles older than a chart's oldest are asked for by.
    history: Rc<candles::History>,
    /// What the app's next run may show again: the capabilities, the market
    /// catalogs and closed candles, nothing else; and whether this run's
    /// line was quick.
    shelf: Shelf,
    /// The task that reads how quick the last run's line was.
    _recalling: Rc<TaskHandle>,
}

impl Ferris {
    /// A client for `config` that reports to `status` as `ferris.socket`
    /// and `ferris.queries`. Nothing connects until something asks for data.
    pub fn new(config: FerrisConfig, status: StatusBoard) -> Result<Self, ApiError> {
        let line = Line::default();
        let http = HttpClient::new(
            &config.http_base,
            HttpOptions {
                timeout: config.request_timeout,
                decode_error,
                line: line.clone(),
                ..HttpOptions::default()
            },
        )?;
        let ws = url::Url::parse(&config.ws_url).map_err(|error| {
            ApiError::invalid_request(format!("invalid Ferris WebSocket URL: {error}"))
        })?;
        if !matches!(ws.scheme(), "ws" | "wss") {
            return Err(ApiError::invalid_request(
                "the Ferris WebSocket URL must be ws: or wss:",
            ));
        }
        let books = BookChanges::default();
        let socket = SharedSocket::new(
            FerrisProtocol::new(books.clone()),
            SocketConfig::new(ws.as_str()),
            config.transport.clone(),
            status,
            "ferris.socket",
            "Ferris realtime",
        );
        let queries = Queries::new(status, "ferris.queries", "Ferris requests");
        let shelf = Shelf::open();
        let name = format!("{} line", http.origin());
        let (kept, known) = (shelf.clone(), line.clone());
        let recalling = TaskHandle::spawn({
            let name = name.clone();
            async move {
                let quick = kept.read(&name, |_, bytes| Some(bytes == QUICK));
                if quick.await == Some(true) {
                    known.was_quick();
                }
            }
        });
        let known = line.clone();
        shelf.keep(name, move || {
            Some(Keep {
                at_ms: unix_ms(),
                bytes: if known.is_quick() { QUICK } else { b"slow" }.to_vec(),
            })
        });
        Ok(Self {
            config: Rc::new(config),
            http,
            line,
            socket,
            books,
            queries,
            feeds: FeedHubs::default(),
            catching_up: Rc::default(),
            history: Rc::default(),
            shelf,
            _recalling: Rc::new(recalling),
        })
    }

    pub fn config(&self) -> &FerrisConfig {
        &self.config
    }

    /// What `key` goes by on the shelf: another server's answers are not
    /// this one's.
    fn shelved(&self, key: &str) -> String {
        format!("{} {key}", self.http.origin())
    }

    /// The HTTP client, for an endpoint without an [`Operation`].
    pub fn http(&self) -> &HttpClient {
        &self.http
    }

    /// The shared query hub. A service that polls Ferris (statistics,
    /// catalogs) makes its [`QuerySpec`]s here, so every widget asking for
    /// the same request shares one.
    pub fn queries(&self) -> &Queries {
        &self.queries
    }

    /// `POST`s `body` to `operation` and decodes the reply, within the
    /// configured deadline.
    pub async fn request<T: DeserializeOwned>(
        &self,
        operation: Operation,
        body: &(impl Serialize + ?Sized),
    ) -> Result<T, ApiError> {
        self.http
            .send(Request::post_json(operation.path(), body)?)
            .await
    }

    /// [`Self::request`] with its own deadline (large statistics scopes are
    /// slower than the default allows).
    pub async fn request_within<T: DeserializeOwned>(
        &self,
        operation: Operation,
        body: &(impl Serialize + ?Sized),
        timeout: Duration,
    ) -> Result<T, ApiError> {
        let request = Request::post_json(operation.path(), body)?.timeout(timeout);
        self.http.send(request).await
    }

    /// A shared `POST` of `body` to `operation` under `key`, within
    /// `timeout`, its reply read as `R` and turned into the value by
    /// `decode`, refetched every `refresh` while watched: what every polled
    /// service's query is (statistics, catalogs). It waits for its turn on
    /// the line ([`Request::can_wait`]).
    fn post_query<R, T>(
        &self,
        key: impl Into<String>,
        operation: Operation,
        body: &(impl Serialize + ?Sized),
        timeout: Duration,
        refresh: Duration,
        decode: impl Fn(R) -> Result<T, ApiError> + 'static,
    ) -> QuerySpec<T>
    where
        R: DeserializeOwned + 'static,
        T: 'static,
    {
        let http = self.http.clone();
        let behind = match operation {
            Operation::FetchMarkets => CATALOGS_BEHIND,
            _ => Duration::ZERO,
        };
        let request = Request::post_json(operation.path(), body)
            .map(|request| request.timeout(timeout).can_wait(behind));
        let decode = Rc::new(decode);
        QuerySpec::new(key, move || {
            let (http, request, decode) = (http.clone(), request.clone(), decode.clone());
            async move { decode(http.send::<R>(request?).await?) }
        })
        .refresh_every(refresh)
    }

    /// A shared `GET` of `path` under `key`, its reply read by `read`: what
    /// every service Ferris proxies asks (DefiLlama, Ethos, the Fear & Greed
    /// Index, Bitcoin's network). A `path` that is an error is what each
    /// fetch fails with, unasked. How often it is asked again is the
    /// caller's to chain.
    fn get_query<T: 'static>(
        &self,
        key: impl Into<String>,
        path: Result<String, ApiError>,
        read: fn(&Value) -> Result<T, ApiError>,
    ) -> QuerySpec<T> {
        let http = self.http.clone();
        QuerySpec::new(key, move || {
            let (http, path) = (http.clone(), path.clone());
            async move {
                let request = Request::get(path?).can_wait(Duration::ZERO);
                read(&http.send::<Value>(request).await?)
            }
        })
    }

    /// Whose books Ferris sends as changes.
    pub(super) fn book_changes(&self) -> &BookChanges {
        &self.books
    }

    /// Subscribes to a live topic on the shared socket.
    pub fn subscribe(
        &self,
        topic: FerrisTopic,
        on_message: impl Fn(&FerrisPush) + 'static,
    ) -> Subscription {
        self.socket.subscribe(topic, on_message)
    }

    /// [`Self::subscribe`], also told the topic's phase as it changes. A
    /// topic the server took says Ferris is there, so the requests an
    /// outage left unanswered are asked again ([`Queries::reachable`]).
    pub fn subscribe_with_phase(
        &self,
        topic: FerrisTopic,
        on_message: impl Fn(&FerrisPush) + 'static,
        on_phase: impl Fn(TopicPhase) + 'static,
    ) -> Subscription {
        // Weakly: the socket holds this, and the client holds the socket.
        let (queries, line) = (self.queries.downgrade(), self.line.clone());
        self.socket
            .subscribe_with_phase(topic, on_message, move |phase| {
                if matches!(phase, TopicPhase::Subscribed | TopicPhase::Live)
                    && let Some(queries) = queries.upgrade()
                {
                    queries.reachable();
                }
                if phase == TopicPhase::Subscribing {
                    line.opened();
                }
                on_phase(phase);
            })
    }

    /// Its sources in full, as they stand now, in the order the connection
    /// panel lists them: the socket with every topic, then the query hub
    /// with every watched request, each with who wants it.
    pub fn sources(&self) -> Vec<SourceDetails> {
        vec![self.socket.details(), self.queries.details()]
    }

    /// Closes the socket and drops every query (the app is going away).
    pub(crate) fn shutdown(&self) {
        self.socket.shutdown();
        self.queries.shutdown();
    }
}

/// Reads Ferris's error replies: `{"error":{"code","message"}}`, or `code`
/// and `message` at the top level.
fn decode_error(_status: u16, body: &[u8]) -> Option<(String, String)> {
    let reply: serde_json::Value = serde_json::from_slice(body).ok()?;
    let error = reply
        .get("error")
        .filter(|error| error.is_object())
        .unwrap_or(&reply);
    let code = error
        .get("code")
        .and_then(|code| code.as_str())
        .filter(|code| !code.trim().is_empty())?;
    let message = error
        .get("message")
        .and_then(|message| message.as_str())
        .unwrap_or("Ferris reported an error");
    Some((code.to_owned(), message.to_owned()))
}
