//! The Price Alerts' settings, saved in its tab's record: the alerts
//! themselves (`alerts`), each a market, what it waits for and whether it
//! is paused:
//!
//! ```json
//! { "id": 3, "market": { .. }, "when": "rise", "value": "5", "window": "1h", "paused": true }
//! ```
//!
//! - `when` is the kind of condition ([`Kind::id`]) and `value` its level
//!   as it was typed (a price, or a percentage), kept as text so that it
//!   shows as written; `window` is a move's window ([`Span::id`]), left out
//!   of the others; `paused` is left out while the alert runs.
//! - The list is left out while it is empty, so a widget nobody set an
//!   alert in saves nothing.
//! - Reading is lenient per alert: one with no market, an unknown kind, a
//!   level that is no number (or not above zero, for a price or a move), a
//!   funding condition on a market that is no perpetual, or an id another
//!   has already, is dropped; a move with no window or an unknown one waits
//!   over the default one. What is no list at all is no alerts.
//!
//! Whether an alert has fired is not saved: it is the session's to know
//! ([`super::trigger`]), and every alert starts over with the app.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::data::ferris::{MarketSelection, MarketType};

/// The most alerts one widget keeps.
pub(super) const MOST: usize = 50;

/// What an alert waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The price at a level or over it.
    Above,
    /// The price at a level or under it.
    Below,
    /// The price so many percent over its lowest of a window.
    Rise,
    /// The price so many percent under its highest of a window.
    Fall,
    /// The funding rate at a level or over it.
    FundingAbove,
    /// The funding rate at a level or under it.
    FundingBelow,
}

impl Kind {
    /// Every kind, in the order the form offers them.
    pub const ALL: [Self; 6] = [
        Self::Above,
        Self::Below,
        Self::Rise,
        Self::Fall,
        Self::FundingAbove,
        Self::FundingBelow,
    ];

    /// What it is saved as.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
            Self::Rise => "rise",
            Self::Fall => "fall",
            Self::FundingAbove => "funding-above",
            Self::FundingBelow => "funding-below",
        }
    }

    /// What the form calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Above => "Price above",
            Self::Below => "Price below",
            Self::Rise => "Rises by",
            Self::Fall => "Falls by",
            Self::FundingAbove => "Funding above",
            Self::FundingBelow => "Funding below",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// Whether it measures a move over a window.
    pub const fn is_move(self) -> bool {
        matches!(self, Self::Rise | Self::Fall)
    }

    /// Whether it reads the funding rate, which only a perpetual has.
    pub const fn is_funding(self) -> bool {
        matches!(self, Self::FundingAbove | Self::FundingBelow)
    }

    /// Whether it waits for its figure to go up to its level (or down to
    /// it).
    pub const fn is_upward(self) -> bool {
        matches!(self, Self::Above | Self::Rise | Self::FundingAbove)
    }
}

impl Serialize for Kind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

/// The window a move is measured over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Span {
    FiveMinutes,
    FifteenMinutes,
    #[default]
    Hour,
    FourHours,
    Day,
}

impl Span {
    /// Every window, shortest first.
    pub const ALL: [Self; 5] = [
        Self::FiveMinutes,
        Self::FifteenMinutes,
        Self::Hour,
        Self::FourHours,
        Self::Day,
    ];

    /// What it is saved as, and how it reads.
    pub const fn id(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::FifteenMinutes => "15m",
            Self::Hour => "1h",
            Self::FourHours => "4h",
            Self::Day => "24h",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|span| span.id() == id)
    }

    /// How long it is, in milliseconds.
    pub const fn ms(self) -> f64 {
        const MINUTE: f64 = 60_000.0;
        match self {
            Self::FiveMinutes => 5.0 * MINUTE,
            Self::FifteenMinutes => 15.0 * MINUTE,
            Self::Hour => 60.0 * MINUTE,
            Self::FourHours => 240.0 * MINUTE,
            Self::Day => 1_440.0 * MINUTE,
        }
    }
}

impl Serialize for Span {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

/// Why an alert cannot be kept as it was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    NoMarket,
    NoNumber,
    NotPositive,
    NoFunding,
    Full,
}

