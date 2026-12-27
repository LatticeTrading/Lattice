//! The Funding Heatmap's settings, saved in its tab's record: `view` (what
//! its columns are: `time` or `exchange`), `exchange` (whose funding shows
//! over time), `span` (how far back that goes: `30d` in days, `7d` in eight
//! hours), `period` (what a rate by exchange is of: `now`, or the mean of
//! `7d` or `30d`), `count` (how many coins, those that trade most), `assets`
//! (the coins shown in their place, by name), `sort` (the order of the rows)
//! and `linkColor` (the link color its markets are sent to).
//!
//! Each is left out of the saved form while it holds its default (Bybit over
//! 30 days, the 40 coins that trade most, in that order; the rates of now by
//! exchange; the default link color) and read leniently: what the widget
//! does not offer is the default, an entry of `assets` that is no name is
//! dropped and a repeated one kept once.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{coin, funding_history::Bucket},
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{Choice, Offer, kept, read, save},
};

/// The exchange a new map shows over time: the app's default market's.
pub(super) const DEFAULT_EXCHANGE: &str = "bybit";
/// The most coins that can be named: as many as the largest count shows.
const MAX_ASSETS: usize = 80;

/// What the columns are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Columns {
    #[default]
    Time,
    Exchange,
}

impl Choice for Columns {
    const ALL: &'static [Self] = &[Self::Time, Self::Exchange];

    fn id(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Exchange => "exchange",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Time => "Over time",
            Self::Exchange => "By exchange",
        }
    }
}

/// How far back an exchange's funding shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Span {
    #[default]
    Month,
    Week,
}

impl Span {
    /// How long a column is, and how many there are.
    pub const fn buckets(self) -> (Bucket, usize) {
        match self {
            Self::Month => (Bucket::Day, 30),
            Self::Week => (Bucket::EightHours, 21),
        }
    }

    /// It in a sentence.
    pub const fn days(self) -> &'static str {
        match self {
            Self::Month => "30 days",
            Self::Week => "7 days",
        }
    }
}

impl Choice for Span {
    const ALL: &'static [Self] = &[Self::Month, Self::Week];

    fn id(self) -> &'static str {
        match self {
            Self::Month => "30d",
            Self::Week => "7d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Month => "30 days, by day",
            Self::Week => "7 days, by 8 hours",
        }
    }
}

/// What a rate by exchange is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Period {
    #[default]
    Now,
    Week,
    Month,
}

impl Period {
    /// How many days the mean is of; none for the rate of now.
    pub const fn days(self) -> Option<u32> {
        match self {
            Self::Now => None,
            Self::Week => Some(7),
            Self::Month => Some(30),
        }
    }
}

impl Choice for Period {
    const ALL: &'static [Self] = &[Self::Now, Self::Week, Self::Month];

    fn id(self) -> &'static str {
        match self {
            Self::Now => "now",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Now => "Now",
            Self::Week => "Mean of 7 days",
            Self::Month => "Mean of 30 days",
        }
    }
}

/// How many coins show, those that trade most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Count {
    Ten,
    Twenty,
    #[default]
    Forty,
    Eighty,
}

impl Count {
    pub const fn most(self) -> usize {
        match self {
            Self::Ten => 10,
            Self::Twenty => 20,
            Self::Forty => 40,
            Self::Eighty => 80,
        }
    }
}

impl Choice for Count {
    const ALL: &'static [Self] = &[Self::Ten, Self::Twenty, Self::Forty, Self::Eighty];

    fn id(self) -> &'static str {
        match self {
            Self::Ten => "10",
            Self::Twenty => "20",
            Self::Forty => "40",
            Self::Eighty => "80",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ten => "Top 10",
            Self::Twenty => "Top 20",
            Self::Forty => "Top 40",
            Self::Eighty => "Top 80",
        }
    }
}

/// The order of the rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Order {
    #[default]
    Volume,
    /// By the mean of each row's cells.
    Rate,
}

impl Choice for Order {
    const ALL: &'static [Self] = &[Self::Volume, Self::Rate];

    fn id(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Rate => "rate",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Volume => "24h volume",
            Self::Rate => "Highest rate",
        }
    }
}

/// What the bar and the panel offer of each.
pub(super) const COLUMNS: Offer<HeatSettings, Columns> = Offer {
    name: "View",
    choices: Columns::ALL,
    read: HeatSettings::columns,
    write: HeatSettings::with_columns,
};
pub(super) const SPAN: Offer<HeatSettings, Span> = Offer {
    name: "Time",
    choices: Span::ALL,
    read: HeatSettings::span,
    write: HeatSettings::with_span,
};
pub(super) const PERIOD: Offer<HeatSettings, Period> = Offer {
    name: "Rate",
    choices: Period::ALL,
    read: HeatSettings::period,
    write: HeatSettings::with_period,
};
pub(super) const COUNT: Offer<HeatSettings, Count> = Offer {
    name: "Coins",
    choices: Count::ALL,
    read: HeatSettings::count,
    write: HeatSettings::with_count,
};
pub(super) const ORDER: Offer<HeatSettings, Order> = Offer {
    name: "Sort By",
    choices: Order::ALL,
    read: HeatSettings::order,
    write: HeatSettings::with_order,
};

