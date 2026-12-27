//! The Open Interest Tracker's settings, saved in its tab's record:
//! `markets` (the perpetuals and futures watched), `linkedMarket` (the
//! market its link color was last sent), `linkColor` (the link color whose
//! picks it takes, `""` for none), `tagWindow` (the window the positioning
//! tag is read over: `1h` or `24h`), `view` (`table` or `quadrant`), what
//! the quadrant shows (`quadrantExchange`, the one exchange whose markets it
//! has, and `leastOi`, the least open interest of one: `1m`, `5m`, `10m` or
//! `50m` dollars) and a switch per group of the table's columns (`showCoins`,
//! `showUsd`, `showHourChange`, `showDayChange`, `showPriceChange`,
//! `showPositioning`).
//!
//! Each is left out of the saved form while it holds its default (Bybit's
//! BTC/USDT perpetual; no linked market; linked to the default color; the
//! tag over an hour; the table; every exchange, from $5M; every column), and read leniently: an unreadable market
//! or one that has no open interest (a spot market, an option) is dropped, a
//! repeated one kept once, a list longer than [`MAX_MARKETS`] cut, a member
//! of the wrong type read as its default. An explicit empty list is kept:
//! the table then shows "Add market" alone.
//!
//! A market is told apart by its identity ([`MarketSelection::identity`]).

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{MarketKey, MarketSelection, MarketType, recorder::Span},
    link::{LinkColor, WidgetLink},
    widgets::common::choice::{self, Choice, Offer},
};

/// The markets a tracker watches at most, the linked one aside: each holds
/// a candle feed.
pub(crate) const MAX_MARKETS: usize = 30;

/// A window a change is measured over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum Window {
    #[default]
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "24h")]
    Day,
}

impl Window {
    /// Both, shortest first: the order of the table's columns.
    pub const ALL: [Self; 2] = [Self::Hour, Self::Day];

    /// What it is saved as, and what the table calls it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Hour => "1h",
            Self::Day => "24h",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|window| window.id() == id)
    }

    /// Its place in [`Self::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Self::Hour => 0,
            Self::Day => 1,
        }
    }

    /// What the recorder calls it.
    pub const fn span(self) -> Span {
        match self {
            Self::Hour => Span::Hour,
            Self::Day => Span::Day,
        }
    }

    /// Its length in milliseconds.
    pub const fn millis(self) -> f64 {
        match self {
            Self::Hour => 3_600_000.0,
            Self::Day => 86_400_000.0,
        }
    }

    /// The switch that shows its columns.
    const fn toggle(self) -> Toggle {
        match self {
            Self::Hour => Toggle::Hour,
            Self::Day => Toggle::Day,
        }
    }
}

/// How the widget shows its markets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shown {
    /// A row each of the markets watched.
    #[default]
    Table,
    /// A dot each of every recorded market.
    Quadrant,
}

impl Choice for Shown {
    const ALL: &'static [Self] = &[Self::Table, Self::Quadrant];

    fn id(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Quadrant => "quadrant",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::Quadrant => "Quadrant",
        }
    }
}

/// The least open interest a market in the quadrant has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LeastOi {
    One,
    #[default]
    Five,
    Ten,
    Fifty,
}

impl LeastOi {
    pub const fn dollars(self) -> f64 {
        match self {
            Self::One => 1e6,
            Self::Five => 5e6,
            Self::Ten => 1e7,
            Self::Fifty => 5e7,
        }
    }
}

impl Choice for LeastOi {
    const ALL: &'static [Self] = &[Self::One, Self::Five, Self::Ten, Self::Fifty];

    fn id(self) -> &'static str {
        match self {
            Self::One => "1m",
            Self::Five => "5m",
            Self::Ten => "10m",
            Self::Fifty => "50m",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::One => "$1M",
            Self::Five => "$5M",
            Self::Ten => "$10M",
            Self::Fifty => "$50M",
        }
    }
}

