//! The Relative Performance's settings, saved in its tab's record: `markets`
//! (the markets compared, in the order they are listed), `lineLinks` (each
//! market's link color, in `markets`' order, `""` for none), `range` (`1d`,
//! `1w`, `1m`, `3m` or `custom`), `days` (how many days the custom range
//! reaches back), `view` (`lines` or `rotation`), `benchmark` (the market a
//! rotation is measured against), `showGrid` and `linkColor` (the link color
//! whose picks the widget takes, `""` for none; the name the Chart saves its
//! own by).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC, ETH and SOL perpetuals; no market with a color; a week; 14 days;
//! lines; the first BTC market, or the first market where none is BTC's; the
//! grid shown; linked to blue) and read leniently:
//!
//! - `markets` that is not a list is the default markets. An entry that
//!   cannot be read, or names a market already listed, is dropped, and so
//!   is every entry past the [`MAX_MARKETS`]th. A list left with fewer
//!   than [`MIN_MARKETS`] is filled up from the default ones, in their
//!   order: one market has nothing to be compared with;
//! - a color in `lineLinks` Lattice does not know is none, and so is one an
//!   earlier market has: a color is one market's;
//! - a range Lattice does not know is a week; `days` that is not a number
//!   is the default, and one outside [`DAYS`] is held to its nearest end;
//! - a view Lattice does not know is lines, and a benchmark that is not
//!   among the markets compared is the default one: so is one that is taken
//!   out or changed for another;
//! - a grid member that is not a boolean shows the grid, and a link color
//!   Lattice does not know is the default one.
//!
//! A market is told apart by its identity ([`MarketSelection::identity`]).

use std::{collections::HashSet, ops::RangeInclusive};

use serde::{Serialize, Serializer};
use serde_json::Value;

use super::{performance, rotation};
use crate::{
    data::ferris::{MarketKey, MarketSelection, Timeframe},
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{self, Choice, Offer},
};

/// The fewest markets compared: one alone has nothing to be compared with.
pub(crate) const MIN_MARKETS: usize = 2;
/// The most markets compared: each is one shared candle feed (one live
/// topic and a history of a few requests), and one more line to tell apart
/// on the plot.
pub(crate) const MAX_MARKETS: usize = 10;

/// The days a custom range can reach back.
pub(crate) const DAYS: RangeInclusive<u16> = 1..=365;
const DEFAULT_DAYS: u16 = 14;

/// A day, in seconds.
const DAY: f64 = 86_400.0;

/// How far back the lines reach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Range {
    Day,
    #[default]
    Week,
    Month,
    Quarter,
    /// As many days as the settings' `days`.
    Custom,
}

impl Range {
    /// Every range, shortest first, the custom one last.
    pub const ALL: [Self; 5] = [
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Custom,
    ];

    /// What settings save for it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Day => "1d",
            Self::Week => "1w",
            Self::Month => "1m",
            Self::Quarter => "3m",
            Self::Custom => "custom",
        }
    }

    /// What its button and its select show.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Day => "1D",
            Self::Week => "1W",
            Self::Month => "1M",
            Self::Quarter => "3M",
            Self::Custom => "Custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|range| range.id() == id)
    }
}

impl Serialize for Range {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

/// How the markets are compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Compared {
    /// A line each: its change since a start they share.
    #[default]
    Lines,
    /// A dot each: how strong it is against the benchmark, and whether it is
    /// getting stronger ([`rotation`]).
    Rotation,
}

impl Choice for Compared {
    const ALL: &'static [Self] = &[Self::Lines, Self::Rotation];

    fn id(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Rotation => "rotation",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Lines => "% change",
            Self::Rotation => "Rotation",
        }
    }
}

/// The view, as the plot's badge and the panel's row pick it.
pub(super) const VIEW: Offer<RelativePerformanceSettings, Compared> = Offer {
    name: "View",
    choices: Compared::ALL,
    read: RelativePerformanceSettings::view,
    write: RelativePerformanceSettings::with_view,
};

/// Bybit's linear USDT perpetual of `base`, as
/// [`MarketSelection::bybit_btc_usdt`] writes BTC's.
fn bybit_perp(base: &str) -> MarketSelection {
    MarketSelection {
        symbol: format!("{base}/USDT"),
        base: base.to_owned(),
        request_symbol: format!("{base}/USDT:USDT"),
        exchange_symbol: format!("{base}USDT"),
        ..MarketSelection::bybit_btc_usdt()
    }
}

