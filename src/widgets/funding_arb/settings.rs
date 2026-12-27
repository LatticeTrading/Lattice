//! The Funding Arb Finder's settings, saved in its tab's record: `feeBps`
//! (the user's own total for opening and closing both legs, in basis points
//! of the position), `sizeUsd` (what each leg is opened with), `holdDays`
//! (how long a pair is held, which its cost is spread over), `minVolume`
//! (the least a leg trades a day, in dollars, or `off`), `maxGap` (how far
//! apart the two mark prices may be, in basis points), `excludedVenues` (the
//! exchanges left out), `assets` (the base assets shown; none is every
//! asset), `pairs` (`perp`, `spot` or `both`: what the long leg can be),
//! `selectedAsset` (the row picked), `rankBy` (`net`, `paid7d` or
//! `paid30d`), `showPaid7d` and `showPaid30d` (whether those columns show),
//! `columnOrder` ([`ColumnOrder`]) and `linkColor` (the link color the pane
//! header's link button names).
//!
//! Each is left out of the saved form while it holds its default (each
//! exchange's own fees, 10,000 dollars a leg over 30 days, a million traded a
//! day, 500 basis points, two perpetuals, every exchange, every asset, no row picked, ranked
//! by net, every column where it starts, linked to the default color), and read leniently: a number outside its range is
//! the nearest in it, a member of the wrong type its default, an entry of a
//! list that is no name dropped and a repeated one kept once. The assets
//! are read from a list or from one text of names apart by commas.

use std::ops::RangeInclusive;

use serde::Serialize;
use serde_json::Value;

use super::calc::{Pairs, RankBy, Terms, Window, asset_of};
use crate::{
    data::ferris::{Filed, MarketSelection, coin::unit_name},
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{Choice, Offer, kept, read, save},
        table::columns::{Arranging, ColumnOrder},
    },
};

/// The round-trip fee a pair can be costed with, in basis points.
pub(super) const FEE_BPS: RangeInclusive<u16> = 0..=1_000;
/// What a total of one's own starts at: four taker fills at five basis
/// points each.
pub(super) const OWN_FEE_BPS: u16 = 20;
/// How many days a pair can be held.
pub(super) const HOLD_DAYS: RangeInclusive<u16> = 1..=365;
pub(super) const DEFAULT_HOLD_DAYS: u16 = 30;
/// How far apart a pair's mark prices can be allowed to be, in basis points.
pub(super) const GAP_BPS: RangeInclusive<u16> = 10..=10_000;
pub(super) const DEFAULT_GAP_BPS: u16 = 500;
/// The most assets a filter names.
const MAX_ASSETS: usize = 50;

/// Whose fees a pair is costed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FeeSource {
    /// What each exchange charges at its basic tier.
    Exchange,
    /// The user's own total.
    Own,
}

impl Choice for FeeSource {
    const ALL: &'static [Self] = &[Self::Exchange, Self::Own];

    fn id(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Own => "own",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Exchange => "Exchange rates",
            Self::Own => "My total",
        }
    }
}

/// What each leg is opened with: the sizes Ferris reads a book for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LegSize {
    K1,
    K5,
    #[default]
    K10,
    K25,
    K50,
    K100,
}

impl LegSize {
    pub const fn usd(self) -> u32 {
        match self {
            Self::K1 => 1_000,
            Self::K5 => 5_000,
            Self::K10 => 10_000,
            Self::K25 => 25_000,
            Self::K50 => 50_000,
            Self::K100 => 100_000,
        }
    }
}

impl Choice for LegSize {
    const ALL: &'static [Self] = &[
        Self::K1,
        Self::K5,
        Self::K10,
        Self::K25,
        Self::K50,
        Self::K100,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::K1 => "1000",
            Self::K5 => "5000",
            Self::K10 => "10000",
            Self::K25 => "25000",
            Self::K50 => "50000",
            Self::K100 => "100000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::K1 => "$1k",
            Self::K5 => "$5k",
            Self::K10 => "$10k",
            Self::K25 => "$25k",
            Self::K50 => "$50k",
            Self::K100 => "$100k",
        }
    }
}

