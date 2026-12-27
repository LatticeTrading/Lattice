//! The Correlation Finder's settings, saved in its tab's record:
//!
//! - `market`: the market the others are held against; Bybit's BTC/USDT
//!   perpetual while left out;
//! - `days`: how many days back (`"30"`, `"180"`, `"365"`; 90 while left
//!   out);
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id;
//!   the most alike first while left out;
//! - `columns` and `columnOrder`: the columns shown and their places
//!   ([`ColumnChoice`], [`ColumnOrder`]);
//! - `linkColor`: the link color whose picks it takes and that its rows go
//!   to; blue while left out, `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{MarketSelection, correlations::Correlated},
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{
            self, By, Sort, TableSettings,
            columns::{Arranged, Arranging, ColumnChoice, ColumnOrder},
        },
    },
};

/// How many days back the markets are compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Days {
    D30,
    D90,
    D180,
    D365,
}

impl Days {
    const DEFAULT: Self = Self::D90;

    pub const fn count(self) -> u16 {
        match self {
            Self::D30 => 30,
            Self::D90 => 90,
            Self::D180 => 180,
            Self::D365 => 365,
        }
    }
}

impl Choice for Days {
    const ALL: &'static [Self] = &[Self::D30, Self::D90, Self::D180, Self::D365];

    fn id(self) -> &'static str {
        match self {
            Self::D30 => "30",
            Self::D90 => "90",
            Self::D180 => "180",
            Self::D365 => "365",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::D30 => "30D",
            Self::D90 => "90D",
            Self::D180 => "180D",
            Self::D365 => "365D",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Market,
    Correlation,
    Beta,
    Days,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[Self::Market, Self::Correlation, Self::Beta, Self::Days];

    fn id(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::Correlation => "correlation",
            Self::Beta => "beta",
            Self::Days => "days",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Correlation => "Correlation",
            Self::Beta => "Beta",
            Self::Days => "Days",
        }
    }
}

impl table::Column for Column {
    type Row = Correlated;

    const DEFAULT: Self = Self::Correlation;
    const NAME: Self = Self::Market;

    fn hint(self) -> &'static str {
        match self {
            Self::Market => "A perpetual of the same exchange",
            Self::Correlation => {
                "Pearson correlation of its daily returns with the market's: 1 moves with it, 0 \
                 has nothing to do with it, -1 moves against it. A dash: too few days of both"
            }
            Self::Beta => {
                "How far it moved for each 1% the market moved: 1.4 is 1.4%. A dash: too few \
                 days of both"
            }
            Self::Days => "The days both have a return for",
        }
    }

    /// The name's is its narrowest. Together they fit the narrowest pane.
    fn width(self) -> f32 {
        match self {
            Self::Market => 96.0,
            Self::Correlation => 100.0,
            Self::Beta => 58.0,
            Self::Days => 54.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Market
    }

    fn by(self) -> Option<By<Correlated>> {
        Some(match self {
            Self::Market => By::Text(|row| Some(Cow::Borrowed(&row.symbol))),
            Self::Correlation => By::Figure(|row| row.correlation),
            Self::Beta => By::Figure(|row| row.beta),
            Self::Days => By::Figure(|row| row.samples),
        })
    }
}

impl Arranged for Column {
    fn always(self) -> bool {
        self == Self::Market
    }
}

/// One Correlation Finder's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct CorrelationFinderSettings {
    /// `None` is the default market. Boxed: a selection is several times the
    /// size of the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
    /// `None` is 90.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    days: Option<Days>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    columns: ColumnChoice<Column>,
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for CorrelationFinderSettings {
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
        .with_days(choice::read(&value, "days", Days::DEFAULT))
    }
}

/// The days as the controls pick them.
pub(super) const DAYS: Offer<CorrelationFinderSettings, Days> = Offer {
    name: "Period",
    choices: Days::ALL,
    read: CorrelationFinderSettings::days,
    write: CorrelationFinderSettings::with_days,
};

impl TableSettings for CorrelationFinderSettings {
    type Column = Column;

    const ARRANGING: Option<Arranging<Self, Column>> = Some(Arranging {
        shown: |settings| {
            settings
                .order
                .arranged(|column| settings.columns.shows(column))
        },
        order: |settings| &settings.order,
        with_order: |settings, order| Self { order, ..settings },
    });

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl CorrelationFinderSettings {
    /// The market the others are held against.
    pub fn market(&self) -> MarketSelection {
        self.market
            .as_deref()
            .cloned()
            .unwrap_or_else(MarketSelection::bybit_btc_usdt)
    }

    /// Whether a market was picked (the default one is asked about
    /// otherwise).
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

    /// How many days back the markets are compared.
    pub fn days(&self) -> Days {
        self.days.unwrap_or(Days::DEFAULT)
    }

    #[must_use]
    pub fn with_days(mut self, days: Days) -> Self {
        self.days = choice::kept(days, Days::DEFAULT);
        self
    }

    /// The columns shown of those that can be hidden.
    pub fn chosen(&self) -> Vec<Column> {
        self.columns.chosen()
    }

    /// These settings with `column` shown or hidden; the last one that can
    /// be hidden stays. Rows ordered by a column that goes are in the
    /// default order again.
    #[must_use]
    pub fn toggled(self, column: Column) -> Self {
        let Some(columns) = self.columns.toggled(column) else {
            return self;
        };
        let sorting = if columns.shows(self.sort()) {
            self.sorting
        } else {
            Sort::default()
        };
        Self {
            sorting,
            columns,
            ..self
        }
    }

    /// The link color whose picks it takes and that its rows go to, if any.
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
