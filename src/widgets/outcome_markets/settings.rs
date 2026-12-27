//! The Outcome Markets' settings, saved in its tab's record:
//!
//! - `group`: what the markets listed are about (`"rates"`, `"price"`,
//!   `"other"`; everything while left out);
//! - `asset`: the coin they are about, any while left out;
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id;
//!   what was traded most in 24 hours first while left out;
//! - `history`: the chart under the table, shown while left out;
//! - `linkColor`: the link color whose picks it takes and that its coins go
//!   to; none while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use super::session::Row;
use crate::{
    data::ferris::{
        Filed, MarketSelection,
        coin::{self, coin_of},
        outcomes::Topic,
    },
    format,
    link::{LaterLink, LinkColor},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{self, By, Sort, TableSettings},
    },
};

/// What the markets listed are about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Group {
    #[default]
    All,
    Rates,
    Prices,
    Other,
}

impl Group {
    pub fn takes(self, topic: Topic) -> bool {
        match self {
            Self::All => true,
            Self::Rates => topic == Topic::Rates,
            Self::Prices => topic == Topic::Price,
            Self::Other => topic == Topic::Other,
        }
    }
}

impl Choice for Group {
    const ALL: &'static [Self] = &[Self::All, Self::Rates, Self::Prices, Self::Other];

    fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Rates => "rates",
            Self::Prices => "price",
            Self::Other => "other",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Rates => "Rates",
            Self::Prices => "Prices",
            Self::Other => "Other",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Market,
    Probability,
    Change,
    Distance,
    Expiry,
    Volume,
    Shares,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Market,
        Self::Probability,
        Self::Change,
        Self::Distance,
        Self::Expiry,
        Self::Volume,
        Self::Shares,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::Probability => "probability",
            Self::Change => "change",
            Self::Distance => "distance",
            Self::Expiry => "expiry",
            Self::Volume => "volume",
            Self::Shares => "shares",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Probability => "Probability",
            Self::Change => "24h",
            Self::Distance => "Distance",
            Self::Expiry => "Expiry",
            Self::Volume => "Volume",
            Self::Shares => "Shares",
        }
    }
}

impl table::Column for Column {
    type Row = Row;

    const DEFAULT: Self = Self::Volume;
    const NAME: Self = Self::Market;

    fn hint(self) -> &'static str {
        match self {
            Self::Market => "What has to happen, or a question with what may come of it under it",
            Self::Probability => {
                "What its price makes of its chance; the outcomes of one question add up to 100%"
            }
            Self::Change => "How far its price moved in 24 hours, in points",
            Self::Distance => "How far the level is from the coin's mark price on Hyperliquid now",
            Self::Expiry => "When it is settled",
            Self::Volume => "What was traded in 24 hours, of both sides",
            Self::Shares => {
                "The shares outstanding that say it happens; each pays 1 USDC if it does"
            }
        }
    }

    /// The market's is its narrowest. Together they fit a pane half as wide
    /// as a window of 1280.
    fn width(self) -> f32 {
        match self {
            Self::Market => 146.0,
            Self::Probability => 88.0,
            Self::Change => 80.0,
            Self::Distance => 78.0,
            Self::Expiry => 90.0,
            Self::Volume => 72.0,
            Self::Shares => 70.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Market
    }

    fn by(self) -> Option<By<Row>> {
        Some(match self {
            Self::Market => By::Text(|row| Some(Cow::Owned(row.name()))),
            Self::Probability => By::Figure(|row| row.outcome()?.probability),
            Self::Change => By::Figure(|row| row.outcome()?.change_24h),
            Self::Distance => By::Figure(|row| row.distance),
            // As text, which reads from the first.
            Self::Expiry => By::Text(|row| {
                let expires = row.market.expires_ms?;
                Some(Cow::Owned(format::iso_time(Some(expires))))
            }),
            Self::Volume => By::Figure(Row::volume),
            Self::Shares => By::Figure(|row| row.outcome()?.shares),
        })
    }
}

/// One Outcome Markets' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct OutcomeMarketsSettings {
    /// `None` is everything.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    group: Option<Group>,
    /// Upper case; `None` is any.
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<String>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    /// `Some(false)` hides the chart; `None` shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    history: Option<bool>,
    #[serde(flatten)]
    link: LaterLink,
}

impl From<Value> for OutcomeMarketsSettings {
    fn from(value: Value) -> Self {
        let history = value.get("history").and_then(Value::as_bool);
        let asset = value.get("asset").and_then(Value::as_str);
        Self {
            sorting: Sort::read(&value),
            link: LaterLink::read(&value),
            ..Self::default()
        }
        .with_group(choice::read(&value, "group", Group::default()))
        .with_asset(asset.unwrap_or_default())
        .with_history(history.unwrap_or(true))
    }
}

/// The group as the bar's select picks it.
pub(super) const GROUP: Offer<OutcomeMarketsSettings, Group> = Offer {
    name: "Group",
    choices: Group::ALL,
    read: OutcomeMarketsSettings::group,
    write: OutcomeMarketsSettings::with_group,
};

impl TableSettings for OutcomeMarketsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl OutcomeMarketsSettings {
    pub fn group(&self) -> Group {
        self.group.unwrap_or_default()
    }

    #[must_use]
    pub fn with_group(mut self, group: Group) -> Self {
        self.group = choice::kept(group, Group::default());
        self
    }

    /// The coin the markets listed are about, if only one's are.
    pub fn asset(&self) -> Option<&str> {
        self.asset.as_deref()
    }

    /// These settings listing the markets of `asset`; of any for an empty
    /// one.
    #[must_use]
    pub fn with_asset(mut self, asset: &str) -> Self {
        let coin = coin::named(asset).coin;
        self.asset = (!coin.is_empty()).then_some(coin);
        self
    }

    /// Whether the chart shows, where there is room for it.
    pub fn history(&self) -> bool {
        self.history.unwrap_or(true)
    }

    #[must_use]
    pub fn with_history(mut self, shown: bool) -> Self {
        self.history = (!shown).then_some(false);
        self
    }

    /// The link color whose picks it takes and that its coins go to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    #[must_use]
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings listing the coin of `market`, which their link color
    /// was sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let native = market.exchange_market_id.as_deref();
        self.with_asset(&coin_of(&market.exchange, native, &market.base, Filed::Unsaid).coin)
    }
}
