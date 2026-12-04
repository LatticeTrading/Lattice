//! The Market Data's settings, saved in its tab's record under the names
//! the Chart saves its own by: `market` (the market shown) and `linkColor`
//! (the link color whose picks it takes, `""` for none).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual, linked to blue) and read leniently: an unreadable
//! market or a member of the wrong type reads as its default, and a link
//! color Lattice does not know as the default one.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{data::ferris::MarketSelection, link::LinkColor};

/// One Market Data widget's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct MarketDataSettings {
    /// The market shown; `None` is the default market. Boxed: a selection
    /// is several times the size of other widgets' settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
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

impl From<Value> for MarketDataSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        Self::default()
            .with_market(members.get("market").and_then(MarketSelection::from_value))
            .with_link(match members.get("linkColor") {
                Some(Value::Null) => None,
                Some(Value::String(id)) if id.is_empty() => None,
                Some(Value::String(id)) => LinkColor::from_id(id).or(Some(LinkColor::DEFAULT)),
                _ => Some(LinkColor::DEFAULT),
            })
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
        self.link.unwrap_or(Some(LinkColor::DEFAULT))
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link = (color != Some(LinkColor::DEFAULT)).then_some(color);
        self
    }

    /// These settings showing `market`, which the widget's link color was
    /// sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_market(Some(market))
    }
}
