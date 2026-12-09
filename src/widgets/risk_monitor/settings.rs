//! The Risk Monitor's settings, saved in its tab's record:
//!
//! - `account` or `accounts`: the accounts it watches (what every widget
//!   that shows accounts saves: [`Watched`]);
//! - `warnAt` and `dangerAt`: the distances to liquidation its warning and
//!   danger bands start at, in percent of the mark price (`15`, `7.5`);
//! - `notify`: whether a position that crosses into a tighter band is told
//!   through the app's notifications;
//! - `linkedMarket`: the market its link color was last sent, whose
//!   positions show first; `linkColor`: the link color whose picks it takes
//!   (`""` for none).
//!
//! Each is left out of the saved form while it holds its default (no
//! account; a warning at 15% and danger at 7.5%; no notifications; no linked
//! market; linked to the default color), and read leniently: a threshold
//! that is no number above zero is its default, one out of range is brought
//! into it, a danger threshold above the warning one is the warning one, a
//! market that holds no positions (a spot market, an option) is no linked
//! market, and a member of the wrong type reads as its default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use super::risk::Thresholds;
use crate::{
    data::ferris::{MarketSelection, MarketType},
    link::LinkColor,
    widgets::common::accounts::{AccountSettings, Watched},
};

/// The thresholds until told otherwise, in hundredths of a percent: a
/// warning at 15%, danger at 7.5%.
pub(crate) const DEFAULT_WARN: u32 = 1_500;
pub(crate) const DEFAULT_DANGER: u32 = 750;
/// The least and the most a threshold is, in hundredths of a percent: 0.01%
/// and 1,000% (a short's liquidation price may be several times its mark).
pub(crate) const MIN_LEVEL: u32 = 1;
pub(crate) const MAX_LEVEL: u32 = 100_000;
/// The thresholds the settings panel offers, in hundredths of a percent.
pub(crate) const LEVELS: [u32; 10] = [
    250, 500, 750, 1_000, 1_500, 2_000, 2_500, 3_000, 4_000, 5_000,
];

/// A threshold of `level` hundredths of a percent, in percent.
fn percent(level: u32) -> f64 {
    f64::from(level) / 100.0
}

/// A threshold as the panel writes it: `15%`, `7.5%`.
pub(crate) fn level_label(level: u32) -> String {
    format!("{}%", percent(level))
}

/// Whether a market sent to the widget's link color can be its linked
/// market: only what has positions can be held in one.
pub(crate) fn watchable(market: &MarketSelection) -> bool {
    matches!(market.kind, MarketType::Perp | MarketType::Future)
}

/// One Risk Monitor's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct RiskMonitorSettings {
    /// The accounts whose positions and margin show.
    #[serde(flatten)]
    watched: Watched,
    /// Where the warning band starts, in hundredths of a percent; `None`
    /// is the default.
    #[serde(
        rename = "warnAt",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_level"
    )]
    warn: Option<u32>,
    /// Where the danger band starts; `None` is the default.
    #[serde(
        rename = "dangerAt",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_level"
    )]
    danger: Option<u32>,
    /// Whether a crossing into a tighter band is told.
    #[serde(skip_serializing_if = "is_off")]
    notify: bool,
    /// The market the widget's link color was last sent. Boxed: a selection
    /// is several times the size of the rest.
    #[serde(rename = "linkedMarket", skip_serializing_if = "Option::is_none")]
    linked: Option<Box<MarketSelection>>,
    /// The link color whose picks the widget takes: `None` is the default
    /// one ([`LinkColor::DEFAULT`]), `Some(None)` no color (saved as `""`).
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_link"
    )]
    link: Option<Option<LinkColor>>,
}

fn is_off(on: &bool) -> bool {
    !*on
}

/// A threshold that is not its default, as it is saved: in percent, a
/// whole number of them as one.
fn save_level<S: Serializer>(level: &Option<u32>, serializer: S) -> Result<S::Ok, S::Error> {
    match level.unwrap_or_default() {
        level if level % 100 == 0 => serializer.serialize_u32(level / 100),
        level => serializer.serialize_f64(percent(level)),
    }
}

/// A link that is not the default one, as it is saved: its color's id, or
/// `""` for none.
fn save_link<S: Serializer>(
    link: &Option<Option<LinkColor>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(link.flatten().map_or("", LinkColor::id))
}

