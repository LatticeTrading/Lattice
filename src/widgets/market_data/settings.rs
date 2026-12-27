//! The Market Data's settings, saved in its tab's record under the names
//! the Chart saves its own by: `market` (the market shown) and `linkColor`
//! (the link color whose picks it takes, `""` for none); and `details`, the
//! blocks of the contract's details shown, by their ids and in order (none
//! while left out).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual, linked to blue) and read leniently: an unreadable
//! market or a member of the wrong type reads as its default, and a link
//! color Lattice does not know as the default one.

use serde::Serialize;
use serde_json::Value;

use super::details::Detail;
use crate::{
    data::ferris::MarketSelection,
    link::{LinkColor, WidgetLink},
};

/// One Market Data widget's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct MarketDataSettings {
    /// The market shown; `None` is the default market. Boxed: a selection
    /// is several times the size of other widgets' settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
    /// The link color whose picks the widget takes.
    #[serde(flatten)]
    link: WidgetLink,
    /// The contract's details shown under the statistics, in order.
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "by_id")]
    details: Vec<Detail>,
}

fn by_id<S: serde::Serializer>(details: &[Detail], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(details.iter().map(|detail| detail.id()))
}

impl From<Value> for MarketDataSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        let details = members.get("details").and_then(Value::as_array);
        let details = details.into_iter().flatten();
        Self::default()
            .with_details(
                details
                    .filter_map(|detail| Detail::from_id(detail.as_str()?))
                    .collect(),
            )
            .with_market(members.get("market").and_then(MarketSelection::from_value))
            .with_link(WidgetLink::read(&members).color)
    }
}

impl MarketDataSettings {
    /// The market shown.
    pub fn market(&self) -> MarketSelection {
        self.market
            .as_deref()
            .cloned()
            .unwrap_or_else(MarketSelection::bybit_btc_usdt)
    }

    /// Whether a market was picked (the default one shows otherwise).
    pub fn has_market(&self) -> bool {
        self.market.is_some()
    }

    /// These settings showing `market` (`None`: the default market). The
    /// default market picked is the default: it saves nothing.
    pub fn with_market(mut self, market: Option<MarketSelection>) -> Self {
        self.market = market
            .filter(|market| *market != MarketSelection::bybit_btc_usdt())
            .map(Box::new);
        self
    }

    /// The contract's details shown, in order.
    pub fn details(&self) -> &[Detail] {
        &self.details
    }

    /// These settings showing `details`, each once.
    pub fn with_details(mut self, details: Vec<Detail>) -> Self {
        self.details.clear();
        for detail in details {
            if !self.details.contains(&detail) {
                self.details.push(detail);
            }
        }
        self
    }

    /// These settings with `detail` shown after the others, or no longer.
    pub fn toggling(self, detail: Detail) -> Self {
        let mut details = self.details.clone();
        match details.iter().position(|shown| *shown == detail) {
            Some(at) => {
                details.remove(at);
            }
            None => details.push(detail),
        }
        self.with_details(details)
    }

    /// These settings with `detail` a place up, or down.
    pub fn moving(self, detail: Detail, up: bool) -> Self {
        let mut details = self.details.clone();
        let from = details.iter().position(|shown| *shown == detail);
        let to = from.and_then(|at| if up { at.checked_sub(1) } else { Some(at + 1) });
        if let (Some(from), Some(to)) = (from, to)
            && to < details.len()
        {
            details.swap(from, to);
        }
        self.with_details(details)
    }

    /// The link color whose picks the widget takes, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings showing `market`, which the widget's link color was
    /// sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_market(Some(market))
    }
}
