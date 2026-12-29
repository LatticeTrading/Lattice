//! The Whale Tape's settings, saved in its tab's record: `markets` (the
//! markets watched, each with the `minNotional` of its own when it has
//! one), `minNotional` (the least a print is worth to show, for the markets
//! that have none of their own), `alertNotional` (what a print is worth to
//! be told of through the notifications; none while there is no alert),
//! `followedOnly` (whether only the prints of wallets the user named or
//! grouped show) and `linkColor` (the link color the pane header's link button names).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual; 100K; no alert; off; the default color), and read
//! leniently: an unreadable market is dropped, a repeated one kept once, a
//! level that is not one of those offered read as the next one under it, a
//! member of the wrong type read as its default. An explicit empty list is
//! kept: the tape then asks for a market.
//!
//! The alert is the higher of the two levels: one at or under the minimum
//! is read as the next one offered above it.
//!
//! A market is told apart by its identity ([`MarketSelection::identity`]).

use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{MarketKey, MarketSelection},
    link::{LinkColor, WidgetLink},
};

/// The minimums offered: what a print is worth (its price times its
/// amount), in its market's quote currency.
pub(super) const MINIMUMS: [u32; 10] = [
    1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000,
];
const DEFAULT_MINIMUM: u32 = 100_000;

/// The alert levels offered. The largest is above every minimum, so there
/// is always one to offer.
pub(super) const ALERTS: [u32; 8] = [
    50_000, 100_000, 250_000, 500_000, 1_000_000, 2_500_000, 5_000_000, 10_000_000,
];

/// A level as its select shows it: `25K`, `1M`, `2.5M`.
pub(super) fn level_label(level: u32) -> String {
    match level {
        level if level >= 1_000_000 && level % 1_000_000 == 0 => format!("{}M", level / 1_000_000),
        level if level >= 1_000_000 && level % 100_000 == 0 => {
            format!("{:.1}M", f64::from(level) / 1e6)
        }
        level if level >= 1_000 && level % 1_000 == 0 => format!("{}K", level / 1_000),
        level => level.to_string(),
    }
}

/// The largest of `levels` (lowest first) that is no more than `asked`, or
/// the lowest when `asked` is under them all.
fn offered(levels: &[u32], asked: u32) -> u32 {
    levels
        .iter()
        .rev()
        .find(|level| **level <= asked)
        .or(levels.first())
        .copied()
        .unwrap_or(asked)
}

/// The alert levels above `minimum`, lowest first: the ones a tape whose
/// minimum is `minimum` offers.
pub(super) fn alerts_above(minimum: u32) -> impl Iterator<Item = u32> {
    ALERTS.into_iter().filter(move |level| *level > minimum)
}

/// A saved level: a number of one or more (`as` saturates).
fn read_level(value: Option<&Value>) -> Option<u32> {
    value
        .and_then(Value::as_f64)
        .filter(|level| level.is_finite() && *level >= 1.0)
        .map(|level| level as u32)
}

/// The market watched until told otherwise: the app's default one, which
/// the widgets it is linked with start on too.
fn default_market() -> MarketSelection {
    MarketSelection::bybit_btc_usdt()
}

/// One market the tape watches, and the minimum of its own, if it has one.
/// It is saved as the market is, with `minNotional` beside its members.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Watched {
    #[serde(flatten)]
    market: MarketSelection,
    /// The least a print of it is worth to show, one of [`MINIMUMS`];
    /// `None` is the tape's.
    #[serde(rename = "minNotional", skip_serializing_if = "Option::is_none")]
    minimum: Option<u32>,
}

impl Watched {
    /// `market`, filtered as the tape says.
    fn of(market: MarketSelection) -> Self {
        Self {
            market,
            minimum: None,
        }
    }

    /// A saved market, read leniently; `None` when the market cannot be
    /// read.
    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            market: MarketSelection::from_value(value)?,
            minimum: read_level(value.get("minNotional")).map(|level| offered(&MINIMUMS, level)),
        })
    }

    pub fn market(&self) -> &MarketSelection {
        &self.market
    }

    pub fn into_market(self) -> MarketSelection {
        self.market
    }

    /// The minimum of its own, if it has one.
    pub fn minimum(&self) -> Option<u32> {
        self.minimum
    }
}

/// The most markets a tape watches, each a stream of its own: settings also come
/// with layouts strangers share.
const MOST: usize = 100;

/// `watched` in order, each market once: a repeat is dropped and the first
/// kept where it was. The first [`MOST`] of them.
fn dedup(watched: Vec<Watched>) -> Vec<Watched> {
    let mut seen = HashSet::new();
    watched
        .into_iter()
        .filter(|watched| seen.insert(watched.market.identity()))
        .take(MOST)
        .collect()
}

