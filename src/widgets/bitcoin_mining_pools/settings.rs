//! The Bitcoin Mining Pools' settings, saved in its tab's record:
//!
//! - `period`: the stretch of time the pools are ranked over (`"24h"`,
//!   `"1m"`, `"all"`; a week while left out);
//! - `sort`: the column the rows are ordered by (`"name"`, `"empty"`; the
//!   blocks found while left out);
//! - `reversed`: the column's other direction. A figure is ordered largest
//!   first until reversed, a name from A.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::bitcoin::Period,
    widgets::common::bitcoin::{save_period, saved_period},
};

/// The period ranked until told otherwise.
pub(crate) const DEFAULT_PERIOD: Period = Period::W1;

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Rank,
    Name,
    Blocks,
    Share,
    Empty,
    Health,
    FeeDelta,
}

impl Column {
    /// Every column, in the order the table shows them.
    pub const ALL: [Self; 7] = [
        Self::Rank,
        Self::Name,
        Self::Blocks,
        Self::Share,
        Self::Empty,
        Self::Health,
        Self::FeeDelta,
    ];
    /// The one the rows are ordered by until told otherwise.
    pub const DEFAULT: Self = Self::Blocks;

    /// What settings save for it, and its test ids end with.
    pub fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Blocks => "blocks",
            Self::Share => "share",
            Self::Empty => "empty",
            Self::Health => "health",
            Self::FeeDelta => "feeDelta",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|column| column.id() == id)
    }

    /// Its title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Pool",
            Self::Blocks => "Blocks",
            Self::Share => "Share",
            Self::Empty => "Empty",
            Self::Health => "Health",
            Self::FeeDelta => "Fee Delta",
        }
    }

    /// What its title says on hover.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place by blocks found over the period",
            Self::Name => "The mining pool",
            Self::Blocks => "The blocks it found over the period",
            Self::Share => {
                "Its part of every block found over the period: about its part of the \
                 network's hashrate"
            }
            Self::Empty => "Its blocks that held no transaction but the coinbase",
            Self::Health => {
                "How alike its blocks were to the ones mempool.space projected from the \
                 mempool, on average"
            }
            Self::FeeDelta => {
                "How the fees its blocks collected compare with the projected blocks', on \
                 average"
            }
        }
    }

    /// Whether its cells are figures: set against its right edge.
    pub fn numeric(self) -> bool {
        self != Self::Name
    }

    /// Whether the rows can be ordered by it (the rank is the blocks'
    /// order already).
    pub fn sorts(self) -> bool {
        self != Self::Rank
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

fn is_false(value: &bool) -> bool {
    !*value
}

/// One Bitcoin Mining Pools' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinMiningPoolsSettings {
    /// `None` is a week.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_period"
    )]
    period: Option<Period>,
    /// `None` orders by blocks found.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_column"
    )]
    sort: Option<Column>,
    /// The sorted column's other direction.
    #[serde(skip_serializing_if = "is_false")]
    reversed: bool,
}

impl From<Value> for BitcoinMiningPoolsSettings {
    fn from(value: Value) -> Self {
        let sort = value
            .get("sort")
            .and_then(Value::as_str)
            .and_then(Column::from_id)
            .filter(|column| column.sorts())
            .unwrap_or(Column::DEFAULT);
        let reversed = value.get("reversed").and_then(Value::as_bool) == Some(true);
        Self::default()
            .with_period(saved_period(&value, &Period::POOLS).unwrap_or(DEFAULT_PERIOD))
            .with_sort(sort, reversed)
    }
}

impl BitcoinMiningPoolsSettings {
    /// The stretch of time the pools are ranked over.
    pub fn period(&self) -> Period {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    /// These settings ranking over `period`; one the ranking does not take
    /// is the default.
    #[must_use]
    pub fn with_period(mut self, period: Period) -> Self {
        let offered = Period::POOLS.contains(&period);
        self.period = (offered && period != DEFAULT_PERIOD).then_some(period);
        self
    }

    /// The column the rows are ordered by.
    pub fn sort(&self) -> Column {
        self.sort.unwrap_or(Column::DEFAULT)
    }

    /// Whether the rows run largest first (a name: from Z).
    pub fn descending(&self) -> bool {
        self.sort().descends() != self.reversed
    }

    /// These settings ordered by `column`, the other way round when
    /// `reversed`.
    #[must_use]
    fn with_sort(mut self, column: Column, reversed: bool) -> Self {
        self.sort = (column != Column::DEFAULT).then_some(column);
        self.reversed = reversed;
        self
    }

    /// What a press on `column`'s title makes of these settings: ordered
    /// by it, and the other way round when they already were.
    #[must_use]
    pub fn sorted_by(self, column: Column) -> Self {
        if !column.sorts() {
            return self;
        }
        let reversed = self.sort() == column && !self.reversed;
        self.with_sort(column, reversed)
    }
}