/// The view and the least open interest, as the panel's rows pick them.
pub(super) const VIEW: Offer<OpenInterestSettings, Shown> = Offer {
    name: "View",
    choices: Shown::ALL,
    read: OpenInterestSettings::view,
    write: OpenInterestSettings::with_view,
};
pub(super) const LEAST: Offer<OpenInterestSettings, LeastOi> = Offer {
    name: "Least OI",
    choices: LeastOi::ALL,
    read: OpenInterestSettings::least_oi,
    write: OpenInterestSettings::with_least_oi,
};

/// One of the widget's switches: a group of the table's columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toggle {
    /// The open interest as the venue counts it.
    Coins,
    /// What it is worth.
    Usd,
    /// The changes over an hour.
    Hour,
    /// The changes over a day.
    Day,
    /// The price's change beside the open interest's, for each window shown.
    Price,
    /// The positioning tag.
    Tag,
}

impl Toggle {
    /// Every switch, in the order the settings panel lists them.
    pub const ALL: [Self; 6] = [
        Self::Coins,
        Self::Usd,
        Self::Hour,
        Self::Day,
        Self::Price,
        Self::Tag,
    ];

    /// What the settings panel calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Coins => "Show OI",
            Self::Usd => "Show OI Value",
            Self::Hour => "Show 1h Change",
            Self::Day => "Show 24h Change",
            Self::Price => "Show Price Change",
            Self::Tag => "Show Positioning",
        }
    }

    /// What settings save it under.
    const fn name(self) -> &'static str {
        match self {
            Self::Coins => "showCoins",
            Self::Usd => "showUsd",
            Self::Hour => "showHourChange",
            Self::Day => "showDayChange",
            Self::Price => "showPriceChange",
            Self::Tag => "showPositioning",
        }
    }
}

/// Why a change to the markets was not made, which the widget says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The market has no open interest: it is not a perpetual or a future.
    Unwatchable,
    /// The market is watched already.
    Duplicate,
    /// [`MAX_MARKETS`] are watched already.
    Full,
    /// The market to change is no longer watched.
    Gone,
}

impl Refused {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Unwatchable => "Only perpetuals and futures have open interest.",
            Self::Duplicate => "Market already added.",
            Self::Full => "The tracker is full: remove a market to add another.",
            Self::Gone => "Market is no longer watched. Select another.",
        }
    }
}

/// Whether the widget can watch `market`: only what has positions has open
/// interest.
pub(crate) fn watchable(market: &MarketSelection) -> bool {
    matches!(market.kind, MarketType::Perp | MarketType::Future)
}

/// The market watched until told otherwise: the app's default market,
/// Bybit's BTC/USDT perpetual.
fn default_market() -> MarketSelection {
    MarketSelection::bybit_btc_usdt()
}

/// One Open Interest Tracker's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct OpenInterestSettings {
    /// The markets watched, each once; `None` is the default market.
    #[serde(skip_serializing_if = "Option::is_none")]
    markets: Option<Vec<MarketSelection>>,
    /// The market the widget's link color was last sent, shown first. Boxed:
    /// a selection is several times the size of the rest.
    #[serde(rename = "linkedMarket", skip_serializing_if = "Option::is_none")]
    linked: Option<Box<MarketSelection>>,
    /// The link color whose picks the widget takes.
    #[serde(flatten)]
    link: WidgetLink,
    /// The window the positioning tag is read over; `None` is the default.
    #[serde(rename = "tagWindow", skip_serializing_if = "Option::is_none")]
    tag_window: Option<Window>,
    /// `None` is the table.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    view: Option<Shown>,
    /// The one exchange whose markets the quadrant has; `None` is every one.
    #[serde(rename = "quadrantExchange", skip_serializing_if = "Option::is_none")]
    exchange: Option<String>,
    #[serde(
        rename = "leastOi",
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    least: Option<LeastOi>,
    /// Each switch: `None` is its default, on.
    #[serde(rename = "showCoins", skip_serializing_if = "Option::is_none")]
    coins: Option<bool>,
    #[serde(rename = "showUsd", skip_serializing_if = "Option::is_none")]
    usd: Option<bool>,
    #[serde(rename = "showHourChange", skip_serializing_if = "Option::is_none")]
    hour: Option<bool>,
    #[serde(rename = "showDayChange", skip_serializing_if = "Option::is_none")]
    day: Option<bool>,
    #[serde(rename = "showPriceChange", skip_serializing_if = "Option::is_none")]
    price: Option<bool>,
    #[serde(rename = "showPositioning", skip_serializing_if = "Option::is_none")]
    tag: Option<bool>,
}

