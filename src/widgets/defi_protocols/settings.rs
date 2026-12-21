//! The DeFi Protocols' settings, saved in its tab's record:
//!
//! - `category`: the DefiLlama category listed (`"Derivatives"`); every
//!   category while left out;
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id
//!   (`"name"`, `"change7d"`); by TVL, largest first, while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a column it does not know is the TVL, a category that is not
//! text is every category.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::defillama::ProtocolRow,
    widgets::common::{
        choice::Choice,
        table::{self, By, Sort, TableSettings},
    },
};

/// The longest category kept: DefiLlama's run to about thirty characters.
const MAX_CATEGORY: usize = 64;

/// A column of the table. The rank is the TVL's order already, so the
/// rows are not ordered by it; the chains are, by how many they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    /// The protocol's place by TVL among what is listed.
    Rank,
    Name,
    Tvl,
    Change1h,
    Change1d,
    Change7d,
    Category,
    Chains,
    Mcap,
    McapTvl,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Tvl,
        Self::Change1h,
        Self::Change1d,
        Self::Change7d,
        Self::Category,
        Self::Chains,
        Self::Mcap,
        Self::McapTvl,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Tvl => "tvl",
            Self::Change1h => "change1h",
            Self::Change1d => "change1d",
            Self::Change7d => "change7d",
            Self::Category => "category",
            Self::Chains => "chains",
            Self::Mcap => "mcap",
            Self::McapTvl => "mcapTvl",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Name",
            Self::Tvl => "TVL",
            Self::Change1h => "1H",
            Self::Change1d => "1D",
            Self::Change7d => "7D",
            Self::Category => "Category",
            Self::Chains => "Chains",
            Self::Mcap => "Mcap",
            Self::McapTvl => "Mcap/TVL",
        }
    }
}

impl table::Column for Column {
    type Row = ProtocolRow;

    const DEFAULT: Self = Self::Tvl;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place by TVL among the protocols listed",
            Self::Name => "The protocol, and its token's symbol",
            Self::Tvl => {
                "Total value locked, in US dollars. For a CEX: the assets in its known wallets"
            }
            Self::Change1h => "How its TVL moved over the last hour",
            Self::Change1d => "How its TVL moved over the last day",
            Self::Change7d => "How its TVL moved over the last week",
            Self::Category => "DefiLlama's category",
            Self::Chains => "The chains it is on: the first, and how many more",
            Self::Mcap => "Its token's market capitalization, in US dollars",
            Self::McapTvl => "Its token's market capitalization over its TVL",
        }
    }

    /// The name's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Rank => 40.0,
            Self::Name => 170.0,
            Self::Tvl | Self::Mcap | Self::McapTvl => 80.0,
            Self::Change1h | Self::Change1d | Self::Change7d => 72.0,
            Self::Category => 140.0,
            Self::Chains => 130.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Category | Self::Chains)
    }

    fn by(self) -> Option<By<ProtocolRow>> {
        Some(match self {
            Self::Rank => return None,
            Self::Name => By::Text(|row| Some(Cow::Borrowed(&row.name))),
            Self::Tvl => By::Figure(|row| row.tvl),
            Self::Change1h => By::Figure(|row| row.change_1h),
            Self::Change1d => By::Figure(|row| row.change_1d),
            Self::Change7d => By::Figure(|row| row.change_7d),
            Self::Category => By::Text(|row| row.category.as_deref().map(Cow::Borrowed)),
            Self::Chains => {
                By::Figure(|row| (!row.chains.is_empty()).then_some(row.chains.len() as f64))
            }
            Self::Mcap => By::Figure(|row| row.mcap),
            Self::McapTvl => By::Figure(ProtocolRow::mcap_to_tvl),
        })
    }
}

/// One DeFi Protocols' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DefiProtocolsSettings {
    /// `None` lists every category.
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<String>,
    #[serde(flatten)]
    sorting: Sort<Column>,
}

impl From<Value> for DefiProtocolsSettings {
    fn from(value: Value) -> Self {
        Self {
            category: None,
            sorting: Sort::read(&value),
        }
        .with_category(value.get("category").and_then(Value::as_str))
    }
}

impl TableSettings for DefiProtocolsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl DefiProtocolsSettings {
    /// The category listed; `None` for every one.
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }

    /// These settings listing `category`, or every one.
    #[must_use]
    pub fn with_category(mut self, category: Option<&str>) -> Self {
        self.category = category
            .map(str::trim)
            .filter(|category| !category.is_empty() && category.chars().count() <= MAX_CATEGORY)
            .map(str::to_owned);
        self
    }
}
