//! The Ethos Score's settings, saved in its tab's record:
//!
//! - `user`: the Ethos userkey of the person charted (`profileId:8`,
//!   `service:x.com:295218901`, `x:handle`, an address); Ethos's own
//!   profile while left out;
//! - `span`: the stretch of their score's history plotted (`"30d"`,
//!   `"90d"`, `"all"`; a year while left out);
//! - `style`: `"area"` for the area under the line filled; the line alone
//!   while left out. Either is green above what the span began at and red
//!   below it;
//! - `showLevels`: the lines at the scores where a level begins, on while
//!   left out;
//! - `showGrid`: the plot's grid, on while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a choice it does not know is the default, a switch that is
//! not a boolean is on, a userkey that is not text is the default person.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::data::ferris::ethos::{Span, normalized};

/// The person charted until another is picked: Ethos's own profile.
pub(crate) const DEFAULT_USER: &str = "profileId:1";
/// The stretch plotted until told otherwise.
pub(crate) const DEFAULT_SPAN: Span = Span::Year;
/// The longest userkey kept: an address' runs to about fifty characters.
const MAX_USERKEY: usize = 128;

/// How the series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// A line, green above what the span began at and red below it.
    Line,
    /// That line with the area between it and where it began filled.
    Area,
}

impl Style {
    pub const ALL: [Self; 2] = [Self::Line, Self::Area];
    pub const DEFAULT: Self = Self::Line;

    pub fn id(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Area => "area",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Area => "Area",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.id() == id)
    }
}

fn save_span<S: Serializer>(span: &Option<Span>, serializer: S) -> Result<S::Ok, S::Error> {
    match span {
        Some(span) => serializer.serialize_str(span.id()),
        None => serializer.serialize_none(),
    }
}

fn save_style<S: Serializer>(style: &Option<Style>, serializer: S) -> Result<S::Ok, S::Error> {
    match style {
        Some(style) => serializer.serialize_str(style.id()),
        None => serializer.serialize_none(),
    }
}

/// One Ethos Score's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosScoreSettings {
    /// `None` is [`DEFAULT_USER`].
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_span")]
    span: Option<Span>,
    /// `None` is a line.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save_style")]
    style: Option<Style>,
    /// `Some(false)` hides the levels' lines; `None` shows them.
    #[serde(rename = "showLevels", skip_serializing_if = "Option::is_none")]
    show_levels: Option<bool>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl From<Value> for EthosScoreSettings {
    fn from(value: Value) -> Self {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        let switch = |name: &str| value.get(name).and_then(Value::as_bool).unwrap_or(true);
        Self::default()
            .with_user(text("user").unwrap_or(DEFAULT_USER))
            .with_span(text("span").and_then(Span::from_id).unwrap_or(DEFAULT_SPAN))
            .with_style(
                text("style")
                    .and_then(Style::from_id)
                    .unwrap_or(Style::DEFAULT),
            )
            .with_levels(switch("showLevels"))
            .with_grid(switch("showGrid"))
    }
}

impl EthosScoreSettings {
    /// The userkey of the person charted.
    pub fn user(&self) -> &str {
        self.user.as_deref().unwrap_or(DEFAULT_USER)
    }

    /// These settings charting the person `userkey` names; one that names
    /// nobody (empty, or longer than any userkey) is the default person.
    #[must_use]
    pub fn with_user(mut self, userkey: &str) -> Self {
        let userkey = normalized(userkey);
        let named = !userkey.is_empty() && userkey.chars().count() <= MAX_USERKEY;
        self.user = (named && userkey != DEFAULT_USER).then_some(userkey);
        self
    }

    /// The stretch of history plotted.
    pub fn span(&self) -> Span {
        self.span.unwrap_or(DEFAULT_SPAN)
    }

    #[must_use]
    pub fn with_span(mut self, span: Span) -> Self {
        self.span = (span != DEFAULT_SPAN).then_some(span);
        self
    }

    /// How the series is drawn.
    pub fn style(&self) -> Style {
        self.style.unwrap_or(Style::DEFAULT)
    }

    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = (style != Style::DEFAULT).then_some(style);
        self
    }

    /// Whether the plot marks the scores where a level begins.
    pub fn levels(&self) -> bool {
        self.show_levels.unwrap_or(true)
    }

    #[must_use]
    pub fn with_levels(mut self, shown: bool) -> Self {
        self.show_levels = (!shown).then_some(false);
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
