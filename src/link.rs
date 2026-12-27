//! Color linking: the colors a widget's market can be linked to, and the
//! one the Everything Bar's search sends its picks to (the old app's
//! `linkColors.ts` and `useColorLinking`).
//!
//! A widget that shows one market (the Chart) is linked to a color, or to
//! none: blue until its pane header's link button says otherwise, as the
//! old app's charts were. The Everything Bar has a color too
//! ([`ActiveLink`]), which its own link button changes. Picking a market in
//! the bar's search shows it on every widget linked to the bar's color, on
//! every page ([`crate::layout::link_market`]), and on no other.
//!
//! A widget that lists markets has a color to send to: a market pressed in
//! it ([`TabContext::link_market`](crate::widgets::TabContext::link_market))
//! shows on every other widget of its color, whatever the bar's own is.
//! Every linkable widget's settings hold its color as a [`WidgetLink`].
//!
//! The pick is written into those widgets' saved settings, so a linked
//! widget's settings panel names the market it shows and a restart keeps
//! it. (The old app kept one market per color beside the widgets'
//! settings, which a widget's own market setting silently overrode.)

use nsh_core::prelude::*;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::{
    storage,
    theme::{self, Role},
};

/// A link color: one group of widgets that take the same market.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LinkColor {
    Green,
    Red,
    Blue,
    Yellow,
    Orange,
}

impl LinkColor {
    /// Every color, in the old app's order.
    pub const ALL: [Self; 5] = [
        Self::Green,
        Self::Red,
        Self::Blue,
        Self::Yellow,
        Self::Orange,
    ];

    /// What a widget is linked to until it is told otherwise, and where
    /// the Everything Bar's picks go until another color is chosen (the
    /// old app's `DEFAULT_LINK_COLOR`).
    pub const DEFAULT: Self = Self::Blue;

    /// Its place in [`Self::ALL`].
    pub const fn index(self) -> usize {
        self as usize
    }

    /// What settings save for it (the old app's names).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Red => "red",
            Self::Blue => "blue",
            Self::Yellow => "yellow",
            Self::Orange => "orange",
        }
    }

    /// The color a saved id names.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.id() == id)
    }

    /// Its name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Green => "Green",
            Self::Red => "Red",
            Self::Blue => "Blue",
            Self::Yellow => "Yellow",
            Self::Orange => "Orange",
        }
    }

    /// The role it is drawn with, which each theme takes from its own
    /// palette.
    pub const fn role(self) -> Role {
        match self {
            Self::Green => theme::LINK_GREEN,
            Self::Red => theme::LINK_RED,
            Self::Blue => theme::LINK_BLUE,
            Self::Yellow => theme::LINK_YELLOW,
            Self::Orange => theme::LINK_ORANGE,
        }
    }
}

/// A widget's link color as its settings hold it and its tab record saves
/// it: `linkColor`, a color's id or `""` for none, left out while it is the
/// default one. Settings hold one with `#[serde(flatten)]` beside their own
/// members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct WidgetLink {
    /// The color the widget is linked to, if any.
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "is_default",
        serialize_with = "by_id"
    )]
    pub color: Option<LinkColor>,
}

fn is_default(color: &Option<LinkColor>) -> bool {
    *color == WidgetLink::default().color
}

fn by_id<S: Serializer>(color: &Option<LinkColor>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(color.map_or("", LinkColor::id))
}

impl Default for WidgetLink {
    fn default() -> Self {
        Self {
            color: Some(LinkColor::DEFAULT),
        }
    }
}

/// The [`WidgetLink`] of a widget that shows every market until it is asked
/// to follow a color: linked to none until then, which is what is left out of
/// its settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct LaterLink {
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "Option::is_none",
        serialize_with = "by_id"
    )]
    pub color: Option<LinkColor>,
}

impl LaterLink {
    /// The link saved among `members`: what names no color is none.
    pub fn read(members: &Map<String, Value>) -> Self {
        let color = members.get("linkColor").and_then(Value::as_str);
        Self {
            color: color.and_then(LinkColor::from_id),
        }
    }
}

impl WidgetLink {
    /// The link saved among `members`, read leniently: `""` is none, as is
    /// the old app's `null`, and what names no color is the default one.
    pub fn read(members: &Map<String, Value>) -> Self {
        let color = match members.get("linkColor") {
            Some(Value::Null) => None,
            Some(Value::String(id)) if id.is_empty() => None,
            saved => saved
                .and_then(Value::as_str)
                .and_then(LinkColor::from_id)
                .or(Self::default().color),
        };
        Self { color }
    }
}

