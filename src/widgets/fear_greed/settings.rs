//! The Fear & Greed Index's settings, saved in its tab's record:
//!
//! - `show`: `"gauge"` for the gauge alone, `"chart"` for the history
//!   alone; both while left out;
//! - `range`: the stretch of the history plotted (`"30d"`, `"90d"`,
//!   `"all"`; a year while left out);
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on.

use serde::Serialize;
use serde_json::Value;

use crate::widgets::common::{
    choice::{self, Choice, Offer, save},
    plot::Range,
};

/// What of the index the widget shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Show {
    /// The gauge and the history.
    Both,
    /// The gauge alone: the latest reading and the ones it is compared to.
    Gauge,
    /// The history alone, with the latest reading over it.
    Chart,
}

impl Show {
    pub const DEFAULT: Self = Self::Both;

    /// Whether the gauge shows.
    pub fn gauge(self) -> bool {
        self != Self::Chart
    }

    /// Whether the history shows.
    pub fn chart(self) -> bool {
        self != Self::Gauge
    }
}

impl Choice for Show {
    const ALL: &'static [Self] = &[Self::Both, Self::Gauge, Self::Chart];

    fn id(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Gauge => "gauge",
            Self::Chart => "chart",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Both => "Gauge and Chart",
            Self::Gauge => "Gauge",
            Self::Chart => "Chart",
        }
    }
}

/// One Fear & Greed Index's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FearGreedSettings {
    /// `None` is the gauge and the history.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    show: Option<Show>,
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    range: Option<Range>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for FearGreedSettings {
    fn from(value: Value) -> Self {
        Self::default()
            .with_show(choice::read(&value, "show", Show::DEFAULT))
            .with_range(choice::read(&value, "range", Range::DEFAULT))
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

/// The settings' choices as the controls pick them.
pub(super) const SHOW: Offer<FearGreedSettings, Show> = Offer {
    name: "Show",
    choices: Show::ALL,
    read: FearGreedSettings::show,
    write: FearGreedSettings::with_show,
};
pub(super) const RANGE: Offer<FearGreedSettings, Range> = Offer {
    name: "Range",
    choices: Range::ALL,
    read: FearGreedSettings::range,
    write: FearGreedSettings::with_range,
};

impl FearGreedSettings {
    /// What of the index shows.
    pub fn show(&self) -> Show {
        self.show.unwrap_or(Show::DEFAULT)
    }

    #[must_use]
    pub fn with_show(mut self, show: Show) -> Self {
        self.show = choice::kept(show, Show::DEFAULT);
        self
    }

    /// The stretch of history plotted.
    pub fn range(&self) -> Range {
        self.range.unwrap_or(Range::DEFAULT)
    }

    #[must_use]
    pub fn with_range(mut self, range: Range) -> Self {
        self.range = choice::kept(range, Range::DEFAULT);
        self
    }

    /// Whether the plot draws its grid.
    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    #[must_use]
    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }
}
