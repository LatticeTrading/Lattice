//! The Futures Curve's settings, saved in its tab's record:
//!
//! - `asset`: the coin; BTC while left out;
//! - `minDays`: how many days a contract has left at the fewest to be on its
//!   line, [`MIN_DAYS`]; 14 while left out;
//! - `margin`: `linear` or `inverse` contracts alone; all while left out;
//! - `excludedVenues`: the exchanges left out, by id;
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id;
//!   the first to expire first while left out;
//! - `columns` and `columnOrder`: the columns shown and their places
//!   ([`ColumnChoice`], [`ColumnOrder`]);
//! - `linkColor`: the link color whose picks it takes and that its contracts
//!   go to; blue while left out, `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::{borrow::Cow, ops::RangeInclusive};

use serde::Serialize;
use serde_json::Value;

use super::curve::Contract;
use crate::{
    data::ferris::MarketSelection,
    format,
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{
            self, By, Sort, TableSettings,
            columns::{Arranged, Arranging, ColumnChoice, ColumnOrder},
        },
    },
};

const DEFAULT_ASSET: &str = "BTC";
/// The fewest days to expiry a contract on its line may be asked to have.
pub(super) const MIN_DAYS: RangeInclusive<u16> = 0..=180;
const DEFAULT_DAYS: u16 = 14;

/// Which contracts show, by what they settle in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Margin {
    #[default]
    All,
    /// In a dollar.
    Linear,
    /// In the coin.
    Inverse,
}

impl Margin {
    pub(super) fn takes(self, inverse: bool) -> bool {
        match self {
            Self::All => true,
            Self::Linear => !inverse,
            Self::Inverse => inverse,
        }
    }
}

impl Choice for Margin {
    const ALL: &'static [Self] = &[Self::All, Self::Linear, Self::Inverse];

    fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Linear => "linear",
            Self::Inverse => "inverse",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Linear => "Linear",
            Self::Inverse => "Inverse",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Contract,
    Expiry,
    Days,
    Basis,
    Annualised,
    Volume,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Contract,
        Self::Expiry,
        Self::Days,
        Self::Basis,
        Self::Annualised,
        Self::Volume,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Contract => "contract",
            Self::Expiry => "expiry",
            Self::Days => "days",
            Self::Basis => "basis",
            Self::Annualised => "annualised",
            Self::Volume => "volume",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Contract => "Contract",
            Self::Expiry => "Expiry",
            Self::Days => "Days",
            Self::Basis => "Basis",
            Self::Annualised => "Annualised",
            Self::Volume => "24h volume",
        }
    }
}

impl table::Column for Column {
    type Row = Contract;

    const DEFAULT: Self = Self::Expiry;
    const NAME: Self = Self::Contract;

    fn hint(self) -> &'static str {
        match self {
            Self::Contract => {
                "Faint: nothing was traded in 24 hours, so its mark is a formula's and nobody's \
                 price"
            }
            Self::Expiry => "The day it settles, UTC",
            Self::Days => {
                "Days to expiry. Under Min days on line, which the settings hold, a contract is \
                 not on the plot"
            }
            Self::Basis => "How far its mark is from its index: mark / index - 1",
            Self::Annualised => {
                "The basis a year: basis × 365 / days, simple, not compounded. Days before expiry \
                 a small basis is a large one a year"
            }
            Self::Volume => "What was traded in 24 hours, in dollars",
        }
    }

    /// The contract's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Contract => 164.0,
            Self::Expiry => 90.0,
            Self::Days => 52.0,
            Self::Basis => 70.0,
            Self::Annualised => 92.0,
            Self::Volume => 88.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Contract | Self::Expiry)
    }

    fn by(self) -> Option<By<Contract>> {
        Some(match self {
            Self::Contract => By::Text(|row| Some(Cow::Owned(row.title()))),
            // As text, which reads from the first.
            Self::Expiry => By::Text(|row| Some(Cow::Owned(format::iso_time(Some(row.expiry))))),
            Self::Days => By::Figure(|row| Some(row.days)),
            Self::Basis => By::Figure(|row| row.basis),
            Self::Annualised => By::Figure(|row| row.annualised),
            Self::Volume => By::Figure(|row| row.volume),
        })
    }
}

