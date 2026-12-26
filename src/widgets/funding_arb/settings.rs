//! The Funding Arb Finder's settings, saved in its tab's record: `feeBps`
//! (what opening and closing both legs costs, in basis points of the
//! position), `holdDays` (how long a pair is held, which that cost is
//! spread over), `excludedVenues` (the exchanges left out), `assets` (the
//! base assets shown; none is every asset), `selectedAsset` (the row
//! picked) and `linkColor` (the link color the pane header's link button
//! names).
//!
//! Each is left out of the saved form while it holds its default (20 basis
//! points over 30 days, every exchange, every asset, no row picked, linked
//! to the default color), and read leniently: a number outside its range is
//! the nearest in it, a member of the wrong type its default, an entry of a
//! list that is no name dropped and a repeated one kept once. The assets
//! are read from a list or from one text of names apart by commas.

use std::ops::RangeInclusive;

use serde::{Serialize, Serializer};
use serde_json::Value;

use super::calc::{Cost, asset_of};
use crate::{data::ferris::MarketSelection, link::LinkColor};

/// The round-trip fee a pair can be costed with, in basis points.
pub(super) const FEE_BPS: RangeInclusive<u16> = 0..=1_000;
/// Four taker fills at five basis points each.
pub(super) const DEFAULT_FEE_BPS: u16 = 20;
/// How many days a pair can be held.
pub(super) const HOLD_DAYS: RangeInclusive<u16> = 1..=365;
pub(super) const DEFAULT_HOLD_DAYS: u16 = 30;
/// The most assets a filter names.
const MAX_ASSETS: usize = 50;

/// One Funding Arb Finder's settings. Every member is empty while it holds
/// its default, which is what leaves it out of the saved form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FundingArbSettings {
    #[serde(rename = "feeBps", skip_serializing_if = "Option::is_none")]
    fee_bps: Option<u16>,
    #[serde(rename = "holdDays", skip_serializing_if = "Option::is_none")]
    hold_days: Option<u16>,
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
    /// The link color the widget is linked to: `None` is the default one
    /// ([`LinkColor::DEFAULT`]), `Some(None)` no color (saved as `""`, as
    /// the Chart saves it).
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
        let mut settings = Self::default();
        let Value::Object(members) = value else {
            return settings;
        };
        if let Some(fee) = whole(members.get("feeBps"), &FEE_BPS) {
            settings = settings.with_fee_bps(fee);
        }
        if let Some(days) = whole(members.get("holdDays"), &HOLD_DAYS) {
            settings = settings.with_hold_days(days);
        }
        for exchange in names(members.get("excludedVenues")) {
            settings = settings.with_venue(&exchange, false);
        }
        settings = match members.get("assets") {
            Some(Value::String(typed)) => settings.with_assets_text(typed),
            listed => settings.with_assets(names(listed)),
        };
        let selected = members.get("selectedAsset").and_then(Value::as_str);
        settings
            .with_selected(selected)
            .with_link(match members.get("linkColor") {
                Some(Value::Null) => None,
                Some(Value::String(id)) if id.is_empty() => None,
                Some(Value::String(id)) => LinkColor::from_id(id).or(Some(LinkColor::DEFAULT)),
                _ => Some(LinkColor::DEFAULT),
            })
    }
}

impl FundingArbSettings {
    /// What opening and closing both legs costs, in basis points of the
    /// position.
    pub fn fee_bps(&self) -> u16 {
        self.fee_bps.unwrap_or(DEFAULT_FEE_BPS)
    }

    /// How many days a pair is held.
    pub fn hold_days(&self) -> u16 {
        self.hold_days.unwrap_or(DEFAULT_HOLD_DAYS)
    }

    /// What a pair's spread is net of.
    pub(super) fn cost(&self) -> Cost {
        Cost {
            fee_bps: self.fee_bps(),
            hold_days: self.hold_days(),
        }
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
        self.link.unwrap_or(Some(LinkColor::DEFAULT))
    }

    /// These settings costing a pair `fee` basis points, as near as the
    /// range has it.
    pub fn with_fee_bps(mut self, fee: u16) -> Self {
        let fee = fee.clamp(*FEE_BPS.start(), *FEE_BPS.end());
        self.fee_bps = (fee != DEFAULT_FEE_BPS).then_some(fee);
        self
    }

    /// These settings holding a pair `days` days, as near as the range has
    /// it.
    pub fn with_hold_days(mut self, days: u16) -> Self {
        let days = days.clamp(*HOLD_DAYS.start(), *HOLD_DAYS.end());
        self.hold_days = (days != DEFAULT_HOLD_DAYS).then_some(days);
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
        self.link = (color != Some(LinkColor::DEFAULT)).then_some(color);
        self
    }

    /// These settings once a market was sent to the widget's link color:
    /// the row of its base asset is picked. The table shows every asset's
    /// best pair, so a linked market names a row and replaces nothing.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_selected(Some(&market.base))
    }
}
