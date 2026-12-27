//! The Funding Rates' settings, saved in its tab's record under the old
//! app's names: `markets` (the perpetuals watched), a switch per column
//! (`showExchange`, `showFundingRate`, `showHourlyRate`, `showEightHourRate`,
//! `showDailyRate`, `showAnnualizedRate`, `showPaymentInterval`, `showAge`)
//! and `linkColor` (the link color its markets are sent to); and Lattice's
//! own: the switches `showCoinAverage`, `showPaid7d`, `showPaid30d`, `showPaid90d` and
//! `showPercentile90d`, and `columnOrder` ([`ColumnOrder`]).
//!
//! Each is left out of the saved form while it holds its default (no
//! market; every column but 8H, 1D, Coin 1Y, Paid 30D and
//! Paid 90D; blue), and read leniently: a switch of the
//! wrong type reads as its default, and a market that is not a perpetual
//! with a catalog id is dropped and counted ([`FundingRatesSettings::rejected`]),
//! so the widget can say how many it left out, as the old one did. The
//! count is not saved.
//!
//! A market is told apart by its exchange and catalog id ([`PairKey`]),
//! which is what its statistics are found by.

use std::{collections::HashSet, rc::Rc};

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{MarketSelection, MarketType},
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::Choice,
        table::columns::{Arranging, ColumnOrder},
    },
};

/// What tells two watched markets apart, and finds a market's statistics:
/// its exchange and the id the catalog issued it (the old app's
/// `createCatalogMarketKey`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PairKey(Rc<str>);

impl PairKey {
    pub fn of(market: &MarketSelection) -> Self {
        let id = market.market_id.as_deref().unwrap_or_default();
        Self(format!("{}\n{id}", market.exchange.trim().to_ascii_lowercase()).into())
    }

    pub fn text(&self) -> Rc<str> {
        self.0.clone()
    }
}

/// Whether the widget can watch `market`: a perpetual the catalog issued
/// an id.
fn watchable(market: &MarketSelection) -> bool {
    market.kind == MarketType::Perp && market.market_id.as_deref().is_some_and(|id| !id.is_empty())
}

/// Why a change to the markets was not made, which the widget says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The market cannot be watched, or the one to change is gone.
    Unavailable,
    /// The market is watched already.
    Duplicate,
}

impl Refused {
    /// The old app's words for it.
    pub const fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "Market is no longer available. Select another pair.",
            Self::Duplicate => "Pair already added.",
        }
    }
}

/// A period a funding rate is restated for: a column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Period {
    Hour,
    EightHours,
    Day,
    Year,
}

impl Period {
    /// Every period, in the table's order.
    pub const ALL: [Self; 4] = [Self::Hour, Self::EightHours, Self::Day, Self::Year];

    /// Its column's title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hour => "1H",
            Self::EightHours => "8H",
            Self::Day => "1D",
            Self::Year => "1Y",
        }
    }

    /// The switch that shows its column.
    const fn toggle(self) -> Toggle {
        match self {
            Self::Hour => Toggle::Hourly,
            Self::EightHours => Toggle::EightHour,
            Self::Day => Toggle::Daily,
            Self::Year => Toggle::Annualized,
        }
    }
}

/// What a column says of the rates a market has settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Past {
    /// Those of the last 7, 30 and 90 days, added up.
    Week,
    Month,
    Quarter,
    /// Where the last one stands among 90 days of them.
    Percentile,
}

impl Past {
    /// Every one, in the order the table starts in.
    pub const ALL: [Self; 4] = [Self::Week, Self::Month, Self::Quarter, Self::Percentile];