impl Arranged for Column {
    fn always(self) -> bool {
        self == Self::Contract
    }
}

/// One Futures Curve's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct CurveSettings {
    /// `None` is BTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<String>,
    /// `None` is [`DEFAULT_DAYS`].
    #[serde(rename = "minDays", skip_serializing_if = "Option::is_none")]
    min_days: Option<u16>,
    /// `None` is all.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    margin: Option<Margin>,
    /// In order, each once.
    #[serde(rename = "excludedVenues", skip_serializing_if = "Vec::is_empty")]
    excluded: Vec<String>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    columns: ColumnChoice<Column>,
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for CurveSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        let days = members.get("minDays").and_then(Value::as_f64);
        let excluded = members.get("excludedVenues").and_then(Value::as_array);
        let excluded = excluded.into_iter().flatten().filter_map(Value::as_str);
        let settings = Self {
            sorting: Sort::read(&value),
            columns: ColumnChoice::read(members),
            order: ColumnOrder::read(members),
            link: WidgetLink::read(members),
            ..Self::default()
        }
        .with_asset(
            members
                .get("asset")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )
        // `as` saturates.
        .with_min_days(days.map_or(DEFAULT_DAYS, |days| days.round() as u16))
        .with_margin(choice::read(&value, "margin", Margin::default()));
        excluded.fold(settings, |settings, id| settings.with_venue(id, false))
    }
}

/// The margin type as the settings panel picks it.
pub(super) const MARGIN: Offer<CurveSettings, Margin> = Offer {
    name: "Margin",
    choices: Margin::ALL,
    read: CurveSettings::margin,
    write: CurveSettings::with_margin,
};

impl TableSettings for CurveSettings {
    type Column = Column;

    const ARRANGING: Option<Arranging<Self, Column>> = Some(Arranging {
        shown: |settings| settings.order.arranged(|column| settings.shows(column)),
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

impl CurveSettings {
    /// The coin, upper case.
    pub fn asset(&self) -> &str {
        self.asset.as_deref().unwrap_or(DEFAULT_ASSET)
    }

    /// These settings of `asset`; the default coin's for an empty one.
    #[must_use]
    pub fn with_asset(mut self, asset: &str) -> Self {
        let asset = asset.trim().to_ascii_uppercase();
        self.asset = (!asset.is_empty() && asset != DEFAULT_ASSET).then_some(asset);
        self
    }

    /// How many days a contract on its line has left at the fewest.
    pub fn min_days(&self) -> u16 {
        self.min_days.unwrap_or(DEFAULT_DAYS)
    }

    #[must_use]
    pub fn with_min_days(mut self, days: u16) -> Self {
        let days = days.clamp(*MIN_DAYS.start(), *MIN_DAYS.end());
        self.min_days = (days != DEFAULT_DAYS).then_some(days);
        self
    }

    pub fn margin(&self) -> Margin {
        self.margin.unwrap_or_default()
    }

    #[must_use]
    pub fn with_margin(mut self, margin: Margin) -> Self {
        self.margin = choice::kept(margin, Margin::default());
        self
    }

    /// The exchanges left out, by id.
    pub fn excluded(&self) -> &[String] {
        &self.excluded
    }

    /// These settings with `exchange` taken in (`on`) or left out; an empty
    /// id changes nothing.
    #[must_use]
    pub fn with_venue(mut self, exchange: &str, on: bool) -> Self {
        let exchange = exchange.trim().to_ascii_lowercase();
        if exchange.is_empty() {
            return self;
        }
        self.excluded.retain(|kept| *kept != exchange);
        if !on {
            self.excluded.push(exchange);
            self.excluded.sort();
        }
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

    /// The link color whose picks it takes and that its contracts go to, if
    /// any.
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
        self.with_asset(&market.base)
    }
}