/// One Whale Tape's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct WhaleTapeSettings {
    /// The markets watched, each once; `None` is the default market.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<Watched>>,
    /// The least a print is worth to show, one of [`MINIMUMS`]; `None` is
    /// the default.
    #[serde(rename = "minNotional", skip_serializing_if = "Option::is_none")]
    minimum: Option<u32>,
    /// What a print is worth to be told of, one of [`ALERTS`] above the
    /// minimum; `None` is no alert.
    #[serde(rename = "alertNotional", skip_serializing_if = "Option::is_none")]
    alert: Option<u32>,
    /// Whether only the prints of wallets the user follows show.
    #[serde(rename = "followedOnly", skip_serializing_if = "std::ops::Not::not")]
    followed_only: bool,
    /// The link color the widget is linked to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for WhaleTapeSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default();
        let Value::Object(members) = value else {
            return settings;
        };
        if let Some(Value::Array(list)) = members.get("markets") {
            let watched: Vec<Watched> = list.iter().filter_map(Watched::from_value).collect();
            // An empty list is a choice; one naming no readable market
            // reads as the default.
            if list.is_empty() || !watched.is_empty() {
                settings = settings.with_watched(watched);
            }
        }
        if let Some(minimum) = read_level(members.get("minNotional")) {
            settings = settings.with_minimum(minimum);
        }
        let followed_only = members.get("followedOnly").and_then(Value::as_bool);
        settings
            .with_alert(read_level(members.get("alertNotional")))
            .with_followed_only(followed_only.unwrap_or(false))
            .with_link(WidgetLink::read(&members).color)
    }
}

impl WhaleTapeSettings {
    /// The markets watched, in order, each with the minimum of its own.
    pub fn watched(&self) -> Vec<Watched> {
        self.markets
            .clone()
            .unwrap_or_else(|| vec![Watched::of(default_market())])
    }

    /// How many markets are watched.
    pub fn count(&self) -> usize {
        self.markets.as_ref().map_or(1, Vec::len)
    }

    /// The least a print is worth to show, for a market with no minimum of
    /// its own.
    pub fn minimum(&self) -> u32 {
        self.minimum.unwrap_or(DEFAULT_MINIMUM)
    }

    /// What a print is worth to be told of through the notifications;
    /// `None` while there is no alert. It is above [`Self::minimum`].
    pub fn alert(&self) -> Option<u32> {
        self.alert
    }

    /// Whether only the prints of wallets the user follows show: those
    /// named, and those in an address group.
    pub fn followed_only(&self) -> bool {
        self.followed_only
    }

    /// The link color the widget is linked to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings watching `watched` (each market once).
    fn with_watched(mut self, watched: Vec<Watched>) -> Self {
        let kept = dedup(watched);
        self.markets = (kept != [Watched::of(default_market())]).then_some(kept);
        self
    }

    /// These settings with `market` watched last, unless it already is.
    pub fn adding(self, market: MarketSelection) -> Self {
        let mut watched = self.watched();
        watched.push(Watched::of(market));
        self.with_watched(watched)
    }

    /// These settings with `market` in place of the one `replaced` names
    /// (added last when that one is not watched), filtered as the tape
    /// says. A market already watched is kept once, where it was.
    pub fn replacing(self, replaced: &MarketKey, market: MarketSelection) -> Self {
        let mut watched = self.watched();
        let market = Watched::of(market);
        match watched
            .iter()
            .position(|kept| kept.market.identity() == *replaced)
        {
            Some(at) => watched[at] = market,
            None => watched.push(market),
        }
        self.with_watched(watched)
    }

    /// These settings no longer watching the market `removed` names (the
    /// last one too).
    pub fn without(self, removed: &MarketKey) -> Self {
        let watched = self
            .watched()
            .into_iter()
            .filter(|kept| kept.market.identity() != *removed)
            .collect();
        self.with_watched(watched)
    }

    /// These settings showing what is worth `minimum` or more: the largest
    /// of [`MINIMUMS`] that is no more than it. An alert the minimum has
    /// reached moves above it.
    pub fn with_minimum(mut self, minimum: u32) -> Self {
        let minimum = offered(&MINIMUMS, minimum);
        self.minimum = (minimum != DEFAULT_MINIMUM).then_some(minimum);
        let alert = self.alert;
        self.with_alert(alert)
    }

    /// These settings showing the prints of the market `key` names that
    /// are worth `minimum` or more (the largest of [`MINIMUMS`] that is no
    /// more than it), or what the tape says with `None`. Nothing changes
    /// when the market is not watched.
    pub fn with_market_minimum(self, key: &MarketKey, minimum: Option<u32>) -> Self {
        let mut watched = self.watched();
        if let Some(found) = watched
            .iter_mut()
            .find(|kept| kept.market.identity() == *key)
        {
            found.minimum = minimum.map(|minimum| offered(&MINIMUMS, minimum));
        }
        self.with_watched(watched)
    }

    /// These settings telling of the prints worth `level` or more (the
    /// largest of [`ALERTS`] that is no more than it, and the next one
    /// above the minimum when that is not above it), or of none.
    pub fn with_alert(mut self, level: Option<u32>) -> Self {
        let minimum = self.minimum();
        self.alert = level.filter(|level| *level > 0).map(|level| {
            let level = offered(&ALERTS, level);
            if level > minimum {
                level
            } else {
                alerts_above(minimum).next().unwrap_or(level)
            }
        });
        self
    }

    /// These settings showing the prints of wallets the user follows alone,
    /// or everybody's.
    pub fn with_followed_only(mut self, only: bool) -> Self {
        self.followed_only = only;
        self
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings once `market` was sent to the widget's link color:
    /// it takes the first market's place, filtered as the tape says, and
    /// the others stay. Nothing changes when it is watched already.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let mut watched = self.watched();
        let key = market.identity();
        if watched.iter().any(|kept| kept.market.identity() == key) {
            return self;
        }
        let market = Watched::of(market);
        match watched.first_mut() {
            Some(first) => *first = market,
            None => watched.push(market),
        }
        self.with_watched(watched)
    }
}