    /// The switch that shows its column.
    const fn toggle(self) -> Toggle {
        match self {
            Self::Week => Toggle::PaidWeek,
            Self::Month => Toggle::PaidMonth,
            Self::Quarter => Toggle::PaidQuarter,
            Self::Percentile => Toggle::Percentile,
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Column {
    Exchange,
    Pair,
    Rate(Period),
    /// What the market's coin pays a year on every exchange.
    Coin,
    Past(Past),
    Interval,
    Age,
    /// A row's ×, which has its place at the end: no [`Choice`].
    Remove,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Exchange,
        Self::Pair,
        Self::Rate(Period::Hour),
        Self::Rate(Period::EightHours),
        Self::Rate(Period::Day),
        Self::Rate(Period::Year),
        Self::Coin,
        Self::Past(Past::Week),
        Self::Past(Past::Month),
        Self::Past(Past::Quarter),
        Self::Past(Past::Percentile),
        Self::Interval,
        Self::Age,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Pair => "pair",
            Self::Rate(Period::Hour) => "hourly",
            Self::Rate(Period::EightHours) => "eightHour",
            Self::Rate(Period::Day) => "daily",
            Self::Rate(Period::Year) => "annualized",
            Self::Coin => "coinAverage",
            Self::Past(Past::Week) => "paid7d",
            Self::Past(Past::Month) => "paid30d",
            Self::Past(Past::Quarter) => "paid90d",
            Self::Past(Past::Percentile) => "percentile90d",
            Self::Interval => "interval",
            Self::Age => "age",
            Self::Remove => "remove",
        }
    }

    /// Its title.
    fn label(self) -> &'static str {
        match self {
            Self::Exchange => "Exchange",
            Self::Pair => "Pair",
            Self::Rate(period) => period.label(),
            Self::Coin => "Coin 1Y",
            Self::Past(Past::Week) => "Paid 7D",
            Self::Past(Past::Month) => "Paid 30D",
            Self::Past(Past::Quarter) => "Paid 90D",
            Self::Past(Past::Percentile) => "90D Pctl",
            Self::Interval => "Interval",
            Self::Age => "Age",
            Self::Remove => "X",
        }
    }
}

impl Column {
    /// What its title says on hover, for a rate.
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Self::Rate(Period::Year) => {
                Some("API-supplied annualized funding rate (simple APR, not compounded APY)")
            }
            Self::Rate(_) => Some("API-supplied funding percentage for this period"),
            Self::Coin => {
                Some("The coin's funding a year across all exchanges, weighted by open interest")
            }
            Self::Past(Past::Percentile) => Some(
                "How many of the last 90 days' settled rates were at or below the last one, \
                 in percent, each restated per year",
            ),
            Self::Past(_) => Some(
                "The settled rates of these days added up, in percent of the position: \
                 above zero, longs paid shorts",
            ),
            _ => None,
        }
    }
}

/// The table's columns, which their titles move.
pub(super) const ARRANGING: Arranging<FundingRatesSettings, Column> = Arranging {
    shown: FundingRatesSettings::columns,
    order: |settings| &settings.order,
    with_order: |settings, order| FundingRatesSettings { order, ..settings },
};

/// One of the widget's switches: a column, or every rate column at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toggle {
    Exchange,
    /// The rate columns: off hides them all, whatever their own switches.
    Rates,
    Hourly,
    EightHour,
    Daily,
    Annualized,
    CoinAverage,
    PaidWeek,
    PaidMonth,
    PaidQuarter,
    Percentile,
    Interval,
    Age,
}

impl Toggle {
    /// Every switch, in the order the settings panel lists them: the old
    /// schema's, with what a market has paid after its rates.
    pub const ALL: [Self; 13] = [
        Self::Exchange,
        Self::Rates,
        Self::Hourly,
        Self::EightHour,
        Self::Daily,
        Self::Annualized,
        Self::CoinAverage,
        Self::PaidWeek,
        Self::PaidMonth,
        Self::PaidQuarter,
        Self::Percentile,
        Self::Interval,
        Self::Age,
    ];

    /// What the settings panel calls it (the old schema's labels).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Exchange => "Show Exchange",
            Self::Rates => "Show Funding Rates",
            Self::Hourly => "Show 1H",
            Self::EightHour => "Show 8H",
            Self::Daily => "Show 1D",
            Self::Annualized => "Show 1Y",
            Self::CoinAverage => "Show Coin Average",
            Self::PaidWeek => "Show Paid 7D",
            Self::PaidMonth => "Show Paid 30D",
            Self::PaidQuarter => "Show Paid 90D",
            Self::Percentile => "Show 90D Percentile",
            Self::Interval => "Show Interval",
            Self::Age => "Show Age",
        }
    }

    /// What settings save it under.
    const fn name(self) -> &'static str {
        match self {
            Self::Exchange => "showExchange",
            Self::Rates => "showFundingRate",
            Self::Hourly => "showHourlyRate",
            Self::EightHour => "showEightHourRate",
            Self::Daily => "showDailyRate",
            Self::Annualized => "showAnnualizedRate",
            Self::CoinAverage => "showCoinAverage",
            Self::PaidWeek => "showPaid7d",
            Self::PaidMonth => "showPaid30d",
            Self::PaidQuarter => "showPaid90d",
            Self::Percentile => "showPercentile90d",
            Self::Interval => "showPaymentInterval",
            Self::Age => "showAge",
        }
    }

    /// Whether it is on until told otherwise: all but 8H, 1D, the coin's
    /// average and what was paid over the longer windows are.
    const fn default(self) -> bool {
        !matches!(
            self,
            Self::EightHour | Self::Daily | Self::CoinAverage | Self::PaidMonth | Self::PaidQuarter
        )
    }
}

