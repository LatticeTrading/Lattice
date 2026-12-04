//! The Market Heatmap's settings, saved in its tab's record: `exchange`
//! (whose markets the map shows), `product` (`perp` or `future`), `sizeBy`
//! (what a tile's area measures: `volume` or `openInterest`), `count` (how
//! many markets, the largest first) and `linkColor` (the link color the
//! pane header's link button names).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! perpetuals, the 20 that trade most, linked to the default color), and
//! read leniently: a member of the wrong type, or naming what the widget
//! does not offer, reads as its default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::{MarketSelection, Product},
    link::LinkColor,
};

/// The exchange a new map shows: the app's default market's.
pub(crate) const DEFAULT_EXCHANGE: &str = "bybit";

/// The products a map can show, in the settings' order: the ones the
/// statistics the Market Screener polls cover.
pub(crate) const PRODUCTS: [Product; 2] = [Product::Perp, Product::Future];

/// How many markets a map can show, in the settings' order.
pub(crate) const COUNTS: [u16; 4] = [10, 20, 30, 50];
const DEFAULT_COUNT: u16 = 20;

/// A product's name in the settings and in what the widget says.
pub(crate) fn product_label(product: Product) -> &'static str {
    match product {
        Product::Future => "Futures",
        _ => "Perpetuals",
    }
}

/// What a tile's area measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Measure {
    /// What traded in the last 24 hours, in US dollars.
    #[default]
    Volume,
    /// The contracts open, in US dollars.
    OpenInterest,
}

impl Measure {
    /// Both, in the settings' order.
    pub const ALL: [Self; 2] = [Self::Volume, Self::OpenInterest];

    /// What settings save for it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::OpenInterest => "openInterest",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|measure| measure.id() == id)
    }

    /// Its name in the settings, and in a sentence.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Volume => "24h volume",
            Self::OpenInterest => "Open interest",
        }
    }

    /// Its name before a figure of it (`Vol $1.204B`).
    pub const fn short(self) -> &'static str {
        match self {
            Self::Volume => "Vol",
            Self::OpenInterest => "OI",
        }
    }
}

/// A Market Heatmap tab's settings. Every member is `None` while it holds
/// its default, which is what leaves it out of the saved form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeatmapSettings {
    /// The exchange id, lower case.
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    product: Option<Product>,
    #[serde(
        rename = "sizeBy",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_measure"
    )]
    measure: Option<Measure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<u16>,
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

fn save_measure<S: Serializer>(
    measure: &Option<Measure>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(measure.map_or("", Measure::id))
}

/// A link that is not the default one, as it is saved: its color's id, or
/// `""` for none.
fn save_link<S: Serializer>(
    link: &Option<Option<LinkColor>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(link.flatten().map_or("", LinkColor::id))
}

impl From<Value> for HeatmapSettings {
    fn from(value: Value) -> Self {
        let Value::Object(members) = value else {
            return Self::default();
        };
        let text = |name: &str| members.get(name).and_then(Value::as_str);
        Self::default()
            .with_exchange(text("exchange").unwrap_or(DEFAULT_EXCHANGE))
            .with_product(
                PRODUCTS
                    .into_iter()
                    .find(|product| Some(product.as_str()) == text("product"))
                    .unwrap_or(PRODUCTS[0]),
            )
            .with_measure(
                text("sizeBy")
                    .and_then(Measure::from_id)
                    .unwrap_or_default(),
            )
            .with_count(
                members
                    .get("count")
                    .and_then(Value::as_u64)
                    .and_then(|count| u16::try_from(count).ok())
                    .unwrap_or(DEFAULT_COUNT),
            )
            .with_link(match members.get("linkColor") {
                Some(Value::Null) => None,
                Some(Value::String(id)) if id.is_empty() => None,
                Some(Value::String(id)) => LinkColor::from_id(id).or(Some(LinkColor::DEFAULT)),
                _ => Some(LinkColor::DEFAULT),
            })
    }
}

impl HeatmapSettings {
    /// The exchange whose markets the map shows (its id, lower case).
    pub fn exchange(&self) -> &str {
        self.exchange.as_deref().unwrap_or(DEFAULT_EXCHANGE)
    }

    pub fn product(&self) -> Product {
        self.product.unwrap_or(PRODUCTS[0])
    }

    /// What a tile's area measures.
    pub fn measure(&self) -> Measure {
        self.measure.unwrap_or_default()
    }

    /// How many markets the map shows at most.
    pub fn count(&self) -> usize {
        usize::from(self.count.unwrap_or(DEFAULT_COUNT))
    }

    /// The link color the widget is linked to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.unwrap_or(Some(LinkColor::DEFAULT))
    }

    /// These settings showing `exchange`'s markets; an empty id is the
    /// default exchange's.
    pub fn with_exchange(mut self, exchange: &str) -> Self {
        let exchange = exchange.trim().to_ascii_lowercase();
        self.exchange = (!exchange.is_empty() && exchange != DEFAULT_EXCHANGE).then_some(exchange);
        self
    }

    /// These settings showing `product`; one the map cannot show is the
    /// default.
    pub fn with_product(mut self, product: Product) -> Self {
        self.product = (product != PRODUCTS[0] && PRODUCTS.contains(&product)).then_some(product);
        self
    }

    pub fn with_measure(mut self, measure: Measure) -> Self {
        self.measure = (measure != Measure::default()).then_some(measure);
        self
    }

    /// These settings showing `count` markets; a count the settings do not
    /// offer is the default.
    pub fn with_count(mut self, count: u16) -> Self {
        self.count = (count != DEFAULT_COUNT && COUNTS.contains(&count)).then_some(count);
        self
    }

    /// These settings linked to `color` (`None`: to no color).
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link = (color != Some(LinkColor::DEFAULT)).then_some(color);
        self
    }

    /// These settings once a market was sent to the widget's link color:
    /// as they were. A map shows an exchange's markets, not one of them, so
    /// it is where a linked market comes from and takes none.
    pub fn with_linked_market(self, _market: MarketSelection) -> Self {
        self
    }
}