/// One Funding Heatmap's settings. Every member is empty while it holds its
/// default, which is what leaves it out of the saved form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct HeatSettings {
    #[serde(
        rename = "view",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    columns: Option<Columns>,
    /// The exchange id, lower case.
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<String>,
    #[serde(serialize_with = "save", skip_serializing_if = "Option::is_none")]
    span: Option<Span>,
    #[serde(serialize_with = "save", skip_serializing_if = "Option::is_none")]
    period: Option<Period>,
    #[serde(serialize_with = "save", skip_serializing_if = "Option::is_none")]
    count: Option<Count>,
    /// The coins shown, each once, in the order they were named; none is
    /// those that trade most.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    assets: Vec<String>,
    #[serde(
        rename = "sort",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    order: Option<Order>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for HeatSettings {
    fn from(value: Value) -> Self {
        let settings = Self::default()
            .with_columns(read(&value, "view", Columns::default()))
            .with_span(read(&value, "span", Span::default()))
            .with_period(read(&value, "period", Period::default()))
            .with_count(read(&value, "count", Count::default()))
            .with_order(read(&value, "sort", Order::default()));
        let Value::Object(members) = value else {
            return settings;
        };
        let exchange = members.get("exchange").and_then(Value::as_str);
        let assets = match members.get("assets") {
            Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        settings
            .with_exchange(exchange.unwrap_or(DEFAULT_EXCHANGE))
            .with_assets(assets)
            .with_link(WidgetLink::read(&members).color)
    }
}

impl HeatSettings {
    /// What the columns are.
    pub fn columns(&self) -> Columns {
        self.columns.unwrap_or_default()
    }

    /// The exchange whose funding shows over time (its id, lower case).
    pub fn exchange(&self) -> &str {
        self.exchange.as_deref().unwrap_or(DEFAULT_EXCHANGE)
    }

    pub fn span(&self) -> Span {
        self.span.unwrap_or_default()
    }

    pub fn period(&self) -> Period {
        self.period.unwrap_or_default()
    }

    pub fn count(&self) -> Count {
        self.count.unwrap_or_default()
    }

    /// The coins named; none is those that trade most.
    pub fn assets(&self) -> &[String] {
        &self.assets
    }

    /// The coins as their field shows them: `BTC, ETH`.
    pub fn assets_text(&self) -> String {
        self.assets.join(", ")
    }

    pub fn order(&self) -> Order {
        self.order.unwrap_or_default()
    }

    /// The link color its markets are sent to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    pub fn with_columns(mut self, columns: Columns) -> Self {
        self.columns = kept(columns, Columns::default());
        self
    }

    /// These settings showing `exchange` over time; an empty id is the
    /// default exchange.
    pub fn with_exchange(mut self, exchange: &str) -> Self {
        let exchange = exchange.trim().to_ascii_lowercase();
        self.exchange = (!exchange.is_empty() && exchange != DEFAULT_EXCHANGE).then_some(exchange);
        self
    }

    pub fn with_span(mut self, span: Span) -> Self {
        self.span = kept(span, Span::default());
        self
    }

    pub fn with_period(mut self, period: Period) -> Self {
        self.period = kept(period, Period::default());
        self
    }

    pub fn with_count(mut self, count: Count) -> Self {
        self.count = kept(count, Count::default());
        self
    }

    /// These settings showing `assets` alone, by the coin each is of
    /// (`1000PEPE` is PEPE), the first [`MAX_ASSETS`]; none shows those that
    /// trade most.
    pub fn with_assets(mut self, assets: Vec<&str>) -> Self {
        let mut kept: Vec<String> = Vec::new();
        for asset in assets {
            let coin = coin::named(asset).coin;
            if !coin.is_empty() && !kept.contains(&coin) && kept.len() < MAX_ASSETS {
                kept.push(coin);
            }
        }
        self.assets = kept;
        self
    }

    /// These settings showing the coins `typed` names, apart by commas,
    /// semicolons or spaces.
    pub fn with_assets_text(self, typed: &str) -> Self {
        self.with_assets(
            typed
                .split(|c: char| matches!(c, ',' | ';') || c.is_whitespace())
                .collect(),
        )
    }

    pub fn with_order(mut self, order: Order) -> Self {
        self.order = kept(order, Order::default());
        self
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}