/// The markets compared until told otherwise.
fn default_markets() -> Vec<MarketSelection> {
    ["BTC", "ETH", "SOL"].into_iter().map(bybit_perp).collect()
}

/// Why a change to the markets was not made, which the widget says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The market is compared already.
    Duplicate,
    /// The widget compares [`MAX_MARKETS`] already.
    Full,
    /// The widget compares no more than [`MIN_MARKETS`].
    Few,
    /// The market to change is no longer compared.
    Gone,
}

impl Refused {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Duplicate => "Market already compared.",
            Self::Full => "At most 10 markets are compared.",
            Self::Few => "At least 2 markets are compared.",
            Self::Gone => "That market is no longer compared.",
        }
    }
}

/// A market compared, with its link color if it has one.
pub(crate) type Tagged = (MarketSelection, Option<LinkColor>);

/// One Relative Performance's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct RelativePerformanceSettings {
    /// The markets compared, each once, [`MIN_MARKETS`] to [`MAX_MARKETS`]
    /// of them; `None` is the default ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<MarketSelection>>,
    /// Each market's link color, in the markets' order, as far as the last
    /// market that has one; `None` while none has.
    #[serde(
        rename = "lineLinks",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_tags"
    )]
    tags: Option<Vec<Option<LinkColor>>>,
    /// `None` is a week.
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<Range>,
    /// How many days the custom range reaches back; `None` is the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    days: Option<u16>,
    /// `None` is lines.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    view: Option<Compared>,
    /// The market a rotation is measured against, one of the markets
    /// compared; `None` is the default one.
    #[serde(skip_serializing_if = "Option::is_none")]
    benchmark: Option<Box<MarketSelection>>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
    /// The link color whose picks the widget takes.
    #[serde(flatten)]
    link: WidgetLink,
}

/// The markets' link colors as they are saved: each one's id, `""` for a
/// market with none.
fn save_tags<S: Serializer>(
    tags: &Option<Vec<Option<LinkColor>>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(
        tags.iter()
            .flatten()
            .map(|tag| tag.map_or("", LinkColor::id)),
    )
}

/// A saved count: a finite number, held to what a `u16` holds.
fn count(value: Option<&Value>) -> Option<u16> {
    let number = value?.as_f64().filter(|number| number.is_finite())?;
    // `as` saturates.
    Some(number.round().max(0.0) as u16)
}

impl From<Value> for RelativePerformanceSettings {
    fn from(value: Value) -> Self {
        let view = choice::read(&value, "view", Compared::default());
        let Value::Object(members) = value else {
            return Self::default();
        };
        // A color is saved by its market's place in the list as it was
        // saved, so it is read with the entry there.
        let tags = members.get("lineLinks").and_then(Value::as_array);
        let tag = |at: usize| {
            tags.and_then(|tags| tags.get(at))
                .and_then(Value::as_str)
                .and_then(LinkColor::from_id)
        };
        let lines: Vec<Tagged> = match members.get("markets") {
            Some(Value::Array(list)) => list
                .iter()
                .enumerate()
                .filter_map(|(at, saved)| Some((MarketSelection::from_value(saved)?, tag(at))))
                .collect(),
            _ => default_markets()
                .into_iter()
                .enumerate()
                .map(|(at, market)| (market, tag(at)))
                .collect(),
        };
        let range = members
            .get("range")
            .and_then(Value::as_str)
            .and_then(|id| Range::from_id(id.trim()))
            .unwrap_or_default();
        let benchmark = members
            .get("benchmark")
            .and_then(MarketSelection::from_value)
            .map(|market| market.identity());
        let compared = Self::default().with_lines(lines);
        let compared = match benchmark {
            Some(key) => compared.with_benchmark(&key),
            None => compared,
        };
        compared
            .with_view(view)
            .with_range(range)
            .with_days(count(members.get("days")).unwrap_or(DEFAULT_DAYS))
            .with_grid(
                members
                    .get("showGrid")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
            .with_link(WidgetLink::read(&members).color)
    }
}

impl RelativePerformanceSettings {
    /// The markets compared, in order: [`MIN_MARKETS`] to [`MAX_MARKETS`]
    /// of them, each once.
    pub fn markets(&self) -> Vec<MarketSelection> {
        self.markets.clone().unwrap_or_else(default_markets)
    }

    /// The markets compared, each with its link color if it has one.
    pub fn lines(&self) -> Vec<Tagged> {
        let tags = self.tags.as_deref().unwrap_or_default();
        self.markets()
            .into_iter()
            .enumerate()
            .map(|(at, market)| (market, tags.get(at).copied().flatten()))
            .collect()
    }

