//! The screener's settings, saved in its tab's record (the old app's
//! `scope`, `visibleProducts`, `columns`, `columnOrder` and `columnWidths`
//! tab settings, under the same names), and `linkColor`, the link color its
//! markets are sent to, and `classes`, the classes of markets shown.
//!
//! Every member is optional and left out of the saved form while it holds
//! its default, so a tab nobody configured saves exactly as before settings
//! existed. Reading is lenient member by member: a member that is missing,
//! of the wrong type or names nothing known reads as its default (unknown
//! column ids are dropped, widths are clamped), so a damaged setting never
//! fails the workspace it is in.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::columns::Column;
use crate::{
    data::ferris::{AssetClass, Product},
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::Choice,
        table::columns::{Arranging, ColumnChoice, ColumnOrder},
    },
};

/// The products the screener can show, with their names in the settings.
/// Spot and options have their own metrics and get screeners of their own.
pub(super) const PRODUCT_CHOICES: [(Product, &str); 2] =
    [(Product::Perp, "Perps"), (Product::Future, "Futures")];

/// The classes of markets the screener can show.
impl Choice for AssetClass {
    const ALL: &'static [Self] = &[
        Self::Crypto,
        Self::Stock,
        Self::Index,
        Self::Commodity,
        Self::Fx,
        Self::PreIpo,
        Self::Rates,
    ];

    /// The API's name for it.
    fn id(self) -> &'static str {
        match self {
            Self::Crypto => "crypto",
            Self::Stock => "stock",
            Self::Index => "index",
            Self::Commodity => "commodity",
            Self::Fx => "fx",
            Self::PreIpo => "preIpo",
            Self::Rates => "rates",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Crypto => "Crypto",
            Self::Stock => "Stocks",
            Self::Index => "Indexes",
            Self::Commodity => "Commodities",
            Self::Fx => "FX",
            Self::PreIpo => "Pre-IPO",
            Self::Rates => "Rates",
        }
    }
}

/// A column's narrowest and widest width, in points (the old app's).
pub(super) const MIN_WIDTH: f32 = 24.0;
pub(super) const MAX_WIDTH: f32 = 4000.0;

/// One screener's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value")]
pub(crate) struct ScreenerSettings {
    /// The one scope shown (a partition id, `bybit:linear-perp`); `None`
    /// shows every exchange.
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    /// The products shown, in [`PRODUCT_CHOICES`] order; `None` is both.
    /// None at all is a real choice: the screener shows no rows.
    #[serde(rename = "visibleProducts", skip_serializing_if = "Option::is_none")]
    products: Option<Vec<Product>>,
    /// The classes of markets shown, in [`AssetClass`]'s order; `None` is
    /// all of them, and the markets without one too. None at all is a real
    /// choice, as for the products.
    #[serde(skip_serializing_if = "Option::is_none")]
    classes: Option<Vec<AssetClass>>,
    /// The columns shown, besides those that always are.
    #[serde(flatten)]
    columns: ColumnChoice<Column>,
    /// Every column's place.
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    /// Widths the user set, in whole points. Once there are any, the table
    /// no longer grows to fill its pane.
    #[serde(rename = "columnWidths", skip_serializing_if = "BTreeMap::is_empty")]
    widths: BTreeMap<Column, u16>,
    /// The link color its markets are sent to.
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for ScreenerSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default();
        let Value::Object(members) = value else {
            return settings;
        };
        settings.link = WidgetLink::read(&members);
        if let Some(Value::String(scope)) = members.get("scope")
            && scope != "all"
            && !scope.is_empty()
        {
            settings.scope = Some(scope.clone());
        }
        if let Some(Value::Array(products)) = members.get("visibleProducts") {
            let named = |product: Product| {
                products.iter().any(|value| {
                    serde_json::from_value::<Product>(value.clone()).ok() == Some(product)
                })
            };
            // An explicit empty choice is kept; one naming nothing known is
            // the default, as the old app read it.
            let chosen: Vec<Product> = choices().filter(|&product| named(product)).collect();
            if products.is_empty() || !chosen.is_empty() {
                settings = settings.with_products(chosen);
            }
        }
        if let Some(Value::Array(classes)) = members.get("classes") {
            let known = |id: &Value| AssetClass::from_id(id.as_str()?);
            let chosen: Vec<AssetClass> = classes.iter().filter_map(known).collect();
            if classes.is_empty() || !chosen.is_empty() {
                settings = settings.with_classes(&chosen);
            }
        }
        settings.columns = ColumnChoice::read(&members);
        settings.order = ColumnOrder::read(&members);
        if let Some(Value::Object(widths)) = members.get("columnWidths") {
            for (id, width) in widths {
                if let (Some(column), Some(width)) = (Column::from_id(id), width.as_f64())
                    && width.is_finite()
                    && width > 0.0
                {
                    settings.widths.insert(column, clamp_width(width as f32));
                }
            }
        }
        settings
    }
}

