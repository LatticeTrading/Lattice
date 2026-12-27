//! The chart's settings, saved in its tab's record under the old app's
//! names: `market` (the market charted), `timeframe` (`tick`, `10s`, `1m`,
//! `45m`, `1M`: [`Timeframe`]), `showGrid`, `showOhlcOnHover` and
//! `linkColor` (the link color whose picks the chart takes, `""` for none);
//! and under Lattice's own: `secondMarket` and `secondAs` (a market beside
//! the one charted, and what the chart makes of the two: [`SecondAs`]),
//! `drawings` (what was drawn on the chart, on whatever market:
//! [`Drawing`]), `showDrawingTools` (whether the drawing toolbar is
//! open), `indicators` (what the chart computes from its bars and draws
//! over them: [`Indicator`]), `fastMode` (whether its newest candle is
//! made from the market's trades: [`super::fast`]), `style` (how its
//! candles are drawn, `candles`, `heikin-ashi`, ...: [`Style`]) and
//! `keyLevels` (whether the last periods' highs and lows and the sessions'
//! opens are marked: [`super::key_levels`]).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual, `1m`, all three shown, linked to blue, no drawing,
//! no indicator, fast mode off, plain candles, no key levels) and read
//! leniently: an unreadable market or a member of the wrong type reads as its default, a timeframe under one of the old
//! app's other spellings (`1`, `60`, `1T`) as the one it meant and an
//! unknown one as `1m`, a link color Lattice does not know as the default
//! one, a style it does not know as plain candles, and a drawing or an
//! indicator that cannot be read is left out.

use serde::{Serialize, Serializer};
use serde_json::Value;

use super::{drawings::Drawing, indicators::Indicator, style::Style};
use crate::{
    data::ferris::{MarketSelection, Timeframe},
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{self, Choice, Offer},
};

/// What a chart's points are: every trade (a tick line), or candles of any
/// timeframe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Interval {
    Tick,
    Candles(Timeframe),
}

impl Interval {
    /// The old app's default.
    const DEFAULT: Self = Self::Candles(Timeframe::M1);

    /// What settings save for it (`tick`, `1m`).
    pub fn id(self) -> String {
        match self {
            Self::Tick => "tick".to_owned(),
            Self::Candles(timeframe) => timeframe.to_string(),
        }
    }

    /// Its name (`Tick`, `1m`).
    pub fn label(self) -> String {
        match self {
            Self::Tick => "Tick".to_owned(),
            Self::Candles(timeframe) => timeframe.to_string(),
        }
    }

    /// The interval a saved timeframe names: [`Self::id`]'s, one of the old
    /// app's resolution spellings (`60`, `D`, `1T`), and `1m` for one that
    /// is neither. Only a month and a minute are told apart by their case.
    pub fn read(saved: &str) -> Self {
        let saved = saved.trim();
        if let Some(timeframe) = Timeframe::parse(saved) {
            return Self::Candles(timeframe);
        }
        let timeframe = match saved.to_ascii_lowercase().as_str() {
            "tick" | "1t" | "t" | "s" => return Self::Tick,
            "5" => Timeframe::M5,
            "15" => Timeframe::M15,
            "60" => Timeframe::H1,
            "240" => Timeframe::H4,
            "d" => Timeframe::D1,
            "w" => Timeframe::W1,
            _ => Timeframe::M1,
        };
        Self::Candles(timeframe)
    }

    /// The bar length a user typed: a number alone is of minutes.
    pub fn typed(text: &str) -> Option<Timeframe> {
        let text: String = text.split_whitespace().collect();
        Timeframe::parse(&text).or_else(|| Timeframe::parse(&format!("{text}m")))
    }
}

impl Serialize for Interval {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.id())
    }
}

/// What a chart makes of its second market.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum SecondAs {
    /// A line over the first one's bars ([`super::compare`]).
    #[default]
    Compare,
}

impl Choice for SecondAs {
    const ALL: &'static [Self] = &[Self::Compare];

    fn id(self) -> &'static str {
        match self {
            Self::Compare => "compare",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Compare => "Compare",
        }
    }
}

/// What the settings panel offers of it.
pub(super) const SECOND_AS: Offer<ChartSettings, SecondAs> = Offer {
    name: "Shown As",
    choices: SecondAs::ALL,
    read: ChartSettings::second_as,
    write: ChartSettings::with_second_as,
};

/// One chart's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ChartSettings {
    /// The market charted; `None` is the default market. Boxed: a
    /// selection is several times the size of other widgets' settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
    /// The market beside it, if any, and what the chart makes of it; `None`
    /// compares it.
    #[serde(rename = "secondMarket", skip_serializing_if = "Option::is_none")]
    second: Option<Box<MarketSelection>>,
    #[serde(
        rename = "secondAs",
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    second_as: Option<SecondAs>,
    /// `None` is the default interval.
    #[serde(skip_serializing_if = "Option::is_none")]
    timeframe: Option<Interval>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
    /// `Some(false)` hides the hovered bar's prices; `None` shows them.
    #[serde(rename = "showOhlcOnHover", skip_serializing_if = "Option::is_none")]
    show_ohlc: Option<bool>,
    /// The link color whose picks the chart takes.
    #[serde(flatten)]
    link: WidgetLink,
    /// What was drawn on the chart, each on the market it names: the ones
    /// of the market charted show.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    drawings: Vec<Drawing>,
    /// `Some(false)` closes the drawing toolbar; `None` opens it.
    #[serde(rename = "showDrawingTools", skip_serializing_if = "Option::is_none")]
    show_tools: Option<bool>,
    /// What the chart computes from its bars and draws over them, in the
    /// order added.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    indicators: Vec<Indicator>,
    /// `Some(true)` makes the newest candle from the market's trades;
    /// `None` leaves it the venue's.
    #[serde(rename = "fastMode", skip_serializing_if = "Option::is_none")]
    fast: Option<bool>,
    /// How its candles are drawn; `None` is as plain candles.
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<Style>,
    /// `Some(true)` marks the key levels and the sessions; `None` does not.
    #[serde(rename = "keyLevels", skip_serializing_if = "Option::is_none")]
    key_levels: Option<bool>,
}

