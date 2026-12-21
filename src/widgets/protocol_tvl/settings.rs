//! The Protocol TVL's settings, saved in its tab's record:
//!
//! - `protocol`: the DefiLlama slug of the protocol charted (`aave-v3`, or
//!   a parent's: `aave`); Hyperliquid's while left out;
//! - `range`: the stretch of its history plotted (`"30d"`, `"90d"`,
//!   `"all"`; a year while left out);
//! - `style`: `"area"` for the area under the line filled; the line alone
//!   while left out. Either is green above what the range began at and red
//!   below it;
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on, a slug that is not text is the default protocol.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::defillama::normalized,
    widgets::common::{
        choice::{self, Choice, Offer, save},
        plot::Range,
    },
};

/// The protocol charted until another is picked.
pub(crate) const DEFAULT_PROTOCOL: &str = "hyperliquid";
/// The longest slug kept: DefiLlama's run to about forty characters.
const MAX_SLUG: usize = 96;

/// How the series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// A line, green above what the range began at and red below it.
    Line,
    /// That line with the area between it and where it began filled.
    Area,
}

impl Style {
    pub const DEFAULT: Self = Self::Line;
}

impl Choice for Style {
    const ALL: &'static [Self] = &[Self::Line, Self::Area];

    fn id(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Area => "area",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Area => "Area",
        }
    }
}

/// One Protocol TVL's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ProtocolTvlSettings {
    /// `None` is [`DEFAULT_PROTOCOL`].
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    range: Option<Range>,
    /// `None` is a line.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    style: Option<Style>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for ProtocolTvlSettings {
    fn from(value: Value) -> Self {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        Self::default()
            .with_protocol(text("protocol").unwrap_or(DEFAULT_PROTOCOL))
            .with_range(choice::read(&value, "range", Range::DEFAULT))
            .with_style(choice::read(&value, "style", Style::DEFAULT))
            .with_grid(
                value
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
    }
}

/// The settings' choices as the controls pick them.
pub(super) const RANGE: Offer<ProtocolTvlSettings, Range> = Offer {
    name: "Range",
    choices: Range::ALL,
    read: ProtocolTvlSettings::range,
    write: ProtocolTvlSettings::with_range,
};
pub(super) const STYLE: Offer<ProtocolTvlSettings, Style> = Offer {
    name: "Style",
    choices: Style::ALL,
    read: ProtocolTvlSettings::style,
    write: ProtocolTvlSettings::with_style,
};

impl ProtocolTvlSettings {
    /// The DefiLlama slug of the protocol charted.
    pub fn protocol(&self) -> &str {
        self.protocol.as_deref().unwrap_or(DEFAULT_PROTOCOL)
    }

    /// These settings charting the protocol `slug` names; one that names
    /// none (empty, or longer than any slug) is the default protocol.
    #[must_use]
    pub fn with_protocol(mut self, slug: &str) -> Self {
        let slug = normalized(slug);
        let named = !slug.is_empty() && slug.chars().count() <= MAX_SLUG;
        self.protocol = (named && slug != DEFAULT_PROTOCOL).then_some(slug);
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

    /// How the series is drawn.
    pub fn style(&self) -> Style {
        self.style.unwrap_or(Style::DEFAULT)
    }

    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = choice::kept(style, Style::DEFAULT);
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