/// The least a leg trades in 24 hours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MinVolume {
    Off,
    K100,
    #[default]
    M1,
    M10,
}

impl MinVolume {
    /// It in dollars; none is any market.
    pub const fn usd(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::K100 => Some(100_000),
            Self::M1 => Some(1_000_000),
            Self::M10 => Some(10_000_000),
        }
    }
}

impl Choice for MinVolume {
    const ALL: &'static [Self] = &[Self::Off, Self::K100, Self::M1, Self::M10];

    fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::K100 => "100000",
            Self::M1 => "1000000",
            Self::M10 => "10000000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::K100 => "$100k",
            Self::M1 => "$1M",
            Self::M10 => "$10M",
        }
    }
}

impl Choice for Pairs {
    const ALL: &'static [Self] = &[Self::Perp, Self::Spot, Self::Both];

    fn id(self) -> &'static str {
        match self {
            Self::Perp => "perp",
            Self::Spot => "spot",
            Self::Both => "both",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Perp => "Perp and perp",
            Self::Spot => "Spot and perp",
            Self::Both => "Both",
        }
    }
}

impl Choice for RankBy {
    const ALL: &'static [Self] = &[
        Self::Net,
        Self::Paid(Window::Week),
        Self::Paid(Window::Month),
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Net => "net",
            Self::Paid(Window::Week) => "paid7d",
            Self::Paid(Window::Month) => "paid30d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Net => Column::Net.label(),
            Self::Paid(window) => Column::Paid(window).label(),
        }
    }
}

/// A side of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Side {
    Long,
    Short,
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Column {
    Asset,
    Venue(Side),
    Rate(Side),
    Spread,
    Cost,
    Net,
    Paid(Window),
    Gap,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Asset,
        Self::Venue(Side::Long),
        Self::Rate(Side::Long),
        Self::Venue(Side::Short),
        Self::Rate(Side::Short),
        Self::Spread,
        Self::Cost,
        Self::Net,
        Self::Paid(Window::Week),
        Self::Paid(Window::Month),
        Self::Gap,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Venue(Side::Long) => "longOn",
            Self::Rate(Side::Long) => "longApr",
            Self::Venue(Side::Short) => "shortOn",
            Self::Rate(Side::Short) => "shortApr",
            Self::Spread => "spread",
            Self::Cost => "cost",
            Self::Net => "net",
            Self::Paid(Window::Week) => "paid7d",
            Self::Paid(Window::Month) => "paid30d",
            Self::Gap => "gap",
        }
    }

    /// Its title.
    fn label(self) -> &'static str {
        match self {
            Self::Asset => "Asset",
            Self::Venue(Side::Long) => "Long on",
            Self::Rate(Side::Long) => "Long APR",
            Self::Venue(Side::Short) => "Short on",
            Self::Rate(Side::Short) => "Short APR",
            Self::Spread => "Spread APR",
            Self::Cost => "Cost (bps)",
            Self::Net => "Net APR",
            Self::Paid(Window::Week) => "Paid 7D",
            Self::Paid(Window::Month) => "Paid 30D",
            Self::Gap => "Mark gap (bps)",
        }
    }
}

/// The table's columns, which their titles move.
pub(super) const ARRANGING: Arranging<FundingArbSettings, Column> = Arranging {
    shown: FundingArbSettings::columns,
    order: |settings| &settings.order,
    with_order: |settings, order| FundingArbSettings { order, ..settings },
};

