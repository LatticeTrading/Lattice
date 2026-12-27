//! The Correlation Matrix's settings, saved in its tab's record: `markets`
//! (the markets compared, in the order the matrix lists them), `timeframe`
//! (the candle interval, Ferris's name for it: `1h`), `bars` (how many
//! bars back the returns are taken from), `figure` (what a cell says of its
//! pair: `beta`) and `linkColor` (the link color its markets are sent to).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC, ETH and SOL perpetuals; hourly candles; 200 bars; the correlation;
//! blue) and read leniently:
//!
//! - `markets` that is not a list is the default markets; an entry that
//!   cannot be read, or names a market already listed, is dropped, and so
//!   is every entry past the [`MAX_MARKETS`]th. An empty list is kept: the
//!   user took every market out, and the widget asks for one;
//! - a timeframe Lattice does not know is the hourly one, and a figure it
//!   does not know the correlation;
//! - `bars` that is not a whole number is the default, and one outside
//!   [`BARS`] is held to its nearest end.

use std::ops::RangeInclusive;

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::{MarketKey, MarketSelection, Timeframe},
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{self, Choice, Offer, save},
};

/// The most markets a matrix compares.
///
/// Each market is one shared candle feed ([`Ferris::candles`]): one live
/// topic, and a history of two ranges, each asked for until its venue's cap
/// of bars a reply is past (three requests on the venues seen, sixteen at
/// the feed's own bound). Eight markets are 24 requests when the matrix
/// opens or its timeframe changes, 128 at that bound, and 28 pairs, which a
/// 320pt pane still shows by scrolling. Ferris is Lattice's backend and is
/// not metered on this side (`data::net::budget` meters the exchanges the
/// app asks directly); the smallest of those budgets, 1,200 a minute, is
/// what the bound was held well under.
///
/// [`Ferris::candles`]: crate::data::ferris::Ferris::candles
pub(crate) const MAX_MARKETS: usize = 8;

/// The bars a matrix can look back over: at least enough to give a figure
/// ([`MIN_SAMPLES`](crate::widgets::common::correlation::MIN_SAMPLES) returns and the bars
/// a quiet market skips), at most the newest bars a candle feed asks for
/// first, so a matrix is whole after one reply a market.
pub(crate) const BARS: RangeInclusive<u16> = 30..=500;
/// What Up and Down step the bars by.
pub(crate) const BARS_STEP: u16 = 10;
const DEFAULT_BARS: u16 = 200;
const DEFAULT_TIMEFRAME: Timeframe = Timeframe::H1;

/// Bybit's linear USDT perpetual of `base`, as [`MarketSelection::bybit_btc_usdt`]
/// writes BTC's.
fn bybit_perp(base: &str) -> MarketSelection {
    MarketSelection {
        symbol: format!("{base}/USDT"),
        base: base.to_owned(),
        request_symbol: format!("{base}/USDT:USDT"),
        exchange_symbol: format!("{base}USDT"),
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// The markets compared until told otherwise.
fn default_markets() -> Vec<MarketSelection> {
    ["BTC", "ETH", "SOL"].into_iter().map(bybit_perp).collect()
}

/// What a cell says of its pair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Figure {
    /// How alike the two move, from -1 to 1; the same either way round.
    #[default]
    Correlation,
    /// How far the row's market moves for each 1% of the column's.
    Beta,
}

impl Choice for Figure {
    const ALL: &'static [Self] = &[Self::Correlation, Self::Beta];

    fn id(self) -> &'static str {
        match self {
            Self::Correlation => "correlation",
            Self::Beta => "beta",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Correlation => "Correlation",
            Self::Beta => "Beta",
        }
    }
}

/// The figure as the settings panel picks it.
pub(super) const FIGURE: Offer<CorrelationSettings, Figure> = Offer {
    name: "Figure",
    choices: Figure::ALL,
    read: CorrelationSettings::figure,
    write: CorrelationSettings::with_figure,
};

/// Why a change to the markets was not made, which the widget says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The market is compared already.
    Duplicate,
    /// The matrix holds [`MAX_MARKETS`] already.
    Full,
    /// The market to change is no longer in the matrix.
    Gone,
}

impl Refused {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Duplicate => "Market already in the matrix.",
            Self::Full => "A matrix compares at most 8 markets.",
            Self::Gone => "That market is no longer in the matrix.",
        }
    }
}