impl From<Value> for ChartSettings {
    fn from(value: Value) -> Self {
        let second_as = choice::read(&value, "secondAs", SecondAs::default());
        let Value::Object(members) = value else {
            return Self::default();
        };
        let shown = |name: &str| members.get(name).and_then(Value::as_bool).unwrap_or(true);
        Self::default()
            .with_market(members.get("market").and_then(MarketSelection::from_value))
            .with_second_market(
                members
                    .get("secondMarket")
                    .and_then(MarketSelection::from_value),
            )
            .with_second_as(second_as)
            .with_interval(
                members
                    .get("timeframe")
                    .and_then(Value::as_str)
                    .map_or(Interval::DEFAULT, Interval::read),
            )
            .with_grid(shown("showGrid"))
            .with_ohlc(shown("showOhlcOnHover"))
            .with_link(WidgetLink::read(&members).color)
            .with_drawings(Drawing::read_all(members.get("drawings")))
            .with_tools(shown("showDrawingTools"))
            .with_indicators(Indicator::read_all(members.get("indicators")))
            .with_fast(
                members
                    .get("fastMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
            .with_style(
                members
                    .get("style")
                    .and_then(Value::as_str)
                    .and_then(Style::from_id)
                    .unwrap_or_default(),
            )
            .with_key_levels(members.get("keyLevels").and_then(Value::as_bool) == Some(true))
    }
}

impl ChartSettings {
    /// The market charted.
    pub fn market(&self) -> MarketSelection {
        self.market
            .as_deref()
            .cloned()
            .unwrap_or_else(MarketSelection::bybit_btc_usdt)
    }

    /// Whether a market was picked (the default one is charted otherwise).
    pub fn has_market(&self) -> bool {
        self.market.is_some()
    }

    /// The market beside it, if any.
    pub fn second_market(&self) -> Option<MarketSelection> {
        self.second.as_deref().cloned()
    }

    /// These settings with `market` beside the one charted (`None`: none).
    pub fn with_second_market(mut self, market: Option<MarketSelection>) -> Self {
        self.second = market.map(Box::new);
        self
    }

    /// What the chart makes of the market beside it.
    pub fn second_as(&self) -> SecondAs {
        self.second_as.unwrap_or_default()
    }

    pub fn with_second_as(mut self, second_as: SecondAs) -> Self {
        self.second_as = choice::kept(second_as, SecondAs::default());
        self
    }

    /// The market compared to the one charted, if any.
    pub fn compared(&self) -> Option<MarketSelection> {
        match self.second_as() {
            SecondAs::Compare => self.second_market(),
        }
    }

    pub fn interval(&self) -> Interval {
        self.timeframe.unwrap_or(Interval::DEFAULT)
    }

    /// Whether the plot draws its grid.
    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    /// Whether the crosshair names the hovered bar's prices.
    pub fn ohlc(&self) -> bool {
        self.show_ohlc.unwrap_or(true)
    }

    /// These settings charting `market` (`None`: the default market).
    pub fn with_market(mut self, market: Option<MarketSelection>) -> Self {
        self.market = market.map(Box::new);
        self
    }

    pub fn with_interval(mut self, interval: Interval) -> Self {
        self.timeframe = (interval != Interval::DEFAULT).then_some(interval);
        self
    }

    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }

    pub fn with_ohlc(mut self, shown: bool) -> Self {
        self.show_ohlc = (!shown).then_some(false);
        self
    }

    /// The link color whose picks the chart takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings charting `market`, which the chart's link color was
    /// sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_market(Some(market))
    }

    /// Every drawing saved, in the order drawn (later ones over earlier
    /// ones), whatever market each is on.
    pub fn drawings(&self) -> &[Drawing] {
        &self.drawings
    }

    pub fn with_drawings(mut self, drawings: Vec<Drawing>) -> Self {
        self.drawings = drawings;
        self
    }

    /// Whether the drawing toolbar is open.
    pub fn tools(&self) -> bool {
        self.show_tools.unwrap_or(true)
    }

    pub fn with_tools(mut self, shown: bool) -> Self {
        self.show_tools = (!shown).then_some(false);
        self
    }

    /// The chart's indicators, in the order added: the order they are
    /// listed and drawn in (later ones over earlier ones).
    pub fn indicators(&self) -> &[Indicator] {
        &self.indicators
    }

    pub fn with_indicators(mut self, indicators: Vec<Indicator>) -> Self {
        self.indicators = indicators;
        self
    }

    /// Whether the newest candle is made from the market's trades (a tick
    /// chart is its trades either way).
    pub fn fast(&self) -> bool {
        self.fast.unwrap_or(false)
    }

    pub fn with_fast(mut self, fast: bool) -> Self {
        self.fast = fast.then_some(true);
        self
    }

    /// How its candles are drawn (a tick chart is a line either way).
    pub fn style(&self) -> Style {
        self.style.unwrap_or_default()
    }

    pub fn with_style(mut self, style: Style) -> Self {
        self.style = (style != Style::default()).then_some(style);
        self
    }

    /// Whether the key levels and the sessions are marked.
    pub fn key_levels(&self) -> bool {
        self.key_levels.unwrap_or(false)
    }

    pub fn with_key_levels(mut self, shown: bool) -> Self {
        self.key_levels = shown.then_some(true);
        self
    }
}