/// What the panel offers of each.
pub(super) const PAIRS: Offer<FundingArbSettings, Pairs> = Offer {
    name: "Pairs",
    choices: Pairs::ALL,
    read: FundingArbSettings::pairs,
    write: FundingArbSettings::with_pairs,
};
pub(super) const RANK_BY: Offer<FundingArbSettings, RankBy> = Offer {
    name: "Rank by",
    choices: RankBy::ALL,
    read: FundingArbSettings::rank_by,
    write: FundingArbSettings::with_rank_by,
};
pub(super) const FEES: Offer<FundingArbSettings, FeeSource> = Offer {
    name: "Fees",
    choices: FeeSource::ALL,
    read: FundingArbSettings::fee_source,
    write: FundingArbSettings::with_fee_source,
};
pub(super) const SIZE: Offer<FundingArbSettings, LegSize> = Offer {
    name: "Size",
    choices: LegSize::ALL,
    read: FundingArbSettings::size,
    write: FundingArbSettings::with_size,
};
pub(super) const MIN_VOLUME: Offer<FundingArbSettings, MinVolume> = Offer {
    name: "Minimum volume",
    choices: MinVolume::ALL,
    read: FundingArbSettings::min_volume,
    write: FundingArbSettings::with_min_volume,
};

/// One Funding Arb Finder's settings. Every member is empty while it holds
/// its default, which is what leaves it out of the saved form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FundingArbSettings {
    /// The user's own total; none is each exchange's own fees.
    #[serde(rename = "feeBps", skip_serializing_if = "Option::is_none")]
    own_fee_bps: Option<u16>,
    #[serde(
        rename = "sizeUsd",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    size: Option<LegSize>,
    #[serde(rename = "holdDays", skip_serializing_if = "Option::is_none")]
    hold_days: Option<u16>,
    #[serde(
        rename = "minVolume",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    min_volume: Option<MinVolume>,
    #[serde(rename = "maxGap", skip_serializing_if = "Option::is_none")]
    max_gap_bps: Option<u16>,
    /// The exchanges left out: their ids, lower case, each once, sorted.
    #[serde(rename = "excludedVenues", skip_serializing_if = "Vec::is_empty")]
    excluded: Vec<String>,
    /// The base assets shown, upper case, each once, in the order they
    /// were named; none is every asset.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    assets: Vec<String>,
    /// The asset whose row is picked, upper case.
    #[serde(rename = "selectedAsset", skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
    #[serde(serialize_with = "save", skip_serializing_if = "Option::is_none")]
    pairs: Option<Pairs>,
    #[serde(
        rename = "rankBy",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    rank_by: Option<RankBy>,
    /// Whether each column of what pairs paid shows: `None` while it does.
    #[serde(rename = "showPaid7d", skip_serializing_if = "Option::is_none")]
    paid_week: Option<bool>,
    #[serde(rename = "showPaid30d", skip_serializing_if = "Option::is_none")]
    paid_month: Option<bool>,
    /// Every column's place.
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    /// The link color the widget is linked to.
    #[serde(flatten)]
    link: WidgetLink,
}

/// The whole number a saved member holds, as near as `range` has one; none
/// when it is no number.
fn whole(value: Option<&Value>, range: &RangeInclusive<u16>) -> Option<u16> {
    let number = value?.as_f64().filter(|number| number.is_finite())?;
    let (least, most) = (f64::from(*range.start()), f64::from(*range.end()));
    // `as` saturates.
    Some(number.round().clamp(least, most) as u16)
}

/// The names a saved list holds, the entries that are no text dropped.
fn names(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

impl From<Value> for FundingArbSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default()
            .with_size(read(&value, "sizeUsd", LegSize::default()))
            .with_min_volume(read(&value, "minVolume", MinVolume::default()))
            .with_pairs(read(&value, "pairs", Pairs::default()))
            .with_rank_by(read(&value, "rankBy", RankBy::default()));
        let Value::Object(members) = value else {
            return settings;
        };
        if let Some(fee) = whole(members.get("feeBps"), &FEE_BPS) {
            settings = settings.with_own_fee_bps(fee);
        }
        if let Some(days) = whole(members.get("holdDays"), &HOLD_DAYS) {
            settings = settings.with_hold_days(days);
        }
        if let Some(gap) = whole(members.get("maxGap"), &GAP_BPS) {
            settings = settings.with_max_gap_bps(gap);
        }
        for exchange in names(members.get("excludedVenues")) {
            settings = settings.with_venue(&exchange, false);
        }
        settings = match members.get("assets") {
            Some(Value::String(typed)) => settings.with_assets_text(typed),
            listed => settings.with_assets(names(listed)),
        };
        for (window, name) in [(Window::Week, "showPaid7d"), (Window::Month, "showPaid30d")] {
            let on = members.get(name).and_then(Value::as_bool).unwrap_or(true);
            settings = settings.with_paid(window, on);
        }
        settings.order = ColumnOrder::read(&members);
        let selected = members.get("selectedAsset").and_then(Value::as_str);
        settings
            .with_selected(selected)
            .with_link(WidgetLink::read(&members).color)
    }
}