/// One Correlation Matrix's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct CorrelationSettings {
    /// The markets compared, each once; `None` is the default ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<MarketSelection>>,
    /// `None` is hourly candles.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "timeframe_name"
    )]
    timeframe: Option<Timeframe>,
    /// `None` is the default lookback.
    #[serde(skip_serializing_if = "Option::is_none")]
    bars: Option<u16>,
    /// `None` is the correlation.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    figure: Option<Figure>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

/// A timeframe as settings save it: Ferris's name for it.
fn timeframe_name<S: Serializer>(
    timeframe: &Option<Timeframe>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match timeframe {
        Some(timeframe) => serializer.collect_str(timeframe),
        None => serializer.serialize_none(),
    }
}

impl From<Value> for CorrelationSettings {
    fn from(value: Value) -> Self {
        let figure = choice::read(&value, "figure", Figure::default());
        let Value::Object(members) = value else {
            return Self::default();
        };
        let markets = match members.get("markets") {
            Some(Value::Array(list)) => {
                let mut markets = MarketSelection::read_list(list);
                markets.truncate(MAX_MARKETS);
                markets
            }
            _ => default_markets(),
        };
        let timeframe = members
            .get("timeframe")
            .and_then(Value::as_str)
            .and_then(Timeframe::parse)
            .filter(|timeframe| Timeframe::ALL.contains(timeframe))
            .unwrap_or(DEFAULT_TIMEFRAME);
        let bars = members
            .get("bars")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_BARS, |bars| u16::try_from(bars).unwrap_or(u16::MAX));
        Self::default()
            .with_markets(markets)
            .with_timeframe(timeframe)
            .with_bars(bars)
            .with_figure(figure)
            .with_link(WidgetLink::read(&members).color)
    }
}

impl CorrelationSettings {
    /// The markets compared, in the matrix's order.
    pub fn markets(&self) -> Vec<MarketSelection> {
        self.markets.clone().unwrap_or_else(default_markets)
    }

    fn with_markets(mut self, markets: Vec<MarketSelection>) -> Self {
        self.markets = (markets != default_markets()).then_some(markets);
        self
    }

    /// Where the market `key` names is among `markets`.
    fn position(markets: &[MarketSelection], key: &MarketKey) -> Option<usize> {
        markets.iter().position(|kept| kept.identity() == *key)
    }

    /// These settings with `market` compared last.
    pub fn adding(self, market: MarketSelection) -> Result<Self, Refused> {
        let mut markets = self.markets();
        if Self::position(&markets, &market.identity()).is_some() {
            return Err(Refused::Duplicate);
        }
        if markets.len() >= MAX_MARKETS {
            return Err(Refused::Full);
        }
        markets.push(market);
        Ok(self.with_markets(markets))
    }

    /// These settings with `market` in place of the market `replaced`
    /// names.
    pub fn replacing(self, replaced: &MarketKey, market: MarketSelection) -> Result<Self, Refused> {
        let mut markets = self.markets();
        let at = Self::position(&markets, replaced).ok_or(Refused::Gone)?;
        let picked = market.identity();
        if picked == *replaced {
            return Ok(self);
        }
        if Self::position(&markets, &picked).is_some() {
            return Err(Refused::Duplicate);
        }
        markets[at] = market;
        Ok(self.with_markets(markets))
    }

    /// These settings without the market `key` names.
    pub fn without(self, key: &MarketKey) -> Self {
        let mut markets = self.markets();
        match Self::position(&markets, key) {
            Some(at) => {
                markets.remove(at);
                self.with_markets(markets)
            }
            None => self,
        }
    }

    /// The candle interval the returns are taken at.
    pub fn timeframe(&self) -> Timeframe {
        self.timeframe.unwrap_or(DEFAULT_TIMEFRAME)
    }

    pub fn with_timeframe(mut self, timeframe: Timeframe) -> Self {
        self.timeframe = (timeframe != DEFAULT_TIMEFRAME).then_some(timeframe);
        self
    }

    /// How many bars back the returns are taken from.
    pub fn bars(&self) -> u16 {
        self.bars.unwrap_or(DEFAULT_BARS)
    }

    pub fn with_bars(mut self, bars: u16) -> Self {
        let bars = bars.clamp(*BARS.start(), *BARS.end());
        self.bars = (bars != DEFAULT_BARS).then_some(bars);
        self
    }

    /// What a cell says of its pair.
    pub fn figure(&self) -> Figure {
        self.figure.unwrap_or_default()
    }

    #[must_use]
    pub fn with_figure(mut self, figure: Figure) -> Self {
        self.figure = choice::kept(figure, Figure::default());
        self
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