    /// These settings comparing `lines`, with the bounds every list of
    /// markets is held to: each market once (the first kept, with its
    /// color), the first [`MAX_MARKETS`] of them, filled up to
    /// [`MIN_MARKETS`] from the default ones, and each color one market's
    /// (the first that has it).
    fn with_lines(mut self, lines: Vec<Tagged>) -> Self {
        let mut seen = HashSet::new();
        let mut kept: Vec<(MarketKey, MarketSelection, Option<LinkColor>)> = lines
            .into_iter()
            .map(|(market, tag)| (market.identity(), market, tag))
            .filter(|(key, _, _)| seen.insert(key.clone()))
            .take(MAX_MARKETS)
            .collect();
        for market in default_markets() {
            if kept.len() >= MIN_MARKETS {
                break;
            }
            let key = market.identity();
            if seen.insert(key.clone()) {
                kept.push((key, market, None));
            }
        }
        let mut used = HashSet::new();
        let (markets, mut tags): (Vec<MarketSelection>, Vec<Option<LinkColor>>) = kept
            .into_iter()
            .map(|(_, market, tag)| (market, tag.filter(|color| used.insert(*color))))
            .unzip();
        while tags.last() == Some(&None) {
            tags.pop();
        }
        self.markets = (markets != default_markets()).then_some(markets);
        self.tags = (!tags.is_empty()).then_some(tags);
        self.benchmark = self
            .benchmark
            .take()
            .filter(|market| seen.contains(&market.identity()));
        self
    }

    /// These settings comparing `markets`, within the bounds
    /// ([`Self::with_lines`]): each once, [`MIN_MARKETS`] to
    /// [`MAX_MARKETS`] of them. A market compared before keeps its link
    /// color.
    pub fn with_markets(self, markets: Vec<MarketSelection>) -> Self {
        let before: Vec<(MarketKey, Option<LinkColor>)> = self
            .lines()
            .into_iter()
            .map(|(market, tag)| (market.identity(), tag))
            .collect();
        let lines = markets
            .into_iter()
            .map(|market| {
                let key = market.identity();
                let tag = before
                    .iter()
                    .find(|(kept, _)| *kept == key)
                    .and_then(|(_, tag)| *tag);
                (market, tag)
            })
            .collect();
        self.with_lines(lines)
    }

    /// Where the market `key` names is among `lines`.
    fn position(lines: &[Tagged], key: &MarketKey) -> Option<usize> {
        lines.iter().position(|(kept, _)| kept.identity() == *key)
    }

    /// These settings with `market` compared last.
    pub fn adding(self, market: MarketSelection) -> Result<Self, Refused> {
        let lines = self.lines();
        if Self::position(&lines, &market.identity()).is_some() {
            return Err(Refused::Duplicate);
        }
        if lines.len() >= MAX_MARKETS {
            return Err(Refused::Full);
        }
        let mut markets = self.markets();
        markets.push(market);
        Ok(self.with_markets(markets))
    }

    /// These settings with `market` in place of the market `replaced`
    /// names, in its link color.
    pub fn replacing(self, replaced: &MarketKey, market: MarketSelection) -> Result<Self, Refused> {
        let mut lines = self.lines();
        let at = Self::position(&lines, replaced).ok_or(Refused::Gone)?;
        let picked = market.identity();
        if picked == *replaced {
            return Ok(self);
        }
        if Self::position(&lines, &picked).is_some() {
            return Err(Refused::Duplicate);
        }
        lines[at].0 = market;
        Ok(self.with_lines(lines))
    }

    /// These settings without the market `key` names, while more than
    /// [`MIN_MARKETS`] are compared.
    pub fn without(self, key: &MarketKey) -> Result<Self, Refused> {
        let mut markets = self.markets();
        let Some(at) = markets.iter().position(|kept| kept.identity() == *key) else {
            return Ok(self);
        };
        if markets.len() <= MIN_MARKETS {
            return Err(Refused::Few);
        }
        markets.remove(at);
        Ok(self.with_markets(markets))
    }

    /// The link color of the market `key` names, if it is compared and has
    /// one.
    pub fn line_link(&self, key: &MarketKey) -> Option<LinkColor> {
        let lines = self.lines();
        lines[Self::position(&lines, key)?].1
    }

    /// The market that has the link color `color`, if any has.
    pub fn linked(&self, color: LinkColor) -> Option<MarketSelection> {
        self.lines()
            .into_iter()
            .find(|(_, tag)| *tag == Some(color))
            .map(|(market, _)| market)
    }

