//! The Volatility Board's settings, saved in its tab's record:
//!
//! - `venue` and `underlying`: the chain ([`OptionsPick`]); Deribit's BTC
//!   while left out;
//! - `view`: `smile` or `history`; the term structure while left out;
//! - `measure`: what the term structure plots, `rr` or `bf`; the volatility
//!   at the money while left out;
//! - `smileExpiries`: the expiries of the smile, in Unix milliseconds, up to
//!   [`MOST`]; the first three at least a week away while left out;
//! - `smileAxis`: `delta`; the strike while left out;
//! - `range`: how far back the history goes ([`Range`]); a year while left
//!   out;
//! - `linkColor`: the link color whose picks it takes; blue while left out,
//!   `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::MarketSelection,
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        options::OptionsPick,
        plot::Range,
    },
};

/// The most expiries a smile draws.
pub(super) const MOST: usize = 6;

/// What the widget shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shows {
    #[default]
    Term,
    Smile,
    History,
}

impl Choice for Shows {
    const ALL: &'static [Self] = &[Self::Term, Self::Smile, Self::History];

    fn id(self) -> &'static str {
        match self {
            Self::Term => "term",
            Self::Smile => "smile",
            Self::History => "history",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Term => "Term structure",
            Self::Smile => "Smile",
            Self::History => "History",
        }
    }
}

/// What the term structure plots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Measure {
    #[default]
    Atm,
    RiskReversal,
    Butterfly,
}

impl Choice for Measure {
    const ALL: &'static [Self] = &[Self::Atm, Self::RiskReversal, Self::Butterfly];

    fn id(self) -> &'static str {
        match self {
            Self::Atm => "atm",
            Self::RiskReversal => "rr",
            Self::Butterfly => "bf",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Atm => "ATM volatility",
            Self::RiskReversal => "25Δ risk reversal",
            Self::Butterfly => "25Δ butterfly",
        }
    }
}

/// What is across the smile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Across {
    #[default]
    Strike,
    Delta,
}

impl Choice for Across {
    const ALL: &'static [Self] = &[Self::Strike, Self::Delta];

    fn id(self) -> &'static str {
        match self {
            Self::Strike => "strike",
            Self::Delta => "delta",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Strike => "Strike",
            Self::Delta => "Delta",
        }
    }
}

/// One Volatility Board's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BoardSettings {
    #[serde(flatten)]
    pick: OptionsPick,
    /// `None` is the term structure.
    #[serde(
        rename = "view",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    shows: Option<Shows>,
    /// `None` is the volatility at the money.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    measure: Option<Measure>,
    /// In order, each once; `None` is the first ones a week away.
    #[serde(rename = "smileExpiries", skip_serializing_if = "Option::is_none")]
    expiries: Option<Vec<u64>>,
    /// `None` is the strike.
    #[serde(
        rename = "smileAxis",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    across: Option<Across>,
    /// `None` is [`Range::DEFAULT`].
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    range: Option<Range>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for BoardSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        let expiries = members.get("smileExpiries").and_then(Value::as_array);
        let expiries = expiries.map(|all| all.iter().filter_map(Value::as_u64).collect());
        Self {
            pick: OptionsPick::read(members),
            link: WidgetLink::read(members),
            ..Self::default()
        }
        .with_shows(choice::read(&value, "view", Shows::default()))
        .with_measure(choice::read(&value, "measure", Measure::default()))
        .with_across(choice::read(&value, "smileAxis", Across::default()))
        .with_range(choice::read(&value, "range", Range::DEFAULT))
        .with_expiries(expiries)
    }
}

/// The settings' choices as the badges over the plots pick them.
pub(super) const MEASURE: Offer<BoardSettings, Measure> = Offer {
    name: "Plotted",
    choices: Measure::ALL,
    read: BoardSettings::measure,
    write: BoardSettings::with_measure,
};
pub(super) const ACROSS: Offer<BoardSettings, Across> = Offer {
    name: "Across",
    choices: Across::ALL,
    read: BoardSettings::across,
    write: BoardSettings::with_across,
};
pub(super) const RANGE: Offer<BoardSettings, Range> = Offer {
    name: "Range",
    choices: Range::ALL,
    read: BoardSettings::range,
    write: BoardSettings::with_range,
};

impl BoardSettings {
    /// Which chain shows.
    pub fn pick(&self) -> &OptionsPick {
        &self.pick
    }

    #[must_use]
    pub fn with_pick(mut self, pick: OptionsPick) -> Self {
        self.pick = pick;
        self
    }

    pub fn shows(&self) -> Shows {
        self.shows.unwrap_or_default()
    }

    #[must_use]
    pub fn with_shows(mut self, shows: Shows) -> Self {
        self.shows = choice::kept(shows, Shows::default());
        self
    }

    pub fn measure(&self) -> Measure {
        self.measure.unwrap_or_default()
    }

    #[must_use]
    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = choice::kept(measure, Measure::default());
        self
    }

    /// The smile's expiries, in Unix milliseconds; none while they are not
    /// picked.
    pub fn expiries(&self) -> Option<&[u64]> {
        self.expiries.as_deref()
    }

    /// These settings with a smile of `expiries`: the first [`MOST`] of them,
    /// or those not picked for none at all.
    #[must_use]
    pub fn with_expiries(mut self, expiries: Option<Vec<u64>>) -> Self {
        self.expiries = expiries
            .map(|mut all| {
                all.sort_unstable();
                all.dedup();
                all.truncate(MOST);
                all
            })
            .filter(|all| !all.is_empty());
        self
    }

    pub fn across(&self) -> Across {
        self.across.unwrap_or_default()
    }

    #[must_use]
    pub fn with_across(mut self, across: Across) -> Self {
        self.across = choice::kept(across, Across::default());
        self
    }

    pub fn range(&self) -> Range {
        self.range.unwrap_or(Range::DEFAULT)
    }

    #[must_use]
    pub fn with_range(mut self, range: Range) -> Self {
        self.range = choice::kept(range, Range::DEFAULT);
        self
    }

    /// The link color whose picks it takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings of the coin of `market`, which their link color was
    /// sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let pick = self.pick.with_market(&market);
        self.with_pick(pick)
    }
}