impl FundingArbSettings {
    /// The user's own total for the fees of opening and closing both legs,
    /// in basis points of the position; none is each exchange's own fees.
    pub fn own_fee_bps(&self) -> Option<u16> {
        self.own_fee_bps
    }

    pub(super) fn fee_source(&self) -> FeeSource {
        match self.own_fee_bps {
            Some(_) => FeeSource::Own,
            None => FeeSource::Exchange,
        }
    }

    /// What each leg is opened with.
    pub(super) fn size(&self) -> LegSize {
        self.size.unwrap_or_default()
    }

    /// The least a leg trades a day.
    pub(super) fn min_volume(&self) -> MinVolume {
        self.min_volume.unwrap_or_default()
    }

    /// How far apart a pair's mark prices may be, in basis points.
    pub fn max_gap_bps(&self) -> u16 {
        self.max_gap_bps.unwrap_or(DEFAULT_GAP_BPS)
    }

    /// How many days a pair is held.
    pub fn hold_days(&self) -> u16 {
        self.hold_days.unwrap_or(DEFAULT_HOLD_DAYS)
    }

    /// What pairs are looked for and costed by.
    pub(super) fn terms(&self) -> Terms {
        Terms {
            own_fee_bps: self.own_fee_bps(),
            size_usd: self.size().usd(),
            hold_days: self.hold_days(),
            min_volume_usd: self.min_volume().usd(),
            max_gap_bps: self.max_gap_bps(),
            rank_by: self.rank_by(),
            pairs: self.pairs(),
        }
    }

    /// What the long leg can be.
    pub(super) fn pairs(&self) -> Pairs {
        self.pairs.unwrap_or_default()
    }

    pub(super) fn rank_by(&self) -> RankBy {
        self.rank_by.unwrap_or_default()
    }

    /// Whether the column of what pairs paid over `window` shows.
    pub(super) fn shows_paid(&self, window: Window) -> bool {
        let saved = match window {
            Window::Week => self.paid_week,
            Window::Month => self.paid_month,
        };
        saved.unwrap_or(true)
    }

    /// Whether anything shown is worked out from what the markets paid: a
    /// column, the ranking, or what is said of the row picked.
    pub(super) fn wants_paid(&self) -> bool {
        self.rank_by() != RankBy::Net
            || self.selected.is_some()
            || Window::ALL
                .into_iter()
                .any(|window| self.shows_paid(window))
    }

    /// The columns shown, in order.
    fn columns(&self) -> Vec<Column> {
        self.order.arranged(|column| match column {
            Column::Paid(window) => self.shows_paid(window),
            _ => true,
        })
    }

    /// The exchanges left out, by id.
    pub fn excluded(&self) -> &[String] {
        &self.excluded
    }

    /// The base assets shown; none is every asset.
    pub fn assets(&self) -> &[String] {
        &self.assets
    }

    /// The assets as their field shows them: `BTC, ETH`.
    pub fn assets_text(&self) -> String {
        self.assets.join(", ")
    }

    /// The asset whose row is picked, if any.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// The link color the widget is linked to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings with a total of the user's own for a pair's fees,
    /// `fee` basis points as near as the range has it.
    pub fn with_own_fee_bps(mut self, fee: u16) -> Self {
        self.own_fee_bps = Some(fee.clamp(*FEE_BPS.start(), *FEE_BPS.end()));
        self
    }