impl From<Value> for OpenInterestSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default()
            .with_view(choice::read(&value, "view", Shown::default()))
            .with_least_oi(choice::read(&value, "leastOi", LeastOi::default()));
        let Value::Object(members) = value else {
            return settings;
        };
        if let Some(Value::Array(list)) = members.get("markets") {
            let markets: Vec<MarketSelection> = MarketSelection::read_list(list)
                .into_iter()
                .filter(watchable)
                .collect();
            // An empty list is a choice; one naming no market the widget can
            // watch reads as the default.
            if list.is_empty() || !markets.is_empty() {
                settings = settings.with_markets(markets);
            }
        }
        if let Some(market) = members
            .get("linkedMarket")
            .and_then(MarketSelection::from_value)
        {
            settings = settings.with_linked_market(market);
        }
        settings = settings.with_link(WidgetLink::read(&members).color);
        if let Some(window) = members
            .get("tagWindow")
            .and_then(Value::as_str)
            .and_then(Window::from_id)
        {
            settings = settings.with_tag_window(window);
        }
        settings = settings.with_exchange(
            members
                .get("quadrantExchange")
                .and_then(Value::as_str)
                .map(str::to_owned),
        );
        for toggle in Toggle::ALL {
            if let Some(on) = members.get(toggle.name()).and_then(Value::as_bool) {
                settings = settings.with_toggle(toggle, on);
            }
        }
        settings
    }
}

impl OpenInterestSettings {
    /// The markets watched, in the order they were added, the linked one
    /// aside.
    pub fn watched(&self) -> Vec<MarketSelection> {
        self.markets
            .clone()
            .unwrap_or_else(|| vec![default_market()])
    }

    /// The market the widget's link color was last sent, if any.
    pub fn linked(&self) -> Option<&MarketSelection> {
        self.linked.as_deref()
    }

    /// The table's markets, in its order: the linked one first, then the
    /// watched ones (the linked one among them shows once, first).
    pub fn markets(&self) -> Vec<MarketSelection> {
        MarketSelection::dedup(self.linked().cloned().into_iter().chain(self.watched()))
    }

