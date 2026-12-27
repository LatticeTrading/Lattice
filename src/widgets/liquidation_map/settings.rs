//! The Liquidation Map's settings, saved in its tab's record:
//!
//! - `asset`: the coin whose positions are mapped (`BTC` while left out),
//!   after a builder's exchange when it is of one (`xyz:TSLA`);
//! - `venues`: the exchanges whose bars show, from the bottom of the stack
//!   up; Lighter and Hyperliquid while left out ([`VENUES`]);
//! - `range`: how far from the price the map reaches either way, in percent
//!   (`"5"`, `"10"`, `"50"`; 20 while left out);
//! - `showMine`: `false` leaves out where the connected wallet's own
//!   positions are liquidated;
//! - `linkColor`: the link color whose picks it takes; blue while left out,
//!   `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.
//!
//! A market sent to its color is mapped by its coin, whichever exchange it is
//! on, as the Trade Panel takes one: Bybit's BTC/USDT shows who holds BTC on
//! the exchanges that are counted.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::MarketSelection,
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{self, Choice, Offer, save},
};

/// The coin mapped until another is picked.
pub(super) const DEFAULT_ASSET: &str = "BTC";
/// The longest a coin's name is kept, in characters.
const ASSET_LIMIT: usize = 32;
/// The exchanges shown until the settings say otherwise, from the bottom of
/// the stack up.
pub(in crate::widgets) const VENUES: [&str; 2] = ["lighterxyz", "hyperliquid"];
/// Every exchange whose accounts Ferris may count: those, and Jupiter, which
/// is offered where it is counted ([`offered`](super::session::offered)).
pub(in crate::widgets) const COUNTED: [&str; 3] = [VENUES[0], VENUES[1], "jupiter"];
/// Those that trade against a pool rather than a book: closing a position
/// there moves no price of theirs.
pub(super) const POOLED: [&str; 1] = [COUNTED[2]];

/// How far from the price the map reaches, either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Range {
    P5,
    P10,
    P20,
    P50,
}

impl Range {
    const DEFAULT: Self = Self::P20;

    /// As a fraction of the price.
    pub const fn reach(self) -> f64 {
        match self {
            Self::P5 => 0.05,
            Self::P10 => 0.10,
            Self::P20 => 0.20,
            Self::P50 => 0.50,
        }
    }

    /// How many bars there are on each side: one every 0.1%, 0.25%, 0.5% or
    /// 1%.
    pub const fn steps(self) -> usize {
        match self {
            Self::P5 | Self::P50 => 50,
            Self::P10 | Self::P20 => 40,
        }
    }
}

impl Choice for Range {
    const ALL: &'static [Self] = &[Self::P5, Self::P10, Self::P20, Self::P50];

    fn id(self) -> &'static str {
        match self {
            Self::P5 => "5",
            Self::P10 => "10",
            Self::P20 => "20",
            Self::P50 => "50",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::P5 => "±5%",
            Self::P10 => "±10%",
            Self::P20 => "±20%",
            Self::P50 => "±50%",
        }
    }
}

/// The ranges, as the bar and the settings panel offer them.
pub(super) const RANGE: Offer<LiquidationMapSettings, Range> = Offer {
    name: "Range",
    choices: Range::ALL,
    read: LiquidationMapSettings::range,
    write: LiquidationMapSettings::with_range,
};

/// One Liquidation Map's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct LiquidationMapSettings {
    /// `None` is [`DEFAULT_ASSET`].
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<String>,
    /// `None` is [`VENUES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    venues: Option<Vec<&'static str>>,
    /// `None` is 20%.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    range: Option<Range>,
    /// `Some(false)` leaves the wallet's own out.
    #[serde(rename = "showMine", skip_serializing_if = "Option::is_none")]
    mine: Option<bool>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for LiquidationMapSettings {
    fn from(value: Value) -> Self {
        let range = choice::read(&value, "range", Range::DEFAULT);
        let Value::Object(members) = value else {
            return Self::default();
        };
        let asset = members.get("asset").and_then(Value::as_str);
        let saved = members.get("venues").and_then(Value::as_array);
        let mut venues = Vec::new();
        for venue in saved.into_iter().flatten().filter_map(Value::as_str) {
            let known = COUNTED.into_iter().find(|known| *known == venue);
            venues.extend(known.filter(|known| !venues.contains(known)));
        }
        let mine = members.get("showMine").and_then(Value::as_bool);
        Self::default()
            .with_asset(asset.unwrap_or_default())
            .with_venues(venues)
            .with_range(range)
            .with_mine(mine.unwrap_or(true))
            .with_link(WidgetLink::read(&members).color)
    }
}

impl LiquidationMapSettings {
    /// The coin mapped, after its builder's exchange when it is of one.
    pub fn asset(&self) -> &str {
        self.asset.as_deref().unwrap_or(DEFAULT_ASSET)
    }

    /// The exchanges shown, from the bottom of the stack up.
    pub fn venues(&self) -> &[&'static str] {
        self.venues.as_deref().unwrap_or(&VENUES)
    }

    pub fn range(&self) -> Range {
        self.range.unwrap_or(Range::DEFAULT)
    }

    /// Whether the connected wallet's own liquidation prices are marked.
    pub fn mine(&self) -> bool {
        self.mine.unwrap_or(true)
    }

    /// The link color whose picks it takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings mapping `asset` (nothing: the default one).
    #[must_use]
    pub fn with_asset(mut self, asset: &str) -> Self {
        let asset: String = asset.trim().chars().take(ASSET_LIMIT).collect();
        self.asset = (!asset.is_empty() && asset != DEFAULT_ASSET).then_some(asset);
        self
    }

    /// These settings showing `venues` (none: [`VENUES`]).
    fn with_venues(mut self, venues: Vec<&'static str>) -> Self {
        self.venues = (!venues.is_empty() && venues != VENUES).then_some(venues);
        self
    }

    /// These settings with `venue` shown, on top of the stack, or left out;
    /// the last one stays.
    #[must_use]
    pub fn toggled(self, venue: &'static str) -> Self {
        let mut venues = self.venues().to_vec();
        match venues.iter().position(|shown| *shown == venue) {
            Some(_) if venues.len() == 1 => return self,
            Some(at) => {
                venues.remove(at);
            }
            None => venues.push(venue),
        }
        self.with_venues(venues)
    }

    #[must_use]
    pub fn with_range(mut self, range: Range) -> Self {
        self.range = choice::kept(range, Range::DEFAULT);
        self
    }

    #[must_use]
    pub fn with_mine(mut self, mine: bool) -> Self {
        self.mine = (!mine).then_some(false);
        self
    }

    /// These settings linked to `color` (`None`: to no color).
    #[must_use]
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings mapping the coin of `market`, which their link color
    /// was sent.
    #[must_use]
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        match &market.dex {
            Some(dex) => self.with_asset(&format!("{dex}:{}", market.base)),
            None => self.with_asset(&market.base),
        }
    }
}
