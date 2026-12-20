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
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on, a market that is no whole number is the default
//! one.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::data::ferris::ethos::{Interval, Side};

/// The market charted until another is picked: the one on Ethos itself.
pub(crate) const DEFAULT_MARKET: u64 = 14;
/// What a bar spans until told otherwise, and the side charted.
pub(crate) const DEFAULT_INTERVAL: Interval = Interval::Hour;
pub(crate) const DEFAULT_SIDE: Side = Side::Trust;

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
    pub const ALL: [Self; 3] = [Self::Line, Self::Area, Self::Candles];
    pub const DEFAULT: Self = Self::Line;

    pub fn id(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Area => "area",
            Self::Candles => "candles",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Area => "Area",
            Self::Candles => "Candles",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.id() == id)
    }
}

fn save_interval<S: Serializer>(
    interval: &Option<Interval>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match interval {
        Some(interval) => serializer.serialize_str(interval.id()),
        None => serializer.serialize_none(),
    }
}

fn save_side<S: Serializer>(side: &Option<Side>, serializer: S) -> Result<S::Ok, S::Error> {
    match side {
        Some(side) => serializer.serialize_str(side.id()),
        None => serializer.serialize_none(),
    }
}

fn save_style<S: Serializer>(style: &Option<Style>, serializer: S) -> Result<S::Ok, S::Error> {
    match style {
        Some(style) => serializer.serialize_str(style.id()),
        None => serializer.serialize_none(),
    }
}

/// One Ethos Market's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosMarketSettings {
    /// `None` is [`DEFAULT_MARKET`].
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<u64>,
    /// `None` is an hour.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_interval"
    )]
    interval: Option<Interval>,
    /// `None` is trust.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_side")]
    side: Option<Side>,
    /// `None` is a line.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_style")]
    style: Option<Style>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for EthosMarketSettings {
    fn from(value: Value) -> Self {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        Self::default()
            .with_market(
                value
                    .get("market")
                    .and_then(Value::as_u64)
                    .unwrap_or(DEFAULT_MARKET),
            )
            .with_interval(
                text("interval")
                    .and_then(Interval::from_id)
                    .unwrap_or(DEFAULT_INTERVAL),
            )
            .with_side(text("side").and_then(Side::from_id).unwrap_or(DEFAULT_SIDE))
            .with_style(
                text("style")
                    .and_then(Style::from_id)
                    .unwrap_or(Style::DEFAULT),
            )
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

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
        self.interval = (interval != DEFAULT_INTERVAL).then_some(interval);
        self
    }

    /// Whose price is charted: trust's or distrust's.
    pub fn side(&self) -> Side {
        self.side.unwrap_or(DEFAULT_SIDE)
    }

    #[must_use]
    pub fn with_side(mut self, side: Side) -> Self {
        self.side = (side != DEFAULT_SIDE).then_some(side);
        self
    }

    /// How the series is drawn.
    pub fn style(&self) -> Style {
        self.style.unwrap_or(Style::DEFAULT)
    }

    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = (style != Style::DEFAULT).then_some(style);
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