    /// The market `key` names, if the table shows it.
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
        self.markets = (kept != [default_market()]).then_some(kept);
        self
    }

    /// `market` when it can be added: one with open interest, not shown
    /// yet.
    fn admit(&self, market: MarketSelection) -> Result<MarketSelection, Refused> {
        if !watchable(&market) {
            Err(Refused::Unwatchable)
        } else if self.market(&market.identity()).is_some() {
            Err(Refused::Duplicate)
        } else {
            Ok(market)
        }
    }

    /// These settings with `market` watched last.
    pub fn adding(self, market: MarketSelection) -> Result<Self, Refused> {
        let market = self.admit(market)?;
        let mut markets = self.watched();
        if markets.len() >= MAX_MARKETS {
            return Err(Refused::Full);
        }
        markets.push(market);
        Ok(self.with_markets(markets))
    }

    /// These settings with `market` in place of the one `replaced` names:
    /// in the linked market's place when that is the one, else where the
    /// watched one was.
    pub fn replacing(
        mut self,
        replaced: &MarketKey,
        market: MarketSelection,
    ) -> Result<Self, Refused> {
        let market = self.admit(market)?;
        let mut markets = self.watched();
        let at = markets.iter().position(|kept| kept.identity() == *replaced);
        let linked = self
            .linked()
            .is_some_and(|linked| linked.identity() == *replaced);
        if linked {
            self.linked = Some(Box::new(market.clone()));
        }
        match at {
            Some(at) => markets[at] = market,
            None if linked => return Ok(self),
            None => return Err(Refused::Gone),
        }
        Ok(self.with_markets(markets))
    }

    /// These settings no longer showing the market `removed` names: neither
    /// as a watched market nor as the linked one (the last one too).
    pub fn without(mut self, removed: &MarketKey) -> Self {
        if self
            .linked()
            .is_some_and(|linked| linked.identity() == *removed)
        {
            self.linked = None;
        }
        let markets = self
            .watched()
            .into_iter()
            .filter(|kept| kept.identity() != *removed)
            .collect();
        self.with_markets(markets)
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

    /// These settings once `market` was sent to the widget's link color: it
    /// is the linked market, shown first in place of the one sent before, so
    /// the picks of a session do not pile up. One without open interest (a
    /// spot market, an option) changes nothing.
    pub fn with_linked_market(mut self, market: MarketSelection) -> Self {
        if watchable(&market) {
            self.linked = Some(Box::new(market));
        }
        self
    }

    /// The window the positioning tag is read over.
    pub fn tag_window(&self) -> Window {
        self.tag_window.unwrap_or_default()
    }

    pub fn with_tag_window(mut self, window: Window) -> Self {
        self.tag_window = (window != Window::default()).then_some(window);
        self
    }

    /// How the widget shows its markets.
    pub fn view(&self) -> Shown {
        self.view.unwrap_or_default()
    }

    pub fn with_view(mut self, view: Shown) -> Self {
        self.view = choice::kept(view, Shown::default());
        self
    }

    /// The one exchange whose markets the quadrant has, if not every one's.
    pub fn exchange(&self) -> Option<&str> {
        self.exchange.as_deref()
    }

    pub fn with_exchange(mut self, exchange: Option<String>) -> Self {
        self.exchange = exchange
            .map(|exchange| exchange.trim().to_ascii_lowercase())
            .filter(|exchange| !exchange.is_empty());
        self
    }

    /// The least open interest of a market in the quadrant.
    pub fn least_oi(&self) -> LeastOi {
        self.least.unwrap_or_default()
    }

    pub fn with_least_oi(mut self, least: LeastOi) -> Self {
        self.least = choice::kept(least, LeastOi::default());
        self
    }

    /// Whether `toggle` is on: each is until told otherwise.
    pub fn shows(&self, toggle: Toggle) -> bool {
        let saved = match toggle {
            Toggle::Coins => self.coins,
            Toggle::Usd => self.usd,
            Toggle::Hour => self.hour,
            Toggle::Day => self.day,
            Toggle::Price => self.price,
            Toggle::Tag => self.tag,
        };
        saved.unwrap_or(true)
    }

    /// These settings with `toggle` on or off.
    pub fn with_toggle(mut self, toggle: Toggle, on: bool) -> Self {
        let saved = (!on).then_some(false);
        match toggle {
            Toggle::Coins => self.coins = saved,
            Toggle::Usd => self.usd = saved,
            Toggle::Hour => self.hour = saved,
            Toggle::Day => self.day = saved,
            Toggle::Price => self.price = saved,
            Toggle::Tag => self.tag = saved,
        }
        self
    }

    /// The windows whose columns show.
    pub fn windows(&self) -> Vec<Window> {
        Window::ALL
            .into_iter()
            .filter(|window| self.shows(window.toggle()))
            .collect()
    }
}
