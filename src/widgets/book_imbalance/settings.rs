//! The Book Imbalance's settings, saved in its tab's record: `markets` (the
//! markets measured, a row each), `band` (the band the imbalance bar and
//! the depth in the quote currency are measured in), `depth` (the levels a
//! side asked of each book), `refreshMs` (the least time between two
//! repaints the books cause) and `linkColor` (the link color whose picks it
//! takes, `""` for none; the name the Chart saves its own by).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual; ±1%; 1000 levels; half a second; linked to blue),
//! and read leniently: an unreadable market is dropped, a repeated one kept
//! once, the markets past the twelfth left out, a depth or a refresh that
//! is not one of those offered read as the next one under it, a member of
//! the wrong type read as its default, and a link color Lattice does not
//! know as the default one. An explicit empty list is kept: the widget
//! then asks for a market.
//!
//! A market is told apart by its identity ([`MarketSelection::identity`]).

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::{MarketKey, MarketSelection},
    link::LinkColor,
};

/// The most markets a widget measures: each is a whole book streamed.
pub(super) const MAX_MARKETS: usize = 12;

/// The depths offered: the levels a side asked of each book. A venue
/// streams the nearest it serves
/// ([`stream_levels`](crate::data::ferris::order_book::stream_levels)).
pub(super) const DEPTHS: [u16; 4] = [50, 200, 500, 1_000];
/// The depth until told otherwise: the deepest, so the bands reach as far
/// from the mid price as the venue's stream goes.
const DEFAULT_DEPTH: u16 = 1_000;

/// The refreshes offered: the least time between two repaints the books
/// cause, in milliseconds.
pub(super) const REFRESHES: [u16; 4] = [250, 500, 1_000, 2_000];
const DEFAULT_REFRESH: u16 = 500;

/// A refresh as its select shows it: `250 ms`, `1 s`.
pub(super) fn refresh_label(ms: u16) -> String {
    if ms >= 1_000 && ms.is_multiple_of(1_000) {
        format!("{} s", ms / 1_000)
    } else {
        format!("{ms} ms")
    }
}

/// How far either side of the mid price depth is summed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum Band {
    #[serde(rename = "0.5")]
    Half,
    #[default]
    #[serde(rename = "1")]
    One,
    #[serde(rename = "2")]
    Two,
}

impl Band {
    /// Every band, narrowest first.
    pub const ALL: [Self; 3] = [Self::Half, Self::One, Self::Two];

    /// What it is saved as: its percentage.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Half => "0.5",
            Self::One => "1",
            Self::Two => "2",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|band| band.id() == id)
    }

    /// `±0.5%`: what its column and its select show.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Half => "±0.5%",
            Self::One => "±1%",
            Self::Two => "±2%",
        }
    }

    /// Its reach as a share of the mid price.
    pub const fn fraction(self) -> f64 {
        match self {
            Self::Half => 0.005,
            Self::One => 0.01,
            Self::Two => 0.02,
        }
    }

    /// Its place in [`Self::ALL`].
    pub const fn index(self) -> usize {
        self as usize
    }

    /// The band a saved number names: its percentage.
    fn from_percent(percent: f64) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|band| (band.fraction() * 100.0 - percent).abs() < 1e-9)
    }
}

/// The largest of `offered` (smallest first) that is no more than `asked`,
/// or the smallest of them.
fn offered(offered: [u16; 4], asked: u16) -> u16 {
    offered
        .into_iter()
        .rev()
        .find(|offered| *offered <= asked)
        .unwrap_or(offered[0])
}

/// One Book Imbalance's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BookImbalanceSettings {
    /// The markets measured, each once; `None` is the default market.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<MarketSelection>>,
    /// The band of the imbalance bar and of the depth in the quote
    /// currency; `None` is the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    band: Option<Band>,
    /// The levels a side asked of each book, one of [`DEPTHS`]; `None` is
    /// the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    depth: Option<u16>,
    /// The least time between two repaints the books cause, one of
    /// [`REFRESHES`]; `None` is the default.
    #[serde(rename = "refreshMs", skip_serializing_if = "Option::is_none")]
    refresh: Option<u16>,
    /// The link color whose picks the widget takes: `None` is the default
    /// one ([`LinkColor::DEFAULT`]), `Some(None)` no color (saved as `""`).
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_link"
    )]
    link: Option<Option<LinkColor>>,
}

/// A link that is not the default one, as it is saved: its color's id, or
/// `""` for none.
fn save_link<S: Serializer>(
    link: &Option<Option<LinkColor>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(link.flatten().map_or("", LinkColor::id))
}

/// A saved count: a finite number, held to what a `u16` holds.
fn count(value: Option<&Value>) -> Option<u16> {
    let number = value?.as_f64().filter(|number| number.is_finite())?;
    // `as` saturates.
    Some(number.max(0.0) as u16)
}

