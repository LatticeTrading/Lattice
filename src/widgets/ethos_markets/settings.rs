//! The Ethos Markets' settings, saved in its tab's record:
//!
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id
//!   (`"name"`, `"backing"`); by the day's volume, largest first, while
//!   left out;
//! - `unit`: `"usd"` for amounts in US dollars; WHUF while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a column or a unit it does not know is the default.

use std::borrow::Cow;

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::ethos::Market,
    widgets::common::{
        ethos::Unit,
        table::{self, By, Sort, TableSettings},
    },
};

/// A column of the table. The rank is the day's volume's order already,
/// and a level's order is its score's, so the rows are ordered by neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    /// The market's place by the day's volume among every market.
    Rank,
    Name,
    Trust,
    Distrust,
    Change,
    Volume24h,
    Volume,
    Backing,
    Score,
    Level,
}

impl table::Column for Column {
    type Row = Market;

    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Trust,
        Self::Distrust,
        Self::Change,
        Self::Volume24h,
        Self::Volume,
        Self::Backing,
        Self::Score,
        Self::Level,
    ];
    const DEFAULT: Self = Self::Volume24h;
    const NAME: Self = Self::Name;

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Trust => "trust",
            Self::Distrust => "distrust",
            Self::Change => "change24h",
            Self::Volume24h => "volume24h",
            Self::Volume => "volume",
            Self::Backing => "backing",
            Self::Score => "score",
            Self::Level => "level",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Person",
            Self::Trust => "Trust",
            Self::Distrust => "Distrust",
            Self::Change => "24H",
            Self::Volume24h => "Vol 24H",
            Self::Volume => "Volume",
            Self::Backing => "Backing",
            Self::Score => "Score",
            Self::Level => "Level",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place by the last day's volume among every market",
            Self::Name => "The person the market is on, and their handle on X",
            Self::Trust => "What trust in the person costs, in WHUF: between 0 and 1",
            Self::Distrust => {
                "What distrust in the person costs, in WHUF: one less the trust price"
            }
            Self::Change => "How the trust price moved over the last day",
            Self::Volume24h => "What was traded in the market over the last day",
            Self::Volume => "What was traded in the market since it opened",
            Self::Backing => "What the market holds for those who bought into it",
            Self::Score => "The person's Ethos credibility score, from 0 to 2,800",
            Self::Level => "The level the score is in, from Untrusted to Renowned",
        }
    }

    /// The person's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Rank => 40.0,
            Self::Name => 190.0,
            Self::Trust | Self::Distrust | Self::Change => 72.0,
            Self::Volume24h | Self::Volume | Self::Backing => 84.0,
            Self::Score => 64.0,
            Self::Level => 110.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Level)
    }

    fn by(self) -> Option<By<Market>> {
        Some(match self {
            Self::Rank | Self::Level => return None,
            // A market with no person goes by its number.
            Self::Name => By::Text(|market| Some(Cow::Owned(market.name()))),
            Self::Trust => By::Figure(|market| market.trust_price),
            Self::Distrust => By::Figure(|market| market.distrust_price),
            Self::Change => By::Figure(|market| market.change_24h),
            Self::Volume24h => By::Figure(|market| market.volume_24h),
            Self::Volume => By::Figure(|market| market.volume_total),
            Self::Backing => By::Figure(|market| market.backing),
            Self::Score => By::Figure(Market::score),
        })
    }
}

fn save_unit<S: Serializer>(unit: &Option<Unit>, serializer: S) -> Result<S::Ok, S::Error> {
    match unit {
        Some(unit) => serializer.serialize_str(unit.id()),
        None => serializer.serialize_none(),
    }
}

/// One Ethos Markets' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosMarketsSettings {
    #[serde(flatten)]
    sorting: Sort<Column>,
    /// `None` counts in WHUF.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_unit")]
    unit: Option<Unit>,
}

impl From<Value> for EthosMarketsSettings {
    fn from(value: Value) -> Self {
        let unit = value
            .get("unit")
            .and_then(Value::as_str)
            .and_then(Unit::from_id);
        Self {
            sorting: Sort::read(&value),
            unit: None,
        }
        .with_unit(unit.unwrap_or(Unit::DEFAULT))
    }
}

impl TableSettings for EthosMarketsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl EthosMarketsSettings {
    /// What amounts are counted in.
    pub fn unit(&self) -> Unit {
        self.unit.unwrap_or(Unit::DEFAULT)
    }

    #[must_use]
    pub fn with_unit(mut self, unit: Unit) -> Self {
        self.unit = (unit != Unit::DEFAULT).then_some(unit);
        self
    }
}