    /// These settings with the market `key` names in the link color
    /// `color` (`None`: in none). A color is one market's: the market that
    /// had it has none after.
    pub fn with_line_link(self, key: &MarketKey, color: Option<LinkColor>) -> Self {
        let mut lines = self.lines();
        let Some(at) = Self::position(&lines, key) else {
            return self;
        };
        Self::tag(&mut lines, at, color);
        self.with_lines(lines)
    }

    /// Gives the market at `at` the color `color`, taking it from the
    /// market that had it.
    fn tag(lines: &mut [Tagged], at: usize, color: Option<LinkColor>) {
        if color.is_some() {
            for (_, tag) in lines.iter_mut() {
                if *tag == color {
                    *tag = None;
                }
            }
        }
        lines[at].1 = color;
    }

    /// How far back the lines reach.
    pub fn range(&self) -> Range {
        self.range.unwrap_or_default()
    }

    pub fn with_range(mut self, range: Range) -> Self {
        self.range = (range != Range::default()).then_some(range);
        self
    }

    /// How many days the custom range reaches back.
    pub fn days(&self) -> u16 {
        self.days.unwrap_or(DEFAULT_DAYS)
    }

    pub fn with_days(mut self, days: u16) -> Self {
        let days = days.clamp(*DAYS.start(), *DAYS.end());
        self.days = (days != DEFAULT_DAYS).then_some(days);
        self
    }

    /// How many days the range reaches back: a month is 30, three are 90.
    pub fn span_days(&self) -> u16 {
        match self.range() {
            Range::Day => 1,
            Range::Week => 7,
            Range::Month => 30,
            Range::Quarter => 90,
            Range::Custom => self.days(),
        }
    }

    /// How far the range reaches back, in seconds.
    pub fn span_seconds(&self) -> f64 {
        f64::from(self.span_days()) * DAY
    }

    /// The candles the range is made of: a line's
    /// ([`performance::timeframe_for`]) or a rotation's
    /// ([`rotation::timeframe_for`]).
    pub fn timeframe(&self) -> Timeframe {
        match self.view() {
            Compared::Lines => performance::timeframe_for(self.span_seconds()),
            Compared::Rotation => rotation::timeframe_for(self.span_days()),
        }
    }

    /// How the markets are compared.
    pub fn view(&self) -> Compared {
        self.view.unwrap_or_default()
    }

    pub fn with_view(mut self, view: Compared) -> Self {
        self.view = choice::kept(view, Compared::default());
        self
    }

    /// Which of [`Self::markets`] a rotation is measured against: the one
    /// chosen, else the first BTC market, else the first.
    pub fn benchmark(&self) -> usize {
        let markets = self.markets();
        let chosen = self.benchmark.as_ref().and_then(|chosen| {
            let key = chosen.identity();
            markets.iter().position(|market| market.identity() == key)
        });
        chosen.unwrap_or_else(|| Self::usual_benchmark(&markets))
    }

    fn usual_benchmark(markets: &[MarketSelection]) -> usize {
        let btc = |market: &MarketSelection| market.base.eq_ignore_ascii_case("BTC");
        markets.iter().position(btc).unwrap_or(0)
    }

    /// These settings measuring a rotation against the market `key` names,
    /// if it is compared.
    pub fn with_benchmark(mut self, key: &MarketKey) -> Self {
        let mut markets = self.markets();
        if let Some(at) = markets.iter().position(|market| market.identity() == *key) {
            let usual = at == Self::usual_benchmark(&markets);
            self.benchmark = (!usual).then(|| Box::new(markets.swap_remove(at)));
        }
        self
    }

    /// Whether the plot draws its grid.
    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }

    /// The link color whose picks the widget takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color). The
    /// markets keep the colors they have.
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings comparing `market`, which the widget's link color
    /// was sent: it takes the place of the market that has that color (of
    /// the first market while none has), and has the color after. A market
    /// compared already keeps its place and is given the color.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let color = self.link();
        let mut lines = self.lines();
        let at = match Self::position(&lines, &market.identity()) {
            Some(compared) => compared,
            None => {
                let at = color
                    .and_then(|color| lines.iter().position(|(_, tag)| *tag == Some(color)))
                    .unwrap_or(0);
                // Never empty: a list of markets is filled up to the
                // fewest compared.
                match lines.get_mut(at) {
                    Some(line) => line.0 = market,
                    None => lines.push((market, None)),
                }
                at
            }
        };
        if color.is_some() {
            Self::tag(&mut lines, at, color);
        }
        self.with_lines(lines)
    }
}
