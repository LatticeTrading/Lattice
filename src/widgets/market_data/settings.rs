//! The Market Data's settings, saved in its tab's record under the names
//! the Chart saves its own by: `market` (the market shown) and `linkColor`
//! (the link color whose picks it takes, `""` for none).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual, linked to blue) and read leniently: an unreadable
//! market or a member of the wrong type reads as its default, and a link
//! color Lattice does not know as the default one.

use serde::Serialize;
use serde_json::Value;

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
}

impl From<Value> for MarketDataSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        Self::default()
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