impl Refused {
    /// What the form says of it.
    pub const fn message(self) -> &'static str {
        match self {
            Self::NoMarket => "Select a market first.",
            Self::NoNumber => "Enter the level as a plain number, like 62000 or 0.5.",
            Self::NotPositive => "Enter a level above zero.",
            Self::NoFunding => "Only a perpetual has a funding rate.",
            Self::Full => "This widget holds 50 alerts at most. Delete one first.",
        }
    }
}

/// What was typed as a number: a plain decimal, with a sign if any.
fn number(typed: &str) -> Option<f64> {
    let digits = typed.strip_prefix('-').unwrap_or(typed);
    let plain = digits.bytes().any(|digit| digit.is_ascii_digit())
        && digits
            .bytes()
            .all(|digit| digit.is_ascii_digit() || digit == b'.')
        && digits.bytes().filter(|digit| *digit == b'.').count() <= 1;
    plain
        .then(|| typed.parse::<f64>().ok())
        .flatten()
        .filter(|number| number.is_finite())
}

/// A typed number with its thousands apart: `62000.5` as `62,000.5`.
fn grouped(typed: &str) -> String {
    let (sign, digits) = match typed.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", typed),
    };
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (digits, None),
    };
    let mut out = String::from(sign);
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// What an alert waits for: its kind, its level, and for a move its
/// window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Condition {
    #[serde(rename = "when")]
    kind: Kind,
    /// The level as it was typed: a price, or a percentage.
    value: String,
    /// A move's window; none for the other kinds.
    #[serde(rename = "window", skip_serializing_if = "Option::is_none")]
    span: Option<Span>,
}

impl Condition {
    /// The condition of `kind` at the level `typed`, over `span` when it
    /// is a move. A price and a move are above zero; a funding rate may be
    /// under it.
    pub fn new(kind: Kind, typed: &str, span: Span) -> Result<Self, Refused> {
        let typed = typed.trim();
        let typed = typed.strip_prefix('+').unwrap_or(typed);
        let level = number(typed).ok_or(Refused::NoNumber)?;
        if !kind.is_funding() && level <= 0.0 {
            return Err(Refused::NotPositive);
        }
        Ok(Self {
            kind,
            value: typed.to_owned(),
            span: kind.is_move().then_some(span),
        })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Its level as it was typed.
    pub fn typed(&self) -> &str {
        &self.value
    }

    /// Its level: a price, or a percentage.
    pub fn level(&self) -> f64 {
        number(&self.value).unwrap_or_default()
    }

    /// Its window, when it is a move.
    pub fn span(&self) -> Option<Span> {
        self.span
    }

    /// How a line of the list writes it: `≥ 62,000`, `↓ 5% / 1h`,
    /// `Fund ≤ -0.01%`.
    pub fn short(&self) -> String {
        let span = self.span.unwrap_or_default().id();
        match self.kind {
            Kind::Above => format!("≥ {}", grouped(&self.value)),
            Kind::Below => format!("≤ {}", grouped(&self.value)),
            Kind::Rise => format!("↑ {}% / {span}", self.value),
            Kind::Fall => format!("↓ {}% / {span}", self.value),
            Kind::FundingAbove => format!("Fund ≥ {}%", self.value),
            Kind::FundingBelow => format!("Fund ≤ {}%", self.value),
        }
    }

    /// How it is said after its market's name: `above 62,000`,
    /// `down 5% in 1h`, `funding below -0.01%`.
    pub fn said(&self) -> String {
        let span = self.span.unwrap_or_default().id();
        match self.kind {
            Kind::Above => format!("above {}", grouped(&self.value)),
            Kind::Below => format!("below {}", grouped(&self.value)),
            Kind::Rise => format!("up {}% in {span}", self.value),
            Kind::Fall => format!("down {}% in {span}", self.value),
            Kind::FundingAbove => format!("funding above {}%", self.value),
            Kind::FundingBelow => format!("funding below {}%", self.value),
        }
    }
}

fn is_false(flag: &bool) -> bool {
    !*flag
}

/// One alert.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Alert {
    /// What tells it from the widget's other alerts.
    pub id: u32,
    pub market: MarketSelection,
    #[serde(flatten)]
    pub condition: Condition,
    /// Whether it is switched off: a paused alert reads no price.
    #[serde(skip_serializing_if = "is_false")]
    pub paused: bool,
}

