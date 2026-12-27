//! The Options Chain's settings, saved in its tab's record:
//!
//! - `venue` and `underlying`: the chain ([`OptionsPick`]); Deribit's BTC
//!   while left out;
//! - `expiry`: when the expiry shown expires, in Unix milliseconds. While
//!   left out, and once that one is gone, it is the first at least a week
//!   away;
//! - `columns` and `columnOrder`: the columns each side shows, and their
//!   order from the strike outward ([`ColumnChoice`], [`ColumnOrder`]);
//! - `prices`: `coin` for prices in the coin, on a chain that settles in it;
//!   dollars while left out;
//! - `linkColor`: the link color whose picks change its coin; blue while
//!   left out, `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::MarketSelection,
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        options::OptionsPick,
        table::columns::{Arranged, Arranging, ColumnChoice, ColumnOrder},
    },
};

/// What prices are in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Prices {
    #[default]
    Dollars,
    Coin,
}

impl Choice for Prices {
    const ALL: &'static [Self] = &[Self::Dollars, Self::Coin];

    fn id(self) -> &'static str {
        match self {
            Self::Dollars => "usd",
            Self::Coin => "coin",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dollars => "Dollars",
            Self::Coin => "Coin, if settled in it",
        }
    }
}

/// A figure of a contract, a column at each side of the strikes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Column {
    Bid,
    Mark,
    Ask,
    BidIv,
    Iv,
    AskIv,
    Delta,
    Gamma,
    Vega,
    Theta,
    OpenInterest,
    Volume,
}

/// From the strike outward.
impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Bid,
        Self::Mark,
        Self::Ask,
        Self::BidIv,
        Self::Iv,
        Self::AskIv,
        Self::Delta,
        Self::Gamma,
        Self::Vega,
        Self::Theta,
        Self::OpenInterest,
        Self::Volume,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Bid => "bid",
            Self::Mark => "mark",
            Self::Ask => "ask",
            Self::BidIv => "bidIv",
            Self::Iv => "iv",
            Self::AskIv => "askIv",
            Self::Delta => "delta",
            Self::Gamma => "gamma",
            Self::Vega => "vega",
            Self::Theta => "theta",
            Self::OpenInterest => "oi",
            Self::Volume => "volume",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Bid => "Bid",
            Self::Mark => "Mark",
            Self::Ask => "Ask",
            Self::BidIv => "Bid IV",
            Self::Iv => "IV",
            Self::AskIv => "Ask IV",
            Self::Delta => "Delta",
            Self::Gamma => "Gamma",
            Self::Vega => "Vega",
            Self::Theta => "Theta",
            Self::OpenInterest => "OI",
            Self::Volume => "Volume",
        }
    }
}

impl Arranged for Column {
    fn starts(self) -> bool {
        matches!(
            self,
            Self::Bid | Self::Mark | Self::Ask | Self::Iv | Self::Delta | Self::OpenInterest
        )
    }
}

impl Column {
    /// What its title says on hover.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Bid => "The best bid",
            Self::Mark => "The venue's mark price",
            Self::Ask => "The best ask",
            Self::BidIv => "The volatility the best bid comes to, a year",
            Self::Iv => "The volatility of the mark price, a year",
            Self::AskIv => "The volatility the best ask comes to, a year",
            Self::Delta => "What it gains for a dollar more on the coin",
            Self::Gamma => "What its delta gains for a dollar more on the coin",
            Self::Vega => "What it gains in dollars for a point more of volatility",
            Self::Theta => "What it gains in dollars by a day passing",
            Self::OpenInterest => "Open interest, in coins",
            Self::Volume => "What was traded in 24 hours, in coins",
        }
    }
}

/// One Options Chain's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct OptionsChainSettings {
    #[serde(flatten)]
    pick: OptionsPick,
    /// In Unix milliseconds; `None` is the first at least a week away.
    #[serde(skip_serializing_if = "Option::is_none")]
    expiry: Option<u64>,
    #[serde(flatten)]
    columns: ColumnChoice<Column>,
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    /// `None` is dollars.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    prices: Option<Prices>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for OptionsChainSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        Self {
            pick: OptionsPick::read(members),
            expiry: members.get("expiry").and_then(Value::as_u64),
            columns: ColumnChoice::read(members),
            order: ColumnOrder::read(members),
            link: WidgetLink::read(members),
            prices: None,
        }
        .with_prices(choice::read(&value, "prices", Prices::default()))
    }
}

/// What prices are in, as the panel's row picks it.
pub(super) const PRICES: Offer<OptionsChainSettings, Prices> = Offer {
    name: "Prices",
    choices: Prices::ALL,
    read: OptionsChainSettings::prices,
    write: OptionsChainSettings::with_prices,
};

/// Where the settings hold a side's columns.
pub(super) const ARRANGING: Arranging<OptionsChainSettings, Column> = Arranging {
    shown: |settings| settings.order.arranged(|column| settings.shows(column)),
    order: |settings| &settings.order,
    with_order: |settings, order| OptionsChainSettings { order, ..settings },
};

impl OptionsChainSettings {
    /// The chain.
    pub fn pick(&self) -> &OptionsPick {
        &self.pick
    }

    /// These settings of the chain `pick` names. The expiry stays: most
    /// venues share their expiries.
    #[must_use]
    pub fn with_pick(mut self, pick: OptionsPick) -> Self {
        self.pick = pick;
        self
    }

    /// The expiry picked, in Unix milliseconds.
    pub fn expiry(&self) -> Option<u64> {
        self.expiry
    }

    #[must_use]
    pub fn with_expiry(mut self, expiry: u64) -> Self {
        self.expiry = Some(expiry);
        self
    }

    pub fn prices(&self) -> Prices {
        self.prices.unwrap_or_default()
    }

    #[must_use]
    pub fn with_prices(mut self, prices: Prices) -> Self {
        self.prices = choice::kept(prices, Prices::default());
        self
    }

    /// Whether each side shows `column`.
    pub fn shows(&self, column: Column) -> bool {
        self.columns.shows(column)
    }

    /// These settings with `column` shown or hidden; `None` for the last one
    /// that shows.
    pub fn toggled(&self, column: Column) -> Option<Self> {
        Some(Self {
            columns: self.columns.toggled(column)?,
            ..self.clone()
        })
    }

    /// The link color whose picks change its coin, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings of the coin of `market`, which their link color was
    /// sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let pick = self.pick.with_market(&market);
        self.with_pick(pick)
    }
}