impl From<Value> for BookImbalanceSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default();
        let Value::Object(members) = value else {
            return settings;
        };
        if let Some(Value::Array(list)) = members.get("markets") {
            let markets = MarketSelection::read_list(list);
            // An empty list is a choice; one naming no readable market
            // reads as the default.
            if list.is_empty() || !markets.is_empty() {
                settings = settings.with_markets(markets);
            }
        }
        let band = match members.get("band") {
            Some(Value::String(id)) => Band::from_id(id.trim()),
            Some(Value::Number(percent)) => percent.as_f64().and_then(Band::from_percent),
            _ => None,
        };
        if let Some(band) = band {
            settings = settings.with_band(band);
        }
        if let Some(depth) = count(members.get("depth")) {
            settings = settings.with_depth(depth);
        }
        if let Some(refresh) = count(members.get("refreshMs")) {
            settings = settings.with_refresh(refresh);
        }
        settings.with_link(match members.get("linkColor") {
            Some(Value::Null) => None,
            Some(Value::String(id)) if id.is_empty() => None,
            Some(Value::String(id)) => LinkColor::from_id(id).or(Some(LinkColor::DEFAULT)),
            _ => Some(LinkColor::DEFAULT),
        })
    }
}

impl BookImbalanceSettings {
    /// The markets measured, in order.
    pub fn markets(&self) -> Vec<MarketSelection> {
        self.markets
            .clone()
            .unwrap_or_else(|| vec![MarketSelection::bybit_btc_usdt()])
    }

    /// How many markets are measured.
    pub fn market_count(&self) -> usize {
        self.markets.as_ref().map_or(1, Vec::len)
    }

    /// The measured market `key` names, if it is measured.
    pub fn market(&self, key: &MarketKey) -> Option<MarketSelection> {
        self.markets()
            .into_iter()
            .find(|kept| kept.identity() == *key)
    }

    /// The band of the imbalance bar and of the depth in the quote
    /// currency.
    pub fn band(&self) -> Band {
        self.band.unwrap_or_default()
    }

    /// The levels a side asked of each book.
    pub fn depth(&self) -> u16 {
        self.depth.unwrap_or(DEFAULT_DEPTH)
    }

    /// The least time between two repaints the books cause, in
    /// milliseconds.
    pub fn refresh(&self) -> u16 {
        self.refresh.unwrap_or(DEFAULT_REFRESH)
    }

    /// The link color whose picks the widget takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.unwrap_or(Some(LinkColor::DEFAULT))
    }

    /// These settings measuring `markets`: each once, and the first
    /// [`MAX_MARKETS`] of them.
    pub fn with_markets(mut self, markets: Vec<MarketSelection>) -> Self {
        let mut kept = MarketSelection::dedup(markets);
        kept.truncate(MAX_MARKETS);
        self.markets = (kept != [MarketSelection::bybit_btc_usdt()]).then_some(kept);
        self
    }

    /// These settings with `market` measured last, unless it already is or
    /// there is no room for it.
    pub fn adding(self, market: MarketSelection) -> Self {
        let mut markets = self.markets();
        markets.push(market);
        self.with_markets(markets)
    }

    /// These settings with `market` in place of the one `replaced` names
    /// (added last when that one is not measured). A market already
    /// measured is kept once, where it was.
    pub fn replacing(self, replaced: &MarketKey, market: MarketSelection) -> Self {
        let mut markets = self.markets();
        match markets.iter().position(|kept| kept.identity() == *replaced) {
            Some(at) => markets[at] = market,
            None => markets.push(market),
        }
        self.with_markets(markets)
    }

    /// These settings no longer measuring the market `removed` names (the
    /// last one too).
    pub fn without(self, removed: &MarketKey) -> Self {
        let markets = self
            .markets()
            .into_iter()
            .filter(|kept| kept.identity() != *removed)
            .collect();
        self.with_markets(markets)
    }

    /// These settings with the bar and the quote depth measured in `band`.
    pub fn with_band(mut self, band: Band) -> Self {
        self.band = (band != Band::default()).then_some(band);
        self
    }

    /// These settings asking `depth` levels a side: the largest of
    /// [`DEPTHS`] that is no more than it.
    pub fn with_depth(mut self, depth: u16) -> Self {
        let depth = offered(DEPTHS, depth);
        self.depth = (depth != DEFAULT_DEPTH).then_some(depth);
        self
    }

    /// These settings repainting for the books at most every `ms`
    /// milliseconds: the largest of [`REFRESHES`] that is no more than it.
    pub fn with_refresh(mut self, ms: u16) -> Self {
        let ms = offered(REFRESHES, ms);
        self.refresh = (ms != DEFAULT_REFRESH).then_some(ms);
        self
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link = (color != Some(LinkColor::DEFAULT)).then_some(color);
        self
    }

    /// These settings measuring `market`, which the widget's link color
    /// was sent: the first row is the linked one, so `market` takes its
    /// place, and the other rows stay. A market already measured changes
    /// nothing: it shows already.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let mut markets = self.markets();
        let sent = market.identity();
        if markets.iter().any(|kept| kept.identity() == sent) {
            return self;
        }
        match markets.first_mut() {
            Some(first) => *first = market,
            None => markets.push(market),
        }
        self.with_markets(markets)
    }
}