impl Alert {
    /// The alert `id` of `condition` on `market`, which a funding
    /// condition wants a perpetual for.
    fn of(id: u32, market: MarketSelection, condition: Condition) -> Result<Self, Refused> {
        if condition.kind.is_funding() && market.kind != MarketType::Perp {
            return Err(Refused::NoFunding);
        }
        Ok(Self {
            id,
            market,
            condition,
            paused: false,
        })
    }

    /// An alert as it was saved, if it can be read.
    fn read(value: &Value) -> Option<Self> {
        let id = u32::try_from(value.get("id")?.as_u64()?).ok()?;
        let market = MarketSelection::from_value(value.get("market")?)?;
        let kind = Kind::from_id(value.get("when")?.as_str()?)?;
        let typed = match value.get("value")? {
            Value::String(typed) => typed.clone(),
            Value::Number(number) => number.to_string(),
            _ => return None,
        };
        let span = value
            .get("window")
            .and_then(Value::as_str)
            .and_then(Span::from_id)
            .unwrap_or_default();
        let condition = Condition::new(kind, &typed, span).ok()?;
        let mut alert = Self::of(id, market, condition).ok()?;
        alert.paused = value.get("paused").and_then(Value::as_bool) == Some(true);
        Some(alert)
    }
}

/// One Price Alerts widget's settings: its alerts, in the order they were
/// added.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct AlertSettings {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    alerts: Vec<Alert>,
}

impl From<Value> for AlertSettings {
    fn from(value: Value) -> Self {
        let mut alerts: Vec<Alert> = Vec::new();
        if let Some(Value::Array(saved)) = value.get("alerts") {
            for alert in saved.iter().filter_map(Alert::read) {
                if alerts.len() < MOST && alerts.iter().all(|kept| kept.id != alert.id) {
                    alerts.push(alert);
                }
            }
        }
        Self { alerts }
    }
}

impl AlertSettings {
    pub fn alerts(&self) -> &[Alert] {
        &self.alerts
    }

    /// The alert `id` names, if it is kept.
    pub fn alert(&self, id: u32) -> Option<&Alert> {
        self.alerts.iter().find(|alert| alert.id == id)
    }

    /// These settings with one more alert, last: `condition` on `market`,
    /// running.
    pub fn adding(
        mut self,
        market: MarketSelection,
        condition: Condition,
    ) -> Result<Self, Refused> {
        if self.alerts.len() >= MOST {
            return Err(Refused::Full);
        }
        let id = self.alerts.iter().map(|alert| alert.id).max().unwrap_or(0) + 1;
        self.alerts.push(Alert::of(id, market, condition)?);
        Ok(self)
    }

    /// These settings with the alert `id` waiting for `condition` on
    /// `market`, where it was and paused if it was; added, when it is no
    /// longer kept.
    pub fn replacing(
        mut self,
        id: u32,
        market: MarketSelection,
        condition: Condition,
    ) -> Result<Self, Refused> {
        let Some(at) = self.alerts.iter().position(|alert| alert.id == id) else {
            return self.adding(market, condition);
        };
        let paused = self.alerts[at].paused;
        self.alerts[at] = Alert {
            paused,
            ..Alert::of(id, market, condition)?
        };
        Ok(self)
    }

    /// These settings with the alert `id` paused, or running again.
    pub fn pausing(mut self, id: u32, paused: bool) -> Self {
        if let Some(alert) = self.alerts.iter_mut().find(|alert| alert.id == id) {
            alert.paused = paused;
        }
        self
    }

    /// These settings without the alert `id`.
    pub fn without(mut self, id: u32) -> Self {
        self.alerts.retain(|alert| alert.id != id);
        self
    }
}