/// One Funding Rates widget's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FundingRatesSettings {
    /// The perpetuals watched, each once, in the order they were added.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    markets: Vec<MarketSelection>,
    /// How many saved markets could not be read. Not saved.
    #[serde(skip)]
    rejected: usize,
    /// Each switch: `None` is its default.
    #[serde(rename = "showExchange", skip_serializing_if = "Option::is_none")]
    exchange: Option<bool>,
    #[serde(rename = "showFundingRate", skip_serializing_if = "Option::is_none")]
    rates: Option<bool>,
    #[serde(rename = "showHourlyRate", skip_serializing_if = "Option::is_none")]
    hourly: Option<bool>,
    #[serde(rename = "showEightHourRate", skip_serializing_if = "Option::is_none")]
    eight_hour: Option<bool>,
    #[serde(rename = "showDailyRate", skip_serializing_if = "Option::is_none")]
    daily: Option<bool>,
    #[serde(rename = "showAnnualizedRate", skip_serializing_if = "Option::is_none")]
    annualized: Option<bool>,
    #[serde(rename = "showCoinAverage", skip_serializing_if = "Option::is_none")]
    coin_average: Option<bool>,
    #[serde(rename = "showPaid7d", skip_serializing_if = "Option::is_none")]
    paid_week: Option<bool>,
    #[serde(rename = "showPaid30d", skip_serializing_if = "Option::is_none")]
    paid_month: Option<bool>,
    #[serde(rename = "showPaid90d", skip_serializing_if = "Option::is_none")]
    paid_quarter: Option<bool>,
    #[serde(rename = "showPercentile90d", skip_serializing_if = "Option::is_none")]
    percentile: Option<bool>,
    #[serde(
        rename = "showPaymentInterval",
        skip_serializing_if = "Option::is_none"
    )]
    interval: Option<bool>,
    #[serde(rename = "showAge", skip_serializing_if = "Option::is_none")]
    age: Option<bool>,
    /// Every column's place.
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for FundingRatesSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default();
        let Value::Object(members) = value else {
            return settings;
        };
        match members.get("markets") {
            None => {}
            Some(Value::Array(list)) => {
                let mut seen = HashSet::new();
                for entry in list {
                    match MarketSelection::from_value(entry).filter(watchable) {
                        Some(market) => {
                            if seen.insert(PairKey::of(&market)) {
                                settings.markets.push(market);
                            }
                        }
                        None => settings.rejected += 1,
                    }
                }
            }
            // Not a list at all: one thing left out.
            Some(_) => settings.rejected = 1,
        }
        for toggle in Toggle::ALL {
            let on = members
                .get(toggle.name())
                .and_then(Value::as_bool)
                .unwrap_or(toggle.default());
            settings = settings.with_toggle(toggle, on);
        }
        settings.order = ColumnOrder::read(&members);
        settings.with_link(WidgetLink::read(&members).color)
    }
}

impl FundingRatesSettings {
    /// The markets watched, in the order they were added.
    pub fn markets(&self) -> &[MarketSelection] {
        &self.markets
    }

    /// The watched market `key` names, if it is watched.
    pub fn market(&self, key: &PairKey) -> Option<&MarketSelection> {
        self.markets.iter().find(|kept| PairKey::of(kept) == *key)
    }

    /// How many saved markets were left out because they could not be read.
    pub fn rejected(&self) -> usize {
        self.rejected
    }

    /// The markets as changed by the user: nothing is left out any more.
    fn with_markets(mut self, markets: Vec<MarketSelection>) -> Self {
        self.markets = markets;
        self.rejected = 0;
        self
    }