fn clamp_width(width: f32) -> u16 {
    width.round().clamp(MIN_WIDTH, MAX_WIDTH) as u16
}

fn choices() -> impl Iterator<Item = Product> {
    PRODUCT_CHOICES.into_iter().map(|(product, _)| product)
}

/// Its table's columns, which their titles move.
pub(super) const ARRANGING: Arranging<ScreenerSettings, Column> = Arranging {
    shown: ScreenerSettings::visible,
    order: |settings| &settings.order,
    with_order: |settings, order| ScreenerSettings { order, ..settings },
};

impl ScreenerSettings {
    /// The scope shown, `None` for every exchange.
    pub(super) fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    pub(super) fn with_scope(&self, scope: Option<String>) -> Self {
        Self {
            scope,
            ..self.clone()
        }
    }

    /// The products shown, in [`PRODUCT_CHOICES`] order.
    pub(super) fn products(&self) -> Vec<Product> {
        self.products.clone().unwrap_or_else(|| choices().collect())
    }

    /// Shows `products` (any of [`PRODUCT_CHOICES`], none included).
    pub(super) fn with_products(&self, products: Vec<Product>) -> Self {
        let products: Vec<Product> = choices().filter(|p| products.contains(p)).collect();
        let all = products.len() == PRODUCT_CHOICES.len();
        Self {
            products: (!all).then_some(products),
            ..self.clone()
        }
    }

    /// The classes of markets shown; `None` shows every market.
    pub(super) fn classes(&self) -> Option<&[AssetClass]> {
        self.classes.as_deref()
    }

    /// Whether markets of `class` show.
    pub(super) fn shows_class(&self, class: AssetClass) -> bool {
        self.classes()
            .is_none_or(|classes| classes.contains(&class))
    }

    /// Shows the markets of `classes`, none included.
    pub(super) fn with_classes(&self, classes: &[AssetClass]) -> Self {
        let all = AssetClass::ALL.iter().copied();
        let chosen: Vec<AssetClass> = all.filter(|class| classes.contains(class)).collect();
        Self {
            classes: (chosen.len() < AssetClass::ALL.len()).then_some(chosen),
            ..self.clone()
        }
    }

    /// Markets of `class` shown or hidden.
    pub(super) fn with_class_toggled(&self, class: AssetClass) -> Self {
        let shown = |other: &AssetClass| self.shows_class(*other) != (*other == class);
        let classes: Vec<AssetClass> = AssetClass::ALL.iter().copied().filter(shown).collect();
        self.with_classes(&classes)
    }

    /// The columns shown, besides those that always are.
    pub(super) fn metrics(&self) -> Vec<Column> {
        self.columns.chosen()
    }

    /// `column` shown or hidden; `None` when that would hide the last
    /// metric column, or `column` always shows.
    pub(super) fn toggled(&self, column: Column) -> Option<Self> {
        Some(Self {
            columns: self.columns.toggled(column)?,
            ..self.clone()
        })
    }

    /// The columns shown, in order: exchange, symbol and quote, and the
    /// metric columns chosen.
    pub(super) fn visible(&self) -> Vec<Column> {
        self.order.arranged(|column| self.columns.shows(column))
    }

    /// `column`'s width as the user set it, if they did.
    pub(super) fn width(&self, column: Column) -> Option<f32> {
        self.widths.get(&column).map(|&width| f32::from(width))
    }

    /// Whether the user set any width: the table then keeps the widths as
    /// they are instead of growing to fill its pane.
    pub(super) fn sized(&self) -> bool {
        !self.widths.is_empty()
    }

    /// Whether `column` shows.
    pub(super) fn shows(&self, column: Column) -> bool {
        self.columns.shows(column)
    }

    /// Every width the user set.
    pub(super) fn widths(&self) -> impl Iterator<Item = (Column, f32)> + '_ {
        self.widths
            .iter()
            .map(|(&column, &width)| (column, f32::from(width)))
    }

    /// The widths set to `widths` (clamped, whole points); a column listed
    /// twice takes its last width.
    pub(super) fn with_widths(&self, widths: impl IntoIterator<Item = (Column, f32)>) -> Self {
        Self {
            widths: widths
                .into_iter()
                .map(|(column, width)| (column, clamp_width(width)))
                .collect(),
            ..self.clone()
        }
    }

    /// The link color its markets are sent to, if any.
    pub(super) fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    pub(super) fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}

/// `width` kept within [`MIN_WIDTH`] and [`MAX_WIDTH`], as saved.
pub(super) fn clamped(width: f32) -> f32 {
    f32::from(clamp_width(width))
}
