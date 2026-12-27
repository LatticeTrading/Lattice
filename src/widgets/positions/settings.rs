//! The Positions' settings, saved in its tab's record:
//!
//! - `account` or `accounts`: the accounts it watches (what every widget
//!   that shows accounts saves: [`Watched`]);
//! - `price`: the price its positions are valued at between two reports of
//!   their account ([`PriceKind`]): `mark` for the exchange's mark; left
//!   out for the live price, the fastest the exchange streams;
//! - `notify`: what the accounts do that is told through the app's
//!   notifications ([`Notify`]): `openClose` or `every`; left out for
//!   nothing;
//! - `notifyMin`: what a change is worth at least to be told, in dollars;
//! - `linkColor`: the link color its markets are sent to.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a price that names neither is the live one, and
//! a `notifyMin` that is no number, or below zero, its default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::prices::PriceKind,
    link::{LinkColor, WidgetLink},
    widgets::common::accounts::{AccountSettings, Watched},
};

/// What a change is worth at least to be told until told otherwise, in
/// dollars.
const DEFAULT_LEAST: u64 = 100_000;
/// What the settings panel offers for it.
pub(super) const LEASTS: [u64; 9] = [
    0, 10_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000, 10_000_000,
];

/// What a followed account does that is told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Notify {
    #[default]
    Off,
    /// A position opened, closed, or turned round.
    OpenAndClose,
    /// And one added to or reduced.
    EveryChange,
}

impl Notify {
    pub const ALL: [Self; 3] = [Self::Off, Self::OpenAndClose, Self::EveryChange];

    /// What settings call it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::OpenAndClose => "openClose",
            Self::EveryChange => "every",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::OpenAndClose => "Open and close",
            Self::EveryChange => "Every change",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|notify| notify.id() == id)
    }
}

/// One Positions widget's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct PositionsSettings {
    /// The accounts whose positions show.
    #[serde(flatten)]
    watched: Watched,
    /// The price they are valued at since their report.
    #[serde(skip_serializing_if = "is_live", serialize_with = "by_id")]
    price: PriceKind,
    /// What the accounts do that is told.
    #[serde(skip_serializing_if = "is_off", serialize_with = "notify_by_id")]
    notify: Notify,
    /// What it is worth at least, in dollars; `None` is the default.
    #[serde(rename = "notifyMin", skip_serializing_if = "Option::is_none")]
    least: Option<u64>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

fn is_off(notify: &Notify) -> bool {
    *notify == Notify::Off
}

fn notify_by_id<S: Serializer>(notify: &Notify, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(notify.id())
}

fn is_live(price: &PriceKind) -> bool {
    *price == PriceKind::Live
}

fn by_id<S: Serializer>(price: &PriceKind, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(price.id())
}

impl From<Value> for PositionsSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        let price = members
            .get("price")
            .and_then(Value::as_str)
            .and_then(PriceKind::from_id);
        // `as` saturates.
        let least = members
            .get("notifyMin")
            .and_then(Value::as_f64)
            .filter(|least| *least >= 0.0)
            .map(|least| least.round() as u64);
        Self {
            watched: Watched::read(&members),
            price: price.unwrap_or_default(),
            notify: members
                .get("notify")
                .and_then(Value::as_str)
                .and_then(Notify::from_id)
                .unwrap_or_default(),
            least: None,
            link: WidgetLink::read(&members),
        }
        .with_least(least.unwrap_or(DEFAULT_LEAST))
    }
}

impl PositionsSettings {
    /// The price the positions are valued at since their report.
    pub fn price(&self) -> PriceKind {
        self.price
    }

    /// What the accounts do that is told through the app's notifications.
    pub fn notify(&self) -> Notify {
        self.notify
    }

    /// These settings telling `notify`.
    #[must_use]
    pub fn with_notify(mut self, notify: Notify) -> Self {
        self.notify = notify;
        self
    }

    /// What a change is worth at least to be told, in dollars.
    pub fn least(&self) -> u64 {
        self.least.unwrap_or(DEFAULT_LEAST)
    }

    /// These settings telling what is worth `least` dollars or more.
    #[must_use]
    pub fn with_least(mut self, least: u64) -> Self {
        self.least = (least != DEFAULT_LEAST).then_some(least);
        self
    }

    /// These settings with the positions valued at `price`.
    #[must_use]
    pub fn with_price(mut self, price: PriceKind) -> Self {
        self.price = price;
        self
    }

    /// The link color its markets are sent to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}

impl AccountSettings for PositionsSettings {
    const TEST_ID: &'static str = "positions";

    fn watched(&self) -> &Watched {
        &self.watched
    }

    fn with_watched(mut self, watched: Watched) -> Self {
        self.watched = watched;
        self
    }
}
