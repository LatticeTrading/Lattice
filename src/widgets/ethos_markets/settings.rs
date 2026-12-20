//! The Ethos Markets' settings, saved in its tab's record:
//!
//! - `sort`: the column the rows are ordered by, under its id (`"name"`,
//!   `"backing"`); the day's volume while left out;
//! - `reversed`: `true` for the column's other direction (a figure's
//!   smallest first, a name's last first); left out otherwise;
//! - `unit`: `"usd"` for amounts in US dollars; WHUF while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a column or a unit it does not know is the default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::widgets::common::ethos::Unit;

/// A column of the table.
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

impl Column {
    /// Every column, in the order the table shows them.
    pub const ALL: [Self; 10] = [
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
    /// The one the rows are ordered by until told otherwise.
    pub const DEFAULT: Self = Self::Volume24h;

    /// What settings save for it, and its test ids end with.
    pub fn id(self) -> &'static str {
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

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|column| column.id() == id)
    }

    /// Its title.
    pub fn title(self) -> &'static str {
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

    /// What its title says on hover.
    pub fn hint(self) -> &'static str {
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

    /// Whether its cells are figures: set against its right edge.
    pub fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Level)
    }

    /// Whether the rows can be ordered by it (the rank is the day's
    /// volume's order already, and a level's order is its score's).
    pub fn sorts(self) -> bool {
        !matches!(self, Self::Rank | Self::Level)
    }

    /// Whether it is ordered largest first until reversed: a figure is, a
    /// name reads from A.
    pub fn descends(self) -> bool {
        self != Self::Name
    }
}

fn save_column<S: Serializer>(column: &Option<Column>, serializer: S) -> Result<S::Ok, S::Error> {
    match column {
        Some(column) => serializer.serialize_str(column.id()),
        None => serializer.serialize_none(),
    }
}

fn save_unit<S: Serializer>(unit: &Option<Unit>, serializer: S) -> Result<S::Ok, S::Error> {
    match unit {
        Some(unit) => serializer.serialize_str(unit.id()),
        None => serializer.serialize_none(),
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// One Ethos Markets' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosMarketsSettings {
    /// `None` orders by the day's volume.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_column"
    )]
    sort: Option<Column>,
    /// The sorted column's other direction.
    #[serde(skip_serializing_if = "is_false")]
    reversed: bool,
    /// `None` counts in WHUF.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_unit")]
    unit: Option<Unit>,
}

impl From<Value> for EthosMarketsSettings {
    fn from(value: Value) -> Self {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        let sort = text("sort")
            .and_then(Column::from_id)
            .filter(|column| column.sorts())
            .unwrap_or(Column::DEFAULT);
        let reversed = value.get("reversed").and_then(Value::as_bool) == Some(true);
        Self::default().with_sort(sort, reversed).with_unit(
            text("unit")
                .and_then(Unit::from_id)
                .unwrap_or(Unit::DEFAULT),
        )
    }
}

impl EthosMarketsSettings {
    /// The column the rows are ordered by.
    pub fn sort(&self) -> Column {
        self.sort.unwrap_or(Column::DEFAULT)
    }

    /// Whether the rows run largest (or last, for a name) first.
    pub fn descending(&self) -> bool {
        self.sort().descends() != self.reversed
    }

    #[must_use]
    fn with_sort(mut self, column: Column, reversed: bool) -> Self {
        self.sort = (column != Column::DEFAULT).then_some(column);
        self.reversed = reversed;
        self
    }

    /// These settings after a press on `column`'s title: ordered by it,
    /// the other way round when they already were. A column the rows
    /// cannot be ordered by changes nothing.
    #[must_use]
    pub fn sorted_by(self, column: Column) -> Self {
        if !column.sorts() {
            return self;
        }
        let reversed = self.sort() == column && !self.reversed;
        self.with_sort(column, reversed)
    }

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
