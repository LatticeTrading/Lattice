//! The Running TWAPs' settings, saved in its tab's record:
//!
//! - `minNotional`: the least a whole order is worth, in US dollars (one of
//!   [`Least`]'s; 100,000 while left out);
//! - `side`: `"buy"` or `"sell"`; both while left out;
//! - `linkColor`: the link color its markets are sent to ([`WidgetLink`]).
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is its default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::Side,
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{self, Choice, Offer, save},
};

/// The least an order is worth, until told otherwise.
const DEFAULT_LEAST: Least = Least::HundredThousand;

/// The least a whole order is worth, as the panel offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Least {
    Nothing,
    TenThousand,
    FiftyThousand,
    HundredThousand,
    HalfMillion,
    Million,
    FiveMillion,
}

impl Least {
    /// In US dollars.
    pub fn dollars(self) -> u32 {
        match self {
            Self::Nothing => 0,
            Self::TenThousand => 10_000,
            Self::FiftyThousand => 50_000,
            Self::HundredThousand => 100_000,
            Self::HalfMillion => 500_000,
            Self::Million => 1_000_000,
            Self::FiveMillion => 5_000_000,
        }
    }

    /// The largest offered that is no more than a saved figure; the default
    /// for what is no such figure.
    fn read(saved: Option<&Value>) -> Self {
        let Some(asked) = saved.and_then(Value::as_f64).filter(|asked| *asked >= 0.0) else {
            return DEFAULT_LEAST;
        };
        let offered = Self::ALL.iter().rev().copied();
        offered
            .into_iter()
            .find(|least| f64::from(least.dollars()) <= asked)
            .unwrap_or(DEFAULT_LEAST)
    }
}

impl Choice for Least {
    const ALL: &'static [Self] = &[
        Self::Nothing,
        Self::TenThousand,
        Self::FiftyThousand,
        Self::HundredThousand,
        Self::HalfMillion,
        Self::Million,
        Self::FiveMillion,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Nothing => "0",
            Self::TenThousand => "10000",
            Self::FiftyThousand => "50000",
            Self::HundredThousand => "100000",
            Self::HalfMillion => "500000",
            Self::Million => "1000000",
            Self::FiveMillion => "5000000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Nothing => "Any",
            Self::TenThousand => "10K",
            Self::FiftyThousand => "50K",
            Self::HundredThousand => "100K",
            Self::HalfMillion => "500K",
            Self::Million => "1M",
            Self::FiveMillion => "5M",
        }
    }
}

/// Which orders show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sides {
    #[default]
    Both,
    Buys,
    Sells,
}

impl Sides {
    pub fn takes(self, side: Side) -> bool {
        match self {
            Self::Both => true,
            Self::Buys => side == Side::Buy,
            Self::Sells => side == Side::Sell,
        }
    }
}

impl Choice for Sides {
    const ALL: &'static [Self] = &[Self::Both, Self::Buys, Self::Sells];

    fn id(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Buys => "buy",
            Self::Sells => "sell",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Both => "Both",
            Self::Buys => "Buys",
            Self::Sells => "Sells",
        }
    }
}

/// One Running TWAPs' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct RunningTwapsSettings {
    /// `None` is 100,000.
    #[serde(
        rename = "minNotional",
        skip_serializing_if = "Option::is_none",
        serialize_with = "in_dollars"
    )]
    least: Option<Least>,
    /// `None` is both.
    #[serde(
        rename = "side",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    sides: Option<Sides>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

fn in_dollars<S: Serializer>(least: &Option<Least>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(least.unwrap_or(DEFAULT_LEAST).dollars())
}

impl From<Value> for RunningTwapsSettings {
    fn from(value: Value) -> Self {
        let settings = Self::default()
            .with_least(Least::read(value.get("minNotional")))
            .with_sides(choice::read(&value, "side", Sides::default()));
        match value {
            Value::Object(members) => settings.with_link(WidgetLink::read(&members).color),
            _ => settings,
        }
    }
}

/// The settings' choices as the panel picks them.
pub(super) const LEAST: Offer<RunningTwapsSettings, Least> = Offer {
    name: "Worth at least",
    choices: Least::ALL,
    read: RunningTwapsSettings::least,
    write: RunningTwapsSettings::with_least,
};
pub(super) const SIDE: Offer<RunningTwapsSettings, Sides> = Offer {
    name: "Side",
    choices: Sides::ALL,
    read: RunningTwapsSettings::sides,
    write: RunningTwapsSettings::with_sides,
};

impl RunningTwapsSettings {
    /// The least a whole order is worth.
    pub fn least(&self) -> Least {
        self.least.unwrap_or(DEFAULT_LEAST)
    }

    #[must_use]
    pub fn with_least(mut self, least: Least) -> Self {
        self.least = choice::kept(least, DEFAULT_LEAST);
        self
    }

    /// Which orders show.
    pub fn sides(&self) -> Sides {
        self.sides.unwrap_or_default()
    }

    #[must_use]
    pub fn with_sides(mut self, sides: Sides) -> Self {
        self.sides = choice::kept(sides, Sides::default());
        self
    }

    /// The link color its markets are sent to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    #[must_use]
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}
