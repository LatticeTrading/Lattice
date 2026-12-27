//! The Hyperliquid Apps' settings, saved in its tab's record:
//!
//! - `period`: the days shown (`"1d"`, `"30d"`; seven while left out);
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id
//!   (`"fees"`, `"wallets"`); by volume, most first, while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::hyperliquid_apps::{App, Days},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{self, By, Sort, TableSettings},
    },
};

/// The period shown until told otherwise.
const DEFAULT_PERIOD: Days = Days::Seven;

impl Choice for Days {
    const ALL: &'static [Self] = &Days::ALL;

    fn id(self) -> &'static str {
        match self {
            Self::One => "1d",
            Self::Seven => "7d",
            Self::Thirty => "30d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::One => "1D",
            Self::Seven => "7D",
            Self::Thirty => "30D",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Name,
    Volume,
    Share,
    Fees,
    FeeRate,
    Wallets,
    Builder,
    Change,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Name,
        Self::Volume,
        Self::Share,
        Self::Fees,
        Self::FeeRate,
        Self::Wallets,
        Self::Builder,
        Self::Change,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Volume => "volume",
            Self::Share => "share",
            Self::Fees => "fees",
            Self::FeeRate => "feeRate",
            Self::Wallets => "wallets",
            Self::Builder => "builder",
            Self::Change => "change",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "App",
            Self::Volume => "Volume",
            Self::Share => "Share",
            Self::Fees => "Fees",
            Self::FeeRate => "Avg Fee",
            Self::Wallets => "Wallets",
            Self::Builder => "HIP-3",
            Self::Change => "Change",
        }
    }
}

impl table::Column for Column {
    type Row = App;

    const DEFAULT: Self = Self::Volume;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Name => "The app its users' orders name as their builder",
            Self::Volume => "What was traded through it over the period",
            Self::Share => {
                "Its part of everything traded on Hyperliquid, both sides of a trade counted"
            }
            Self::Fees => "What it charged its users on top of Hyperliquid's own fees",
            Self::FeeRate => "What it charged, over its volume, in basis points",
            Self::Wallets => "The wallets that traded through it a day, on average",
            Self::Builder => {
                "The part of its volume on the exchanges others built on Hyperliquid (HIP-3)"
            }
            Self::Change => "How far its volume moved from as many days before",
        }
    }

    /// The name's is its narrowest. Together they fit a pane half as wide
    /// as a window of 1280.
    fn width(self) -> f32 {
        match self {
            Self::Name => 130.0,
            Self::Volume | Self::Fees => 70.0,
            Self::Share => 62.0,
            Self::Builder => 64.0,
            Self::FeeRate | Self::Wallets => 74.0,
            Self::Change => 80.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Name
    }

    fn by(self) -> Option<By<App>> {
        Some(match self {
            Self::Name => By::Text(|app| Some(Cow::Borrowed(&app.name))),
            Self::Volume => By::Figure(|app| app.volume),
            Self::Share => By::Figure(|app| app.share_percent),
            Self::Fees => By::Figure(|app| app.fees),
            Self::FeeRate => By::Figure(|app| app.fee_bps),
            Self::Wallets => By::Figure(|app| app.wallets),
            Self::Builder => By::Figure(App::builder_part),
            Self::Change => By::Figure(App::change),
        })
    }
}

/// One Hyperliquid Apps' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct HyperliquidAppsSettings {
    /// `None` is seven days.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    period: Option<Days>,
    #[serde(flatten)]
    sorting: Sort<Column>,
}

impl From<Value> for HyperliquidAppsSettings {
    fn from(value: Value) -> Self {
        Self {
            period: None,
            sorting: Sort::read(&value),
        }
        .with_period(choice::read(&value, "period", DEFAULT_PERIOD))
    }
}

/// The period as the bar's select picks it.
pub(super) const PERIOD: Offer<HyperliquidAppsSettings, Days> = Offer {
    name: "Period",
    choices: &Days::ALL,
    read: HyperliquidAppsSettings::period,
    write: HyperliquidAppsSettings::with_period,
};

impl TableSettings for HyperliquidAppsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl HyperliquidAppsSettings {
    /// The days shown.
    pub fn period(&self) -> Days {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    #[must_use]
    pub fn with_period(mut self, period: Days) -> Self {
        self.period = choice::kept(period, DEFAULT_PERIOD);
        self
    }
}
