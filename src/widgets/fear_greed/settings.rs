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

use serde::{Serialize, Serializer};
use serde_json::Value;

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
    /// Every choice, in the order the controls list them.
    pub const ALL: [Self; 3] = [Self::Both, Self::Gauge, Self::Chart];
    pub const DEFAULT: Self = Self::Both;

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Gauge => "gauge",
            Self::Chart => "chart",
        }
    }

    /// What the controls call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Gauge and Chart",
            Self::Gauge => "Gauge",
            Self::Chart => "Chart",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|show| show.id() == id)
    }

    /// Whether the gauge shows.
    pub fn gauge(self) -> bool {
        self != Self::Chart
    }

    /// Whether the history shows.
    pub fn chart(self) -> bool {
        self != Self::Gauge
    }
}

/// The stretch of the index's history plotted, counted back from its
/// latest reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Range {
    Month,
    Quarter,
    Year,
    All,
}

impl Range {
    /// Every range, in the order the controls list them.
    pub const ALL: [Self; 4] = [Self::Month, Self::Quarter, Self::Year, Self::All];
    /// The one plotted until told otherwise.
    pub const DEFAULT: Self = Self::Year;

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Month => "30d",
            Self::Quarter => "90d",
            Self::Year => "1y",
            Self::All => "all",
        }
    }

    /// What the controls call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Month => "30D",
            Self::Quarter => "90D",
            Self::Year => "1Y",
            Self::All => "All",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|range| range.id() == id)
    }

    /// The days it reaches back; `None` for all of the history.
    pub fn days(self) -> Option<f64> {
        match self {
            Self::Month => Some(30.0),
            Self::Quarter => Some(90.0),
            Self::Year => Some(365.0),
            Self::All => None,
        }
    }
}

fn save_show<S: Serializer>(show: &Option<Show>, serializer: S) -> Result<S::Ok, S::Error> {
    match show {
        Some(show) => serializer.serialize_str(show.id()),
        None => serializer.serialize_none(),
    }
}

fn save_range<S: Serializer>(range: &Option<Range>, serializer: S) -> Result<S::Ok, S::Error> {
    match range {
        Some(range) => serializer.serialize_str(range.id()),
        None => serializer.serialize_none(),
    }
}

/// One Fear & Greed Index's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FearGreedSettings {
    /// `None` is the gauge and the history.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_show")]
    show: Option<Show>,
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_range")]
    range: Option<Range>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for FearGreedSettings {
    fn from(value: Value) -> Self {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        Self::default()
            .with_show(
                text("show")
                    .and_then(Show::from_id)
                    .unwrap_or(Show::DEFAULT),
            )
            .with_range(
                text("range")
                    .and_then(Range::from_id)
                    .unwrap_or(Range::DEFAULT),
            )
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

impl FearGreedSettings {
    /// What of the index shows.
    pub fn show(&self) -> Show {
        self.show.unwrap_or(Show::DEFAULT)
    }

    #[must_use]
    pub fn with_show(mut self, show: Show) -> Self {
        self.show = (show != Show::DEFAULT).then_some(show);
        self
    }

    /// The stretch of history plotted.
    pub fn range(&self) -> Range {
        self.range.unwrap_or(Range::DEFAULT)
    }

    #[must_use]
    pub fn with_range(mut self, range: Range) -> Self {
        self.range = (range != Range::DEFAULT).then_some(range);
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
