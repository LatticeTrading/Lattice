//! The Liquidation Feed's settings, saved in its tab's record: `markets`
//! (the markets watched), `exchanges` (the exchanges watched whole, every
//! market of them at once), `minSize` (the least a liquidation is worth to
//! be shown and counted), `window` (how far back the totals reach) and
//! `linkColor` (the link color its markets are sent to).
//!
//! Each is left out of the saved form while it holds its default
//! (Hyperliquid's BTC/USDC perpetual; Binance; every size; an hour; blue), and
//! read leniently: an unreadable market is dropped, a repeated one kept
//! once, an exchange that is no text dropped, a size that is not one of
//! those offered read as the next one under it, a member of the wrong type
//! read as its default. An explicit empty list is kept: with no market and
//! no exchange the feed asks for a market.
//!
//! `exchanges` is newer than the rest (2026-12-10): a save from before it
//! has none and reads as the default, and a build from before it ignores
//! the member. An exchange is watched whole only where its capabilities
//! say it has one stream of every market's liquidations (Binance); named
//! here without that, it is watched for nothing.
//!
//! A market is told apart by its identity ([`MarketSelection::identity`]).

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{MarketKey, MarketSelection},
    link::{LinkColor, WidgetLink},
};

/// The minimum sizes offered: what a liquidation is worth (the notional
/// its venue or Ferris gives it), in its market's quote currency. Zero is
/// every liquidation.
pub(super) const MIN_SIZES: [u32; 7] = [0, 1_000, 10_000, 50_000, 100_000, 500_000, 1_000_000];
/// The exchanges watched whole until told otherwise: the one with a
/// stream of every market's liquidations.
const DEFAULT_EXCHANGES: [&str; 1] = ["binance"];

/// A minimum size as its select shows it: `Any`, `10K`, `1M`.
pub(super) fn size_label(size: u32) -> String {
    match size {
        0 => "Any".to_owned(),
        size if size >= 1_000_000 && size % 1_000_000 == 0 => format!("{}M", size / 1_000_000),
        size if size >= 1_000 && size % 1_000 == 0 => format!("{}K", size / 1_000),
        size => size.to_string(),
    }
}

/// How far back the totals reach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum Window {
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "15m")]
    QuarterHour,
    #[default]
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "4h")]
    FourHours,
    #[serde(rename = "24h")]
    Day,
}

impl Window {
    /// Every window, shortest first.
    pub const ALL: [Self; 5] = [
        Self::FiveMinutes,
        Self::QuarterHour,
        Self::Hour,
        Self::FourHours,
        Self::Day,
    ];
    /// The longest: how long the feed keeps a liquidation.
    pub const LONGEST: Self = Self::Day;

    /// What it is saved as, and what its select shows.
    pub const fn id(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::QuarterHour => "15m",
            Self::Hour => "1h",
            Self::FourHours => "4h",
            Self::Day => "24h",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|window| window.id() == id)
    }

    /// Its length in milliseconds.
    pub const fn millis(self) -> f64 {
        let minutes = match self {
            Self::FiveMinutes => 5.0,
            Self::QuarterHour => 15.0,
            Self::Hour => 60.0,
            Self::FourHours => 240.0,
            Self::Day => 1_440.0,
        };
        minutes * 60_000.0
    }
}

/// The market watched until told otherwise: Hyperliquid's BTC/USDC
/// perpetual, the exchange the old app's feed read.
fn default_market() -> MarketSelection {
    MarketSelection {
        exchange: "hyperliquid".into(),
        symbol: "BTC/USDC".into(),
        quote: "USDC".into(),
        request_symbol: "BTC/USDC:USDC".into(),
        exchange_symbol: "BTC/USDC:USDC".into(),
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// One Liquidation Feed's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct LiquidationFeedSettings {
    /// The markets watched, each once; `None` is the default market.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<MarketSelection>>,
    /// The exchanges watched whole, by id, each once; `None` is
    /// [`DEFAULT_EXCHANGES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    exchanges: Option<Vec<String>>,
    /// The least a liquidation is worth to be shown and counted, one of
    /// [`MIN_SIZES`]; `None` is every liquidation.
    #[serde(rename = "minSize", skip_serializing_if = "Option::is_none")]
    min_size: Option<u32>,
    /// How far back the totals reach; `None` is the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<Window>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for LiquidationFeedSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default();
        let Value::Object(members) = value else {
            return settings;
        };
        if let Some(Value::Array(list)) = members.get("markets") {
            let markets = MarketSelection::read_list(list);
            // An empty list is a choice; one naming no readable market
            // reads as the default.
            if list.is_empty() || !markets.is_empty() {
                settings = settings.with_markets(markets);
            }
        }
        if let Some(Value::Array(list)) = members.get("exchanges") {
            let exchanges: Vec<String> = list
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            // An empty list is a choice; one naming no exchange reads as
            // the default.
            if list.is_empty() || !exchanges.is_empty() {
                settings = settings.with_exchanges(exchanges);
            }
        }
        if let Some(size) = members.get("minSize").and_then(Value::as_f64)
            && size.is_finite()
        {
            // `as` saturates.
            settings = settings.with_min_size(size.max(0.0) as u32);
        }
        if let Some(window) = members
            .get("window")
            .and_then(Value::as_str)
            .and_then(Window::from_id)
        {
            settings = settings.with_window(window);
        }
        settings.with_link(WidgetLink::read(&members).color)
    }
}