    /// These settings with the fees of `source`; the user's own total starts
    /// at [`OWN_FEE_BPS`].
    pub(super) fn with_fee_source(mut self, source: FeeSource) -> Self {
        self.own_fee_bps = match source {
            FeeSource::Exchange => None,
            FeeSource::Own => self.own_fee_bps.or(Some(OWN_FEE_BPS)),
        };
        self
    }

    /// These settings with `size` a leg.
    pub(super) fn with_size(mut self, size: LegSize) -> Self {
        self.size = kept(size, LegSize::default());
        self
    }

    /// These settings with legs that trade at least `volume`.
    pub(super) fn with_min_volume(mut self, volume: MinVolume) -> Self {
        self.min_volume = kept(volume, MinVolume::default());
        self
    }

    /// These settings with pairs marked no further apart than `gap` basis
    /// points, as near as the range has it.
    pub fn with_max_gap_bps(mut self, gap: u16) -> Self {
        let gap = gap.clamp(*GAP_BPS.start(), *GAP_BPS.end());
        self.max_gap_bps = (gap != DEFAULT_GAP_BPS).then_some(gap);
        self
    }

    /// These settings holding a pair `days` days, as near as the range has
    /// it.
    pub fn with_hold_days(mut self, days: u16) -> Self {
        let days = days.clamp(*HOLD_DAYS.start(), *HOLD_DAYS.end());
        self.hold_days = (days != DEFAULT_HOLD_DAYS).then_some(days);
        self
    }

    /// These settings with the long legs `pairs` names.
    pub(super) fn with_pairs(mut self, pairs: Pairs) -> Self {
        self.pairs = kept(pairs, Pairs::default());
        self
    }

    /// These settings with pairs ranked by `rank_by`.
    pub(super) fn with_rank_by(mut self, rank_by: RankBy) -> Self {
        self.rank_by = kept(rank_by, RankBy::default());
        self
    }

    /// These settings with the column of what pairs paid over `window` shown
    /// or hidden.
    pub(super) fn with_paid(mut self, window: Window, on: bool) -> Self {
        let saved = (!on).then_some(false);
        match window {
            Window::Week => self.paid_week = saved,
            Window::Month => self.paid_month = saved,
        }
        self
    }

    /// These settings with `exchange` taken in (`on`) or left out; an
    /// empty id changes nothing.
    pub fn with_venue(mut self, exchange: &str, on: bool) -> Self {
        let exchange = exchange.trim().to_ascii_lowercase();
        if exchange.is_empty() {
            return self;
        }
        self.excluded.retain(|kept| *kept != exchange);
        if !on {
            self.excluded.push(exchange);
            self.excluded.sort();
        }
        self
    }

    /// These settings showing `assets` alone (each once, the first
    /// [`MAX_ASSETS`]); none shows every asset.
    pub fn with_assets(mut self, assets: Vec<String>) -> Self {
        let mut kept: Vec<String> = Vec::new();
        for asset in assets.iter().map(|asset| asset_of(asset).into_owned()) {
            if !asset.is_empty() && !kept.contains(&asset) && kept.len() < MAX_ASSETS {
                kept.push(asset);
            }
        }
        self.assets = kept;
        self
    }

    /// These settings showing the assets `typed` names, apart by commas,
    /// semicolons or spaces.
    pub fn with_assets_text(self, typed: &str) -> Self {
        let named = typed
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::to_owned)
            .collect();
        self.with_assets(named)
    }

    /// These settings with `asset`'s row picked, or none.
    pub fn with_selected(mut self, asset: Option<&str>) -> Self {
        self.selected = asset
            .map(|asset| asset_of(asset).into_owned())
            .filter(|asset| !asset.is_empty());
        self
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings once a market was sent to the widget's link color:
    /// the row of its base asset is picked. The table shows every asset's
    /// best pair, so a linked market names a row and replaces nothing.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        // What it is filed as is not said: the board knows it by either name.
        let native = market.exchange_market_id.as_deref();
        let native = native.or(Some(market.exchange_symbol.as_str()));
        self.with_selected(Some(unit_name(
            &market.exchange,
            native,
            &market.base,
            Filed::Unsaid,
        )))
    }
}