    /// `market` when it can be added: watchable and not watched yet.
    fn admit(&self, market: MarketSelection) -> Result<MarketSelection, Refused> {
        if !watchable(&market) {
            Err(Refused::Unavailable)
        } else if self.market(&PairKey::of(&market)).is_some() {
            Err(Refused::Duplicate)
        } else {
            Ok(market)
        }
    }

    /// These settings with `market` watched last.
    pub fn adding(self, market: MarketSelection) -> Result<Self, Refused> {
        let market = self.admit(market)?;
        let mut markets = self.markets.clone();
        markets.push(market);
        Ok(self.with_markets(markets))
    }

    /// These settings with `market` in place of the market `replaced`
    /// names.
    pub fn replacing(self, replaced: &PairKey, market: MarketSelection) -> Result<Self, Refused> {
        let at = self
            .markets
            .iter()
            .position(|kept| PairKey::of(kept) == *replaced)
            .ok_or(Refused::Unavailable)?;
        let market = self.admit(market)?;
        let mut markets = self.markets.clone();
        markets[at] = market;
        Ok(self.with_markets(markets))
    }

    /// These settings no longer watching the market `key` names.
    pub fn without(self, key: &PairKey) -> Result<Self, Refused> {
        if self.market(key).is_none() {
            return Err(Refused::Unavailable);
        }
        let markets = self
            .markets
            .iter()
            .filter(|kept| PairKey::of(kept) != *key)
            .cloned()
            .collect();
        Ok(self.with_markets(markets))
    }

    fn switch(&self, toggle: Toggle) -> Option<bool> {
        match toggle {
            Toggle::Exchange => self.exchange,
            Toggle::Rates => self.rates,
            Toggle::Hourly => self.hourly,
            Toggle::EightHour => self.eight_hour,
            Toggle::Daily => self.daily,
            Toggle::Annualized => self.annualized,
            Toggle::CoinAverage => self.coin_average,
            Toggle::PaidWeek => self.paid_week,
            Toggle::PaidMonth => self.paid_month,
            Toggle::PaidQuarter => self.paid_quarter,
            Toggle::Percentile => self.percentile,
            Toggle::Interval => self.interval,
            Toggle::Age => self.age,
        }
    }

    /// Whether `toggle` is on.
    pub fn shows(&self, toggle: Toggle) -> bool {
        self.switch(toggle).unwrap_or(toggle.default())
    }

    /// These settings with `toggle` on or off.
    pub fn with_toggle(mut self, toggle: Toggle, on: bool) -> Self {
        let saved = (on != toggle.default()).then_some(on);
        match toggle {
            Toggle::Exchange => self.exchange = saved,
            Toggle::Rates => self.rates = saved,
            Toggle::Hourly => self.hourly = saved,
            Toggle::EightHour => self.eight_hour = saved,
            Toggle::Daily => self.daily = saved,
            Toggle::Annualized => self.annualized = saved,
            Toggle::CoinAverage => self.coin_average = saved,
            Toggle::PaidWeek => self.paid_week = saved,
            Toggle::PaidMonth => self.paid_month = saved,
            Toggle::PaidQuarter => self.paid_quarter = saved,
            Toggle::Percentile => self.percentile = saved,
            Toggle::Interval => self.interval = saved,
            Toggle::Age => self.age = saved,
        }
        self
    }

    /// The periods whose columns show: none while the rates are off.
    pub fn periods(&self) -> Vec<Period> {
        Period::ALL
            .into_iter()
            .filter(|period| self.shows(Toggle::Rates) && self.shows(period.toggle()))
            .collect()
    }

    /// Whether any column shows what the markets have paid.
    pub fn shows_past(&self) -> bool {
        Past::ALL.into_iter().any(|past| self.shows(past.toggle()))
    }

    /// The columns shown, in order: all but the × at a row's end.
    pub(super) fn columns(&self) -> Vec<Column> {
        let periods = self.periods();
        self.order.arranged(|column| match column {
            Column::Exchange => self.shows(Toggle::Exchange),
            Column::Rate(period) => periods.contains(&period),
            Column::Coin => self.shows(Toggle::CoinAverage),
            Column::Past(past) => self.shows(past.toggle()),
            Column::Interval => self.shows(Toggle::Interval),
            Column::Age => self.shows(Toggle::Age),
            Column::Pair | Column::Remove => true,
        })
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
