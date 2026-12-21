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

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::ethos::{Span, normalized},
    widgets::common::choice::{self, Choice, Offer, save},
};

/// The person charted until another is picked: Ethos's own profile.
pub(crate) const DEFAULT_USER: &str = "profileId:1";
/// The stretch plotted until told otherwise.
pub(crate) const DEFAULT_SPAN: Span = Span::Year;
/// The longest userkey kept: an address' runs to about fifty characters.
const MAX_USERKEY: usize = 128;

impl Choice for Span {
    const ALL: &'static [Self] = &Span::ALL;

    fn id(self) -> &'static str {
        Span::id(self)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Month => "30D",
            Self::Quarter => "90D",
            Self::Year => "1Y",
            Self::All => "All",
        }
    }
}

/// How the series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// A line, green above what the span began at and red below it.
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

/// One Ethos Score's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosScoreSettings {
    /// `None` is [`DEFAULT_USER`].
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    span: Option<Span>,
    /// `None` is a line.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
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
            .with_span(choice::read(&value, "span", DEFAULT_SPAN))
            .with_style(choice::read(&value, "style", Style::DEFAULT))
            .with_levels(switch("showLevels"))
            .with_grid(switch("showGrid"))
    }
}

/// The settings' choices as the controls pick them.
pub(super) const SPAN: Offer<EthosScoreSettings, Span> = Offer {
    name: "Span",
    choices: &Span::ALL,
    read: EthosScoreSettings::span,
    write: EthosScoreSettings::with_span,
};
pub(super) const STYLE: Offer<EthosScoreSettings, Style> = Offer {
    name: "Style",
    choices: Style::ALL,
    read: EthosScoreSettings::style,
    write: EthosScoreSettings::with_style,
};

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
        self.span = choice::kept(span, DEFAULT_SPAN);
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
