//! The Ethos Market's settings, saved in its tab's record:
//!
//! - `market`: the number of the market charted; Ethos's own while left
//!   out;
//! - `interval`: what a bar spans (`"5m"`, `"15m"`, `"1d"`, `"1w"`; an
//!   hour while left out);
//! - `side`: `"distrust"` for what distrust in the person costs; trust
//!   while left out;
//! - `style`: `"area"` for the area under the line filled, `"candles"`
//!   for each bar's open, high, low and close; the line alone while left
//!   out. A line is green above what it began at and red below it;
//! - `list`: what is under the plot, `"holders"` or `"none"` for the plot
//!   alone; the market's trades while left out;
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on, a market that is no whole number is the default
//! one.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::ethos::{Interval, Side},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        plot::Mode,
    },
};

/// The market charted until another is picked: the one on Ethos itself.
pub(super) const DEFAULT_MARKET: u64 = 14;
/// What a bar spans until told otherwise, and the side charted.
const DEFAULT_INTERVAL: Interval = Interval::Hour;
const DEFAULT_SIDE: Side = Side::Trust;

impl Choice for Interval {
    const ALL: &'static [Self] = &Interval::ALL;

    fn id(self) -> &'static str {
        Interval::id(self)
    }

    fn label(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5M",
            Self::QuarterHour => "15M",
            Self::Hour => "1H",
            Self::Day => "1D",
            Self::Week => "1W",
        }
    }
}

impl Choice for Side {
    const ALL: &'static [Self] = &Side::ALL;

    fn id(self) -> &'static str {
        Side::id(self)
    }

    fn label(self) -> &'static str {
        Side::label(self)
    }
}

/// How the series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// A line through the closes, green above what it began at and red
    /// below it.
    Line,
    /// That line with the area between it and where it began filled.
    Area,
    /// Each bar's open, high, low and close.
    Candles,
}

impl Style {
    pub const DEFAULT: Self = Self::Line;

    /// How the plot draws it.
    pub fn mode(self) -> Mode {
        match self {
            Self::Line => Mode::Signed,
            Self::Area => Mode::SignedArea,
            Self::Candles => Mode::Candles,
        }
    }
}

impl Choice for Style {
    const ALL: &'static [Self] = &[Self::Line, Self::Area, Self::Candles];

    fn id(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Area => "area",
            Self::Candles => "candles",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Area => "Area",
            Self::Candles => "Candles",
        }
    }
}

/// What is under the plot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Below {
    /// What was bought and sold in the market.
    Trades,
    /// Who holds its shares.
    Holders,
    Nothing,
}

impl Below {
    pub const DEFAULT: Self = Self::Trades;
}

impl Choice for Below {
    const ALL: &'static [Self] = &[Self::Trades, Self::Holders, Self::Nothing];

    fn id(self) -> &'static str {
        match self {
            Self::Trades => "trades",
            Self::Holders => "holders",
            Self::Nothing => "none",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Trades => "Trades",
            Self::Holders => "Holders",
            Self::Nothing => "None",
        }
    }
}

/// One Ethos Market's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosMarketSettings {
    /// `None` is [`DEFAULT_MARKET`].
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<u64>,
    /// `None` is an hour.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    interval: Option<Interval>,
    /// `None` is trust.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    side: Option<Side>,
    /// `None` is a line.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    style: Option<Style>,
    /// `None` is the trades.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    list: Option<Below>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for EthosMarketSettings {
    fn from(value: Value) -> Self {
        Self::default()
            .with_market(
                value
                    .get("market")
                    .and_then(Value::as_u64)
                    .unwrap_or(DEFAULT_MARKET),
            )
            .with_interval(choice::read(&value, "interval", DEFAULT_INTERVAL))
            .with_side(choice::read(&value, "side", DEFAULT_SIDE))
            .with_style(choice::read(&value, "style", Style::DEFAULT))
            .with_below(choice::read(&value, "list", Below::DEFAULT))
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

/// The settings' choices as the controls pick them.
pub(super) const INTERVAL: Offer<EthosMarketSettings, Interval> = Offer {
    name: "Interval",
    choices: &Interval::ALL,
    read: EthosMarketSettings::interval,
    write: EthosMarketSettings::with_interval,
};
pub(super) const SIDE: Offer<EthosMarketSettings, Side> = Offer {
    name: "Price",
    choices: &Side::ALL,
    read: EthosMarketSettings::side,
    write: EthosMarketSettings::with_side,
};
pub(super) const STYLE: Offer<EthosMarketSettings, Style> = Offer {
    name: "Style",
    choices: Style::ALL,
    read: EthosMarketSettings::style,
    write: EthosMarketSettings::with_style,
};
pub(super) const BELOW: Offer<EthosMarketSettings, Below> = Offer {
    name: "Below Plot",
    choices: Below::ALL,
    read: EthosMarketSettings::below,
    write: EthosMarketSettings::with_below,
};

impl EthosMarketSettings {
    /// The number of the market charted.
    pub fn market(&self) -> u64 {
        self.market.unwrap_or(DEFAULT_MARKET)
    }

    #[must_use]
    pub fn with_market(mut self, market: u64) -> Self {
        self.market = (market != DEFAULT_MARKET).then_some(market);
        self
    }

    /// What a bar spans.
    pub fn interval(&self) -> Interval {
        self.interval.unwrap_or(DEFAULT_INTERVAL)
    }

    #[must_use]
    pub fn with_interval(mut self, interval: Interval) -> Self {
        self.interval = choice::kept(interval, DEFAULT_INTERVAL);
        self
    }

    /// Whose price is charted: trust's or distrust's.
    pub fn side(&self) -> Side {
        self.side.unwrap_or(DEFAULT_SIDE)
    }

    #[must_use]
    pub fn with_side(mut self, side: Side) -> Self {
        self.side = choice::kept(side, DEFAULT_SIDE);
        self
    }

    /// How the series is drawn.
    pub fn style(&self) -> Style {
        self.style.unwrap_or(Style::DEFAULT)
    }

    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = choice::kept(style, Style::DEFAULT);
        self
    }

    /// What is under the plot.
    pub fn below(&self) -> Below {
        self.list.unwrap_or(Below::DEFAULT)
    }

    #[must_use]
    pub fn with_below(mut self, below: Below) -> Self {
        self.list = choice::kept(below, Below::DEFAULT);
        self
    }

    /// Whether the plot draws its grid.
    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    #[must_use]
    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }
}
