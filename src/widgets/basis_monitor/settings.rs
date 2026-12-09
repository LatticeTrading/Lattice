//! The Basis Monitor's settings, saved in its tab's record: `markets` (the
//! markets watched, in the table's order), `linkColor` (the link color
//! whose picks it takes, `""` for none, as the Chart saves its own) and a
//! switch per optional column (`showLastPrice`, `showSettledFunding`,
//! `showInterval`).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT and Hyperliquid's BTC/USDC perpetuals, an eight-hour and an
//! hourly venue; linked to blue; every column), and read leniently: an
//! unreadable market is dropped, a repeated one kept once, what is past
//! [`MAX_MARKETS`] left out, a link color Lattice does not know read as the
//! default one, and a member of the wrong type as its default. An explicit
//! empty list is kept: the table then asks for a market.
//!
//! A market is told apart by its identity ([`MarketSelection::identity`]).
//! Any market can be watched, so one sent by a link color always shows: a
//! market with no basis (a spot market) gets a row that says so.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::{MarketKey, MarketSelection},
    link::LinkColor,
};

/// The most markets watched: each is a row, and each exchange among them a
/// statistics request.
pub(super) const MAX_MARKETS: usize = 24;

/// Why a change to the markets was not made, which the widget says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The market is watched already.
    Duplicate,
    /// [`MAX_MARKETS`] are watched.
    Full,
}

impl Refused {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Duplicate => "Market already added.",
            Self::Full => "The table is full: remove a market to add another.",
        }
    }
}

/// One of the widget's switches: a column that can be hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toggle {
    /// The last traded price.
    Last,
    /// The last settled funding, annualized.
    Settled,
    /// How often funding is paid.
    Interval,
}

impl Toggle {
    /// Every switch, in the order the settings panel lists them.
    pub const ALL: [Self; 3] = [Self::Last, Self::Settled, Self::Interval];

    /// What the settings panel calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Last => "Show Last Price",
            Self::Settled => "Show Settled Funding",
            Self::Interval => "Show Interval",
        }
    }

    /// What settings save it under.
    const fn name(self) -> &'static str {
        match self {
            Self::Last => "showLastPrice",
            Self::Settled => "showSettledFunding",
            Self::Interval => "showInterval",
        }
    }

    /// Whether it is on until told otherwise: every column is.
    const fn default(self) -> bool {
        true
    }
}

/// The markets watched until told otherwise: Bybit's BTC/USDT perpetual,
/// which pays funding every eight hours, and Hyperliquid's BTC/USDC one,
/// which pays hourly.
fn default_markets() -> Vec<MarketSelection> {
    vec![
        MarketSelection::bybit_btc_usdt(),
        MarketSelection {
            exchange: "hyperliquid".into(),
            symbol: "BTC/USDC".into(),
            quote: "USDC".into(),
            request_symbol: "BTC/USDC:USDC".into(),
            exchange_symbol: "BTC/USDC:USDC".into(),
            ..MarketSelection::bybit_btc_usdt()
        },
    ]
}

/// One Basis Monitor's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BasisMonitorSettings {
    /// The markets watched, each once; `None` is the default markets.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<MarketSelection>>,
    /// The link color whose picks the widget takes: `None` is the default
    /// one ([`LinkColor::DEFAULT`]), `Some(None)` no color (saved as `""`).
    #[serde(
        rename = "linkColor",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_link"
    )]
    link: Option<Option<LinkColor>>,
    /// Each switch: `None` is its default.
    #[serde(rename = "showLastPrice", skip_serializing_if = "Option::is_none")]
    last: Option<bool>,
    #[serde(rename = "showSettledFunding", skip_serializing_if = "Option::is_none")]
    settled: Option<bool>,
    #[serde(rename = "showInterval", skip_serializing_if = "Option::is_none")]
    interval: Option<bool>,
}