impl From<Value> for RiskMonitorSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        // A threshold saved in percent, brought into the range.
        let level = |name: &str| {
            let saved = members.get(name)?.as_f64()?;
            (saved.is_finite() && saved > 0.0).then(|| {
                // `as` saturates.
                ((saved * 100.0).round() as u32).clamp(MIN_LEVEL, MAX_LEVEL)
            })
        };
        let mut settings = Self {
            watched: Watched::read(&members),
            ..Self::default()
        };
        if let Some(warn) = level("warnAt") {
            settings = settings.with_warn(warn);
        }
        // Danger is never above the warning.
        let warn = settings.warn_at();
        let danger = level("dangerAt").unwrap_or(DEFAULT_DANGER).min(warn);
        settings = settings.with_limits(warn, danger);
        if let Some(on) = members.get("notify").and_then(Value::as_bool) {
            settings = settings.with_notify(on);
        }
        if let Some(market) = members
            .get("linkedMarket")
            .and_then(MarketSelection::from_value)
        {
            settings = settings.with_linked_market(market);
        }
        settings.with_link(match members.get("linkColor") {
            Some(Value::Null) => None,
            Some(Value::String(id)) if id.is_empty() => None,
            Some(Value::String(id)) => LinkColor::from_id(id).or(Some(LinkColor::DEFAULT)),
            _ => Some(LinkColor::DEFAULT),
        })
    }
}

impl RiskMonitorSettings {
    /// Where the warning band starts, in hundredths of a percent.
    pub fn warn_at(&self) -> u32 {
        self.warn.unwrap_or(DEFAULT_WARN)
    }

    /// Where the danger band starts, in hundredths of a percent.
    pub fn danger_at(&self) -> u32 {
        self.danger.unwrap_or(DEFAULT_DANGER)
    }

    /// The thresholds, in percent, as the bands are read with them.
    pub(super) fn thresholds(&self) -> Thresholds {
        Thresholds {
            warn: percent(self.warn_at()),
            danger: percent(self.danger_at()),
        }
    }

    /// These settings with both thresholds as given, each within the range.
    fn with_limits(mut self, warn: u32, danger: u32) -> Self {
        let (warn, danger) = (
            warn.clamp(MIN_LEVEL, MAX_LEVEL),
            danger.clamp(MIN_LEVEL, MAX_LEVEL),
        );
        self.warn = (warn != DEFAULT_WARN).then_some(warn);
        self.danger = (danger != DEFAULT_DANGER).then_some(danger);
        self
    }

    /// These settings warning at `level` hundredths of a percent. A danger
    /// threshold above it comes down to it.
    #[must_use]
    pub fn with_warn(self, level: u32) -> Self {
        let level = level.clamp(MIN_LEVEL, MAX_LEVEL);
        let danger = self.danger_at().min(level);
        self.with_limits(level, danger)
    }

    /// These settings with danger at `level` hundredths of a percent. A
    /// warning threshold below it goes up to it.
    #[must_use]
    pub fn with_danger(self, level: u32) -> Self {
        let level = level.clamp(MIN_LEVEL, MAX_LEVEL);
        let warn = self.warn_at().max(level);
        self.with_limits(warn, level)
    }

    /// Whether a position that crosses into a tighter band is told through
    /// the app's notifications.
    pub fn notifies(&self) -> bool {
        self.notify
    }

    /// These settings telling such crossings, or not.
    #[must_use]
    pub fn with_notify(mut self, on: bool) -> Self {
        self.notify = on;
        self
    }

    /// The market the widget's link color was last sent, if any.
    pub fn linked(&self) -> Option<&MarketSelection> {
        self.linked.as_deref()
    }

    /// These settings once `market` was sent to the widget's link color:
    /// it is the linked market, in place of the one sent before. One that
    /// holds no positions (a spot market, an option) changes nothing.
    #[must_use]
    pub fn with_linked_market(mut self, market: MarketSelection) -> Self {
        if watchable(&market) {
            self.linked = Some(Box::new(market));
        }
        self
    }

    /// These settings with no linked market.
    #[must_use]
    pub fn without_linked_market(mut self) -> Self {
        self.linked = None;
        self
    }

    /// The link color whose picks the widget takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.unwrap_or(Some(LinkColor::DEFAULT))
    }

    /// These settings linked to `color` (`None`: to no color).
    #[must_use]
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link = (color != Some(LinkColor::DEFAULT)).then_some(color);
        self
    }
}

impl AccountSettings for RiskMonitorSettings {
    const TEST_ID: &'static str = "risk-monitor";

    fn watched(&self) -> &Watched {
        &self.watched
    }

    fn with_watched(mut self, watched: Watched) -> Self {
        self.watched = watched;
        self
    }
}
