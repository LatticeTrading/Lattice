//! The Ethos Score's settings, saved in its tab's record:
//!
//! - `user`: the Ethos userkey of the person charted (`profileId:8`,
//!   `service:x.com:295218901`, `x:handle`, an address); Ethos's own
//!   profile while left out;
//! - `linkColor`: the link color whose markets it takes; none while left
//!   out, unlike other widgets', so a tab saved before it had one keeps its
//!   person;
//! - `token`: the market its color was sent last, whose coin's account is
//!   charted; left out for a person picked by hand. With it, `user` is the
//!   account of the coin's that was picked, and left out for the first one
//!   of `role`;
//! - `role`: which of a coin's accounts is charted (`"founder"`; the
//!   project's while left out);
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

use crate::{
    data::ferris::{
        MarketSelection,
        ethos::{Role, Span, normalized},
    },
    link::LinkColor,
    widgets::common::{
        choice::{self, Choice, Offer, save},
        plot::Style,
    },
};

/// The person charted until another is picked: Ethos's own profile.
pub(super) const DEFAULT_USER: &str = "profileId:1";
/// The stretch plotted until told otherwise.
const DEFAULT_SPAN: Span = Span::Year;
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

impl Choice for Role {
    const ALL: &'static [Self] = &Role::ALL;

    fn id(self) -> &'static str {
        Role::id(self)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Founder => "Founder",
        }
    }
}

/// `userkey` when it can name somebody: not empty, nor longer than any is.
fn named(userkey: &str) -> Option<String> {
    let userkey = normalized(userkey);
    (!userkey.is_empty() && userkey.chars().count() <= MAX_USERKEY).then_some(userkey)
}

fn color<S: Serializer>(link: &Option<LinkColor>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(link.map_or("", LinkColor::id))
}

/// One Ethos Score's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct EthosScoreSettings {
    /// `None` is [`DEFAULT_USER`], or with a [`Self::token`] the first
    /// account of its [`Self::role`].
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    /// The market its color was sent, boxed as the Market Data's is.
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<Box<MarketSelection>>,
    /// `None` is the project.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    role: Option<Role>,
    /// `None` is no color.
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "Option::is_none",
        serialize_with = "color"
    )]
    link: Option<LinkColor>,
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
        let token = value.get("token").and_then(MarketSelection::from_value);
        let settings = match token {
            Some(token) => Self {
                user: text("user").and_then(named),
                token: Some(Box::new(token)),
                ..Self::default()
            },
            None => Self::default().with_user(text("user").unwrap_or(DEFAULT_USER)),
        };
        settings
            .with_role(choice::read(&value, "role", Role::default()))
            .with_link(text("linkColor").and_then(LinkColor::from_id))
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
    /// The userkey of the person charted; `None` for the first account of
    /// [`Self::role`] that [`Self::token`]'s coin has.
    pub fn user(&self) -> Option<&str> {
        let default = self.token.is_none().then_some(DEFAULT_USER);
        self.user.as_deref().or(default)
    }

    /// The market whose coin's account is charted, if one is.
    pub fn token(&self) -> Option<&MarketSelection> {
        self.token.as_deref()
    }

    /// Which of a coin's accounts is charted.
    pub fn role(&self) -> Role {
        self.role.unwrap_or_default()
    }

    #[must_use]
    fn with_role(mut self, role: Role) -> Self {
        self.role = choice::kept(role, Role::default());
        self
    }

    /// These settings charting another of the coin's accounts: the person
    /// `userkey` names, whose `role` the coins to come are charted by too.
    #[must_use]
    pub fn with_account(mut self, userkey: &str, role: Role) -> Self {
        self.user = named(userkey);
        self.with_role(role)
    }

    /// The link color whose markets it takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link = color;
        self
    }

    /// These settings charting the coin of `market`, which their link color
    /// was sent: its first account of the role they have.
    pub fn with_linked_market(mut self, market: MarketSelection) -> Self {
        self.user = None;
        self.token = Some(Box::new(market));
        self
    }

    /// These settings charting the person `userkey` names, whatever coin
    /// they charted; one that names nobody (empty, or longer than any
    /// userkey) is the default person.
    #[must_use]
    pub fn with_user(mut self, userkey: &str) -> Self {
        self.token = None;
        self.user = named(userkey).filter(|userkey| userkey != DEFAULT_USER);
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

    /// How the series is drawn, about what the span began at.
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
