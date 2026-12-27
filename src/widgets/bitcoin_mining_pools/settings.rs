//! The Bitcoin Mining Pools' settings, saved in its tab's record:
//!
//! - `period`: the stretch of time the pools are ranked over (`"24h"`,
//!   `"1m"`, `"all"`; a week while left out);
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id
//!   (`"name"`, `"empty"`); by the blocks found, most first, while left
//!   out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use super::session::PoolRow;
use crate::{
    data::ferris::bitcoin::Period,
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{self, By, Sort, TableSettings},
    },
};

/// The period ranked until told otherwise.
const DEFAULT_PERIOD: Period = Period::W1;

/// A column of the table. The rank is the blocks' order already, so the
/// rows are not ordered by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Rank,
    Name,
    Blocks,
    Share,
    ShareChange,
    Empty,
    Health,
    FeeDelta,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Blocks,
        Self::Share,
        Self::ShareChange,
        Self::Empty,
        Self::Health,
        Self::FeeDelta,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Blocks => "blocks",
            Self::Share => "share",
            Self::ShareChange => "shareChange",
            Self::Empty => "empty",
            Self::Health => "health",
            Self::FeeDelta => "feeDelta",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Pool",
            Self::Blocks => "Blocks",
            Self::Share => "Share",
            Self::ShareChange => "3M Change",
            Self::Empty => "Empty",
            Self::Health => "Health",
            Self::FeeDelta => "Fee Delta",
        }
    }
}

impl table::Column for Column {
    type Row = PoolRow;

    const DEFAULT: Self = Self::Blocks;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place by blocks found over the period",
            Self::Name => "The mining pool",
            Self::Blocks => "The blocks it found over the period",
            Self::Share => {
                "Its part of every block found over the period: about its part of the \
                 network's hashrate"
            }
            Self::ShareChange => {
                "How far its share of the network's hashrate moved over three months, in points: \
                 the latest week's less the first week's, whatever the period ranked. A dash: \
                 mempool.space has no share of it for one of the two weeks"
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

    /// The name's is its narrowest. Together they fit a pane half as wide
    /// as a window of 1280.
    fn width(self) -> f32 {
        match self {
            Self::Rank => 40.0,
            Self::Name => 144.0,
            Self::Blocks | Self::Health => 68.0,
            Self::Share => 72.0,
            Self::Empty => 64.0,
            Self::ShareChange | Self::FeeDelta => 84.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Name
    }

    fn by(self) -> Option<By<PoolRow>> {
        Some(match self {
            Self::Rank => return None,
            Self::Name => By::Text(|row| Some(Cow::Borrowed(&row.pool.name))),
            Self::Blocks => By::Figure(|row| row.pool.block_count),
            Self::Share => By::Figure(|row| row.pool.share),
            Self::ShareChange => By::Figure(|row| row.share_change),
            Self::Empty => By::Figure(|row| row.pool.empty_blocks),
            Self::Health => By::Figure(|row| row.pool.avg_match_rate),
            Self::FeeDelta => By::Figure(|row| row.pool.avg_fee_delta),
        })
    }
}

/// One Bitcoin Mining Pools' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BitcoinMiningPoolsSettings {
    /// `None` is a week.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    period: Option<Period>,
    #[serde(flatten)]
    sorting: Sort<Column>,
}

impl From<Value> for BitcoinMiningPoolsSettings {
    fn from(value: Value) -> Self {
        Self {
            period: None,
            sorting: Sort::read(&value),
        }
        .with_period(choice::read(&value, "period", DEFAULT_PERIOD))
    }
}

/// The period as the bar's select picks it: of the periods, the ones the
/// pool ranking takes.
pub(super) const PERIOD: Offer<BitcoinMiningPoolsSettings, Period> = Offer {
    name: "Period",
    choices: &Period::POOLS,
    read: BitcoinMiningPoolsSettings::period,
    write: BitcoinMiningPoolsSettings::with_period,
};

impl TableSettings for BitcoinMiningPoolsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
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
        self.period =
            choice::kept(period, DEFAULT_PERIOD).filter(|period| PERIOD.choices.contains(period));
        self
    }
}