impl LiquidationFeedSettings {
    /// The markets watched, in order.
    pub fn markets(&self) -> Vec<MarketSelection> {
        self.markets
            .clone()
            .unwrap_or_else(|| vec![default_market()])
    }

    /// The least a liquidation is worth to be shown and counted.
    pub fn min_size(&self) -> u32 {
        self.min_size.unwrap_or(0)
    }

    /// How far back the totals reach.
    pub fn window(&self) -> Window {
        self.window.unwrap_or_default()
    }

    /// These settings watching `markets` (each once).
    pub fn with_markets(mut self, markets: Vec<MarketSelection>) -> Self {
        let kept = MarketSelection::dedup(markets);
        self.markets = (kept != [default_market()]).then_some(kept);
        self
    }

    /// These settings with `market` watched last, unless it already is.
    pub fn adding(self, market: MarketSelection) -> Self {
        let mut markets = self.markets();
        markets.push(market);
        self.with_markets(markets)
    }

    /// These settings with `market` in place of the one `replaced` names
    /// (added last when that one is not watched). A market already watched
    /// is kept once, where it was.
    pub fn replacing(self, replaced: &MarketKey, market: MarketSelection) -> Self {
        let mut markets = self.markets();
        match markets.iter().position(|kept| kept.identity() == *replaced) {
            Some(at) => markets[at] = market,
            None => markets.push(market),
        }
        self.with_markets(markets)
    }

    /// These settings no longer watching the market `removed` names (the
    /// last one too).
    pub fn without(self, removed: &MarketKey) -> Self {
        let markets = self
            .markets()
            .into_iter()
            .filter(|kept| kept.identity() != *removed)
            .collect();
        self.with_markets(markets)
    }

    /// These settings showing and counting what is worth `size` or more:
    /// the largest of [`MIN_SIZES`] that is no more than it.
    pub fn with_min_size(mut self, size: u32) -> Self {
        let offered = MIN_SIZES
            .into_iter()
            .rev()
            .find(|offered| *offered <= size)
            .unwrap_or(0);
        self.min_size = (offered != 0).then_some(offered);
        self
    }

    /// These settings with totals reaching `window` back.
    pub fn with_window(mut self, window: Window) -> Self {
        self.window = (window != Window::default()).then_some(window);
        self
    }

    /// The exchanges watched whole, by id, in order.
    pub fn exchanges(&self) -> Vec<String> {
        self.exchanges
            .clone()
            .unwrap_or_else(|| DEFAULT_EXCHANGES.map(str::to_owned).to_vec())
    }

    /// These settings watching `exchanges` whole (each once, by its id in
    /// lower case; what is no id is dropped).
    pub fn with_exchanges(mut self, exchanges: Vec<String>) -> Self {
        let mut kept: Vec<String> = Vec::new();
        for exchange in exchanges {
            let id = exchange.trim().to_ascii_lowercase();
            if !id.is_empty() && !kept.contains(&id) {
                kept.push(id);
            }
        }
        self.exchanges = (kept != DEFAULT_EXCHANGES).then_some(kept);
        self
    }

    /// These settings watching `exchange` whole (`whole`), or no longer.
    pub fn watching(self, exchange: &str, whole: bool) -> Self {
        let id = exchange.trim().to_ascii_lowercase();
        let mut exchanges = self.exchanges();
        exchanges.retain(|kept| *kept != id);
        if whole {
            exchanges.push(id);
        }
        self.with_exchanges(exchanges)
    }

    /// The link color its markets are sent to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}
