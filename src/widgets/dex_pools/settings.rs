//! The DEX Pools' settings, saved in its tab's record:
//!
//! - `market`: the market whose coin's pools show and whose price they are
//!   held against; Bybit's BTC/USDT perpetual while left out;
//! - `minLiquidity`: the least a pool holds, in US dollars (10,000 or
//!   1,000,000; 100,000 while left out);
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id;
//!   the most liquidity first while left out;
//! - `linkColor`: the link color whose picks it takes; blue while left out,
//!   `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::borrow::Cow;

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::{MarketSelection, dex_pools::Pool},
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer},
        table::{self, By, Sort, TableSettings},
    },
};

/// The least a pool holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Least {
    TenThousand,
    HundredThousand,
    Million,
}

impl Least {
    const DEFAULT: Self = Self::HundredThousand;

    /// In US dollars.
    pub const fn dollars(self) -> u32 {
        match self {
            Self::TenThousand => 10_000,
            Self::HundredThousand => 100_000,
            Self::Million => 1_000_000,
        }
    }

    /// The one a saved figure is; the default for any other.
    fn read(saved: Option<&Value>) -> Self {
        let asked = saved.and_then(Value::as_f64);
        let mut offered = Self::ALL.iter().copied();
        offered
            .find(|least| asked == Some(f64::from(least.dollars())))
            .unwrap_or(Self::DEFAULT)
    }
}

impl Choice for Least {
    const ALL: &'static [Self] = &[Self::TenThousand, Self::HundredThousand, Self::Million];

    fn id(self) -> &'static str {
        match self {
            Self::TenThousand => "10000",
            Self::HundredThousand => "100000",
            Self::Million => "1000000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TenThousand => "$10K",
            Self::HundredThousand => "$100K",
            Self::Million => "$1M",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Pair,
    Dex,
    Chain,
    Liquidity,
    Volume,
    Price,
    Gap,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Pair,
        Self::Dex,
        Self::Chain,
        Self::Liquidity,
        Self::Volume,
        Self::Price,
        Self::Gap,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Pair => "pair",
            Self::Dex => "exchange",
            Self::Chain => "chain",
            Self::Liquidity => "liquidity",
            Self::Volume => "volume",
            Self::Price => "price",
            Self::Gap => "gap",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Pair => "Pair",
            Self::Dex => "Exchange",
            Self::Chain => "Chain",
            Self::Liquidity => "Liquidity",
            Self::Volume => "24H Volume",
            Self::Price => "Price",
            Self::Gap => "Gap",
        }
    }
}

impl table::Column for Column {
    type Row = Pool;

    const DEFAULT: Self = Self::Liquidity;
    const NAME: Self = Self::Pair;

    fn hint(self) -> &'static str {
        match self {
            Self::Pair => "The pool's two coins, and what a trade in it pays",
            Self::Dex => "The decentralized exchange it is on",
            Self::Chain => "The chain it is on",
            Self::Liquidity => {
                "What both sides of the pool are worth, in US dollars. It is not what can be \
                 traded at the price"
            }
            Self::Volume => "What traded in the pool over the last 24 hours, in US dollars",
            Self::Price => "What one coin costs in the pool, in US dollars",
            Self::Gap => {
                "How far the pool's price is from the market's, in basis points: 100 is 1%. The \
                 pool's price is up to 5 minutes old, so a small gap is its fee and that delay"
            }
        }
    }

    /// The name's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Pair => 136.0,
            Self::Dex => 98.0,
            Self::Chain | Self::Liquidity => 78.0,
            Self::Price => 74.0,
            Self::Volume => 84.0,
            Self::Gap => 80.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Pair | Self::Dex | Self::Chain)
    }

    fn by(self) -> Option<By<Pool>> {
        fn text(text: &Option<String>) -> Option<Cow<'_, str>> {
            text.as_deref().map(Cow::Borrowed)
        }
        Some(match self {
            Self::Pair => By::Text(|row| Some(Cow::Borrowed(&row.pair))),
            Self::Dex => By::Text(|row| text(&row.dex)),
            Self::Chain => By::Text(|row| text(&row.chain)),
            Self::Liquidity => By::Figure(|row| row.liquidity),
            Self::Volume => By::Figure(|row| row.volume),
            // All of them are held against one price, so the one furthest
            // over it is the dearest, whatever that price is.
            Self::Price | Self::Gap => By::Figure(|row| row.price),
        })
    }
}

/// One DEX Pools' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DexPoolsSettings {
    /// `None` is the default market. Boxed: a selection is several times the
    /// size of the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
    /// `None` is 100,000.
    #[serde(
        rename = "minLiquidity",
        skip_serializing_if = "Option::is_none",
        serialize_with = "in_dollars"
    )]
    least: Option<Least>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    link: WidgetLink,
}

fn in_dollars<S: Serializer>(least: &Option<Least>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(least.unwrap_or(Least::DEFAULT).dollars())
}

impl From<Value> for DexPoolsSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        Self {
            sorting: Sort::read(&value),
            link: WidgetLink::read(members),
            ..Self::default()
        }
        .with_market(members.get("market").and_then(MarketSelection::from_value))
        .with_least(Least::read(members.get("minLiquidity")))
    }
}

/// The least liquidity as the bar picks it.
pub(super) const LEAST: Offer<DexPoolsSettings, Least> = Offer {
    name: "Min. liquidity",
    choices: Least::ALL,
    read: DexPoolsSettings::least,
    write: DexPoolsSettings::with_least,
};

impl TableSettings for DexPoolsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl DexPoolsSettings {
    /// The market whose coin's pools show.
    pub fn market(&self) -> MarketSelection {
        self.market
            .as_deref()
            .cloned()
            .unwrap_or_else(MarketSelection::bybit_btc_usdt)
    }

    /// Whether a market was picked (the default one shows otherwise).
    pub fn has_market(&self) -> bool {
        self.market.is_some()
    }

    /// These settings about `market` (`None`: the default one).
    #[must_use]
    pub fn with_market(mut self, market: Option<MarketSelection>) -> Self {
        self.market = market
            .filter(|market| *market != MarketSelection::bybit_btc_usdt())
            .map(Box::new);
        self
    }

    /// The least a pool holds.
    pub fn least(&self) -> Least {
        self.least.unwrap_or(Least::DEFAULT)
    }

    #[must_use]
    pub fn with_least(mut self, least: Least) -> Self {
        self.least = choice::kept(least, Least::DEFAULT);
        self
    }

    /// The link color whose picks it takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings about `market`, which their link color was sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_market(Some(market))
    }
}