/// The link color of a widget that has none until it is given one, saved as
/// `linkColor` by its id and left out for none. Settings hold one with
/// `#[serde(flatten)]` beside their own members.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ChosenLink {
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "Option::is_none",
        serialize_with = "by_id"
    )]
    pub color: Option<LinkColor>,
}

impl ChosenLink {
    /// The link `settings` save, read leniently: what names no color is
    /// none.
    pub fn read(settings: &Value) -> Self {
        let id = settings.get("linkColor").and_then(Value::as_str);
        Self {
            color: id.and_then(LinkColor::from_id),
        }
    }
}

/// The Everything Bar's link color: where its search sends a pick.
#[derive(Clone, Copy)]
pub(crate) struct ActiveLink(Signal<LinkColor>);

impl ActiveLink {
    /// The saved color, or the default when none (or one no longer
    /// offered) is saved.
    pub(crate) fn restore() -> Self {
        let saved = storage::load_settings().link_color;
        Self(signal(
            saved
                .as_deref()
                .and_then(LinkColor::from_id)
                .unwrap_or(LinkColor::DEFAULT),
        ))
    }

    /// The color now (tracked).
    pub(crate) fn get(self) -> LinkColor {
        self.0.get()
    }

    /// The color now, without subscribing.
    pub(crate) fn get_untracked(self) -> LinkColor {
        self.0.get_untracked()
    }

    /// Sends the bar's picks to `color` from now on, and saves the choice.
    pub(crate) fn select(self, color: LinkColor) {
        if color == self.0.get_untracked() {
            return;
        }
        self.0.set(color);
        let mut settings = storage::load_settings();
        settings.link_color = Some(color.id().to_owned());
        if let Err(error) = storage::save_settings(&settings) {
            log::warn!("Lattice: unable to save settings: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        data::ferris::MarketSelection,
        widgets::{WidgetKind, WidgetSettings},
    };

    /// The widgets that send the markets they list and take none.
    const SENDERS: &[WidgetKind] = &[
        WidgetKind::MarketScreener,
        WidgetKind::Watchlist,
        WidgetKind::Positions,
        WidgetKind::OpenOrders,
        WidgetKind::TradeHistory,
        WidgetKind::FundingRates,
        WidgetKind::TradeStream,
        WidgetKind::LiquidationFeed,
        WidgetKind::PriceDeltaMonitor,
        WidgetKind::CorrelationMatrix,
        WidgetKind::MarketHeatmap,
        WidgetKind::FundingHeatmap,
        WidgetKind::MarketTotals,
        WidgetKind::RunningTwaps,
        WidgetKind::LargePositions,
    ];

    #[test]
    fn a_widget_that_lists_markets_saves_the_color_it_sends_them_to() {
        for &kind in SENDERS {
            let read = |saved: Value| WidgetSettings::read(kind, saved);
            // A tab saved before it had a color is blue, and saves none.
            let old = read(json!({}));
            assert_eq!(old.link(), Some(Some(LinkColor::Blue)), "{kind:?}");
            assert_eq!(old.to_value(), json!({}), "{kind:?}");
            assert!(old.is_default(), "{kind:?}");

            // Another color, or none, is saved and read back.
            for (color, id) in [(Some(LinkColor::Red), "red"), (None, "")] {
                let linked = old.with_link(color).unwrap();
                assert_eq!(linked.to_value(), json!({ "linkColor": id }), "{kind:?}");
                let again = read(linked.to_value());
                assert_eq!(again.link(), Some(color), "{kind:?}");
                assert_eq!(again, linked, "{kind:?}");
                assert_eq!(again.with_link(Some(LinkColor::Blue)), Some(old.clone()));
            }

            // What names no color is the default one.
            assert_eq!(read(json!({ "linkColor": "teal" })), old, "{kind:?}");
            assert_eq!(read(json!({ "linkColor": 7 })), old, "{kind:?}");

            assert!(!old.takes_market(), "{kind:?}");
            assert_eq!(old.with_market(&MarketSelection::bybit_btc_usdt()), None);
        }
        assert!(WidgetSettings::new(WidgetKind::Chart).takes_market());
    }
}