/// A link that is not the default one, as it is saved: its color's id, or
/// `""` for none.
fn save_link<S: Serializer>(
    link: &Option<Option<LinkColor>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(link.flatten().map_or("", LinkColor::id))
}

impl From<Value> for BasisMonitorSettings {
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
        settings = settings.with_link(match members.get("linkColor") {
            Some(Value::Null) => None,
            Some(Value::String(id)) if id.is_empty() => None,
            Some(Value::String(id)) => LinkColor::from_id(id).or(Some(LinkColor::DEFAULT)),
            _ => Some(LinkColor::DEFAULT),
        });
        for toggle in Toggle::ALL {
            let on = members
                .get(toggle.name())
                .and_then(Value::as_bool)
                .unwrap_or(toggle.default());
            settings = settings.with_toggle(toggle, on);
        }
        settings
    }
}

impl BasisMonitorSettings {
    /// The markets watched, in the table's order.
    pub fn markets(&self) -> Vec<MarketSelection> {
        self.markets.clone().unwrap_or_else(default_markets)
    }

    /// The watched market `key` names, if it is watched.
    pub fn market(&self, key: &MarketKey) -> Option<MarketSelection> {
        self.markets()
            .into_iter()
            .find(|kept| kept.identity() == *key)
    }

    /// These settings watching `markets`: each once, and no more than
    /// [`MAX_MARKETS`].
    pub fn with_markets(mut self, markets: Vec<MarketSelection>) -> Self {
        let mut kept = MarketSelection::dedup(markets);
        kept.truncate(MAX_MARKETS);
        self.markets = (kept != default_markets()).then_some(kept);
        self
    }

    /// These settings with `market` watched last.
    pub fn adding(self, market: MarketSelection) -> Result<Self, Refused> {
        let mut markets = self.markets();
        let key = market.identity();
        if markets.iter().any(|kept| kept.identity() == key) {
            return Err(Refused::Duplicate);
        }
        if markets.len() >= MAX_MARKETS {
            return Err(Refused::Full);
        }
        markets.push(market);
        Ok(self.with_markets(markets))
    }

    /// These settings with `market` in place of the one `replaced` names
    /// (added last when that one is not watched).
    pub fn replacing(self, replaced: &MarketKey, market: MarketSelection) -> Result<Self, Refused> {
        let mut markets = self.markets();
        let keys: Vec<MarketKey> = markets.iter().map(MarketSelection::identity).collect();
        let Some(at) = keys.iter().position(|key| key == replaced) else {
            return self.adding(market);
        };
        let key = market.identity();
        if keys
            .iter()
            .enumerate()
            .any(|(other, kept)| other != at && *kept == key)
        {
            return Err(Refused::Duplicate);
        }
        markets[at] = market;
        Ok(self.with_markets(markets))
    }

    /// These settings no longer watching the market `removed` names (the
    /// last one too).
    pub fn without(self, removed: &MarketKey) -> Self {
        let markets = self
            .markets()
            .into_iter()
            .filter(|kept| kept.identity() != *removed)
            .collect();
        self.with_markets(markets)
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
    /// sent: it is watched first (moved there when it already was), and
    /// with the table full the last market makes room for it.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        let mut markets = vec![market];
        markets.extend(self.markets());
        self.with_markets(markets)
    }

    fn switch(&self, toggle: Toggle) -> Option<bool> {
        match toggle {
            Toggle::Last => self.last,
            Toggle::Settled => self.settled,
            Toggle::Interval => self.interval,
        }
    }

    /// Whether `toggle` is on.
    pub fn shows(&self, toggle: Toggle) -> bool {
        self.switch(toggle).unwrap_or(toggle.default())
    }

    /// These settings with `toggle` on or off.
    pub fn with_toggle(mut self, toggle: Toggle, on: bool) -> Self {
        let saved = (on != toggle.default()).then_some(on);
        match toggle {
            Toggle::Last => self.last = saved,
            Toggle::Settled => self.settled = saved,
            Toggle::Interval => self.interval = saved,
        }
        self
    }
}
