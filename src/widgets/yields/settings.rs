//! The Yields' settings, saved in its tab's record:
//!
//! - `market`: the market the rates are held against; Bybit's BTC/USDT
//!   perpetual while left out;
//! - `show`: rates of its `coin` or of `dollars` alone; both while left out;
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id;
//!   while left out, the highest first of what a rate and the short add up
//!   to, or of the supply rate where nothing adds up;
//! - `columns` and `columnOrder`: the columns shown and their places
//!   ([`ColumnChoice`], [`ColumnOrder`]);
//! - `linkColor`: the link color whose picks it takes; blue while left out,
//!   `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use super::session::Row;
use crate::{
    data::ferris::{MarketSelection, yields::Kind},
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{
            self, By, Sort, TableSettings,
            columns::{Arranged, Arranging, ColumnChoice, ColumnOrder},
        },
    },
};

/// Which rates show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Show {
    /// Those on the market's coin.
    Coin,
    Dollars,
    #[default]
    Both,
}

impl Choice for Show {
    const ALL: &'static [Self] = &[Self::Coin, Self::Dollars, Self::Both];

    fn id(self) -> &'static str {
        match self {
            Self::Coin => "coin",
            Self::Dollars => "dollars",
            Self::Both => "both",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Coin => "Coin",
            Self::Dollars => "Dollars",
            Self::Both => "Both",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Name,
    Chain,
    Kind,
    Supply,
    WithShort,
    Borrow,
    Size,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Name,
        Self::Chain,
        Self::Kind,
        Self::Supply,
        Self::WithShort,
        Self::Borrow,
        Self::Size,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Chain => "chain",
            Self::Kind => "kind",
            Self::Supply => "supply",
            Self::WithShort => "withShort",
            Self::Borrow => "borrow",
            Self::Size => "size",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Chain => "Chain",
            Self::Kind => "Kind",
            Self::Supply => "Supply APR",
            Self::WithShort => "With short perp",
            Self::Borrow => "Borrow APR",
            Self::Size => "Size",
        }
    }
}

impl table::Column for Column {
    type Row = Row;

    const DEFAULT: Self = Self::WithShort;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Name => "Where the rate is paid, and on what",
            Self::Chain => "The chain it is on",
            Self::Kind => "How it is earned: staked, lent, held, or lent through a managed vault",
            Self::Supply => {
                "What supplying pays now, in percent a year: not compounded, as funding is"
            }
            Self::WithShort => {
                "The supply rate and the perpetual's funding: what holding the coin there and \
                 shorting the perpetual pays a year now, before costs"
            }
            Self::Borrow => {
                "What borrowing the same costs now, in percent a year, not compounded. A dash: \
                 it cannot be borrowed there, or the source does not say"
            }
            Self::Size => "What is supplied there, in dollars",
        }
    }

    /// The name's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Name => 170.0,
            Self::Chain => 114.0,
            Self::Kind => 70.0,
            Self::Supply | Self::Borrow => 92.0,
            Self::WithShort => 130.0,
            Self::Size => 80.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Chain | Self::Kind)
    }

    fn by(self) -> Option<By<Row>> {
        Some(match self {
            Self::Name => By::Text(|row| Some(Cow::Borrowed(&row.name))),
            Self::Chain => By::Text(|row| row.rate.chain.as_deref().map(Cow::Borrowed)),
            Self::Kind => By::Text(|row| row.rate.kind.map(Kind::label).map(Cow::Borrowed)),
            Self::Supply => By::Figure(|row| row.rate.apr),
            Self::WithShort => By::Figure(|row| row.with_short.as_ref().ok().copied()),
            Self::Borrow => By::Figure(|row| row.rate.borrow_apr),
            Self::Size => By::Figure(|row| row.rate.size_usd),
        })
    }
}

impl Arranged for Column {
    fn always(self) -> bool {
        self == Self::Name
    }
}

/// One Yields' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct YieldsSettings {
    /// `None` is the default market. Boxed: a selection is several times the
    /// size of the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
    /// `None` is both.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    show: Option<Show>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    columns: ColumnChoice<Column>,
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    #[serde(flatten)]
    link: WidgetLink,
    /// Not saved: no rate shown is one the perpetual's funding adds to, so
    /// rows nobody ordered are by the supply rate.
    #[serde(skip)]
    alone: bool,
}

impl From<Value> for YieldsSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        Self {
            sorting: Sort::read(&value),
            columns: ColumnChoice::read(members),
            order: ColumnOrder::read(members),
            link: WidgetLink::read(members),
            ..Self::default()
        }
        .with_market(members.get("market").and_then(MarketSelection::from_value))
        .with_show(choice::read(&value, "show", Show::default()))
    }
}

/// Which rates show, as the controls pick it.
pub(super) const SHOW: Offer<YieldsSettings, Show> = Offer {
    name: "Show",
    choices: Show::ALL,
    read: YieldsSettings::show,
    write: YieldsSettings::with_show,
};

impl TableSettings for YieldsSettings {
    type Column = Column;

    const ARRANGING: Option<Arranging<Self, Column>> = Some(Arranging {
        shown: |settings| settings.order.arranged(|column| settings.shows(column)),
        order: |settings| &settings.order,
        with_order: |settings, order| Self {
            order,
            alone: false,
            ..settings
        },
    });

    fn sorting(&self) -> Sort<Column> {
        let sums = !self.alone && self.shows(Column::WithShort);
        if self.sorting == Sort::default() && !sums {
            Sort::of(Column::Supply, false)
        } else {
            self.sorting
        }
    }

    fn with_sorting(self, sorting: Sort<Column>) -> Self {
        Self {
            sorting,
            alone: false,
            ..self
        }
    }
}

impl YieldsSettings {
    /// The market the rates are held against.
    pub fn market(&self) -> MarketSelection {
        self.market
            .as_deref()
            .cloned()
            .unwrap_or_else(MarketSelection::bybit_btc_usdt)
    }

    /// Whether a market was picked.
    pub fn has_market(&self) -> bool {
        self.market.is_some()
    }

    /// These settings of `market` (`None`: the default one).
    #[must_use]
    pub fn with_market(mut self, market: Option<MarketSelection>) -> Self {
        self.market = market
            .filter(|market| *market != MarketSelection::bybit_btc_usdt())
            .map(Box::new);
        self
    }

    /// These settings where no rate shown adds up with a perpetual's funding
    /// (`alone`).
    #[must_use]
    pub fn with_rates_alone(mut self, alone: bool) -> Self {
        self.alone = alone;
        self
    }

    pub fn show(&self) -> Show {
        self.show.unwrap_or_default()
    }

    #[must_use]
    pub fn with_show(mut self, show: Show) -> Self {
        self.show = choice::kept(show, Show::default());
        self
    }

    /// Whether `column` shows.
    pub fn shows(&self, column: Column) -> bool {
        self.columns.shows(column)
    }

    /// These settings with `column` shown or hidden; `None` for the last one
    /// that can be hidden. Rows ordered by a column that goes are in the
    /// default order again.
    pub fn toggled(&self, column: Column) -> Option<Self> {
        let columns = self.columns.toggled(column)?;
        let sorting = if columns.shows(self.sort()) {
            self.sorting
        } else {
            Sort::default()
        };
        Some(Self {
            sorting,
            columns,
            ..self.clone()
        })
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

    /// These settings of `market`, which their link color was sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_market(Some(market))
    }
}
