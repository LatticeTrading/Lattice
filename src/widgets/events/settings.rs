//! The Events' settings, saved in its tab's record: `view` (what its list is
//! of: `upcoming`, `latest` or `exchanges`), `kinds` (the kinds shown), `importance` (the
//! least that matters: `low`, `medium` or `high`), `venues` (the exchanges
//! whose events show; every one's until one is taken out), `notifyBefore` (how
//! many minutes before an event of high importance it tells of it: `5`, `15`
//! or `60`), `notifyNew` (whether it tells of what is new), `linkColor` (the
//! color whose markets it follows; none) and `market` (the one last sent
//! there, whose coin's events show).
//!
//! Each is left out of the saved form while it holds its default and read
//! leniently: what the widget does not know is the default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::ferris::{
        MarketSelection, coin,
        events::{Event, Importance, Kind},
    },
    link::{LaterLink, LinkColor},
    widgets::common::choice::{Choice, Offer, kept, read, save},
};

/// The kinds a new widget leaves out: there are many, and few move a price.
const QUIET: [Kind; 4] = [Kind::Speech, Kind::Transfer, Kind::Vote, Kind::Stablecoin];

/// What the list is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum List {
    #[default]
    Upcoming,
    Latest,
    /// How the exchanges themselves are doing.
    Exchanges,
}

impl Choice for List {
    const ALL: &'static [Self] = &[Self::Upcoming, Self::Latest, Self::Exchanges];

    fn id(self) -> &'static str {
        match self {
            Self::Upcoming => "upcoming",
            Self::Latest => "latest",
            Self::Exchanges => "exchanges",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Upcoming => "Upcoming",
            Self::Latest => "Latest",
            Self::Exchanges => "Exchanges",
        }
    }
}

impl Choice for Importance {
    const ALL: &'static [Self] = &[Self::Low, Self::Medium, Self::High];

    fn id(self) -> &'static str {
        self.id()
    }

    fn label(self) -> &'static str {
        match self {
            Self::Low => "Any",
            Self::Medium => "Medium and up",
            Self::High => "High",
        }
    }
}

/// How long before an event of high importance the widget tells of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Before {
    #[default]
    Off,
    Five,
    Quarter,
    Hour,
}

impl Before {
    /// It in milliseconds; none while it is off.
    pub const fn ms(self) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::Five => Some(5.0 * 60_000.0),
            Self::Quarter => Some(15.0 * 60_000.0),
            Self::Hour => Some(60.0 * 60_000.0),
        }
    }
}

impl Choice for Before {
    const ALL: &'static [Self] = &[Self::Off, Self::Five, Self::Quarter, Self::Hour];

    fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Five => "5",
            Self::Quarter => "15",
            Self::Hour => "60",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Five => "5 minutes",
            Self::Quarter => "15 minutes",
            Self::Hour => "1 hour",
        }
    }
}

pub(super) const LIST: Offer<EventsSettings, List> = Offer {
    name: "View",
    choices: List::ALL,
    read: EventsSettings::list,
    write: EventsSettings::with_list,
};
pub(super) const LEAST: Offer<EventsSettings, Importance> = Offer {
    name: "Importance",
    choices: <Importance as Choice>::ALL,
    read: EventsSettings::least,
    write: EventsSettings::with_least,
};
pub(super) const BEFORE: Offer<EventsSettings, Before> = Offer {
    name: "Notify before a high one",
    choices: Before::ALL,
    read: EventsSettings::before,
    write: EventsSettings::with_before,
};

/// One Events widget's settings. Every member is empty while it holds its
/// default, which is what leaves it out of the saved form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EventsSettings {
    #[serde(
        rename = "view",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    list: Option<List>,
    /// The kinds shown, in [`Kind::ALL`]'s order.
    #[serde(serialize_with = "by_id", skip_serializing_if = "Option::is_none")]
    kinds: Option<Vec<Kind>>,
    #[serde(
        rename = "importance",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    least: Option<Importance>,
    /// The ids of the exchanges shown; none is every one.
    #[serde(skip_serializing_if = "Option::is_none")]
    venues: Option<Vec<String>>,
    #[serde(
        rename = "notifyBefore",
        serialize_with = "save",
        skip_serializing_if = "Option::is_none"
    )]
    before: Option<Before>,
    #[serde(rename = "notifyNew", skip_serializing_if = "std::ops::Not::not")]
    news: bool,
    #[serde(flatten)]
    link: LaterLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
}

fn by_id<S: Serializer>(kinds: &Option<Vec<Kind>>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(kinds.iter().flatten().map(|kind| kind.id()))
}

impl From<Value> for EventsSettings {
    fn from(value: Value) -> Self {
        let mut settings = Self::default()
            .with_list(read(&value, "view", List::default()))
            .with_least(read(&value, "importance", Importance::default()))
            .with_before(read(&value, "notifyBefore", Before::default()))
            .with_news(value["notifyNew"] == true);
        let words = |name: &str| -> Option<Vec<&str>> {
            let list = value.get(name)?.as_array()?;
            Some(list.iter().filter_map(Value::as_str).collect())
        };
        if let Some(kinds) = words("kinds") {
            settings = settings.with_kinds(|kind| kinds.contains(&kind.id()));
        }
        // None of them is no choice that can be made.
        settings.venues = words("venues")
            .filter(|venues| !venues.is_empty())
            .map(|venues| venues.into_iter().map(str::to_owned).collect());
        if let Value::Object(members) = &value {
            settings.link = LaterLink::read(members);
            if settings.link.color.is_some() {
                let market = members.get("market").and_then(MarketSelection::from_value);
                settings.market = market.map(Box::new);
            }
        }
        settings
    }
}

impl EventsSettings {
    /// What the list is of.
    pub fn list(&self) -> List {
        self.list.unwrap_or_default()
    }

    pub fn shows_kind(&self, kind: Kind) -> bool {
        match &self.kinds {
            Some(kinds) => kinds.contains(&kind),
            None => !QUIET.contains(&kind),
        }
    }

    /// The least that matters among the events shown.
    pub fn least(&self) -> Importance {
        self.least.unwrap_or_default()
    }

    pub fn shows_venue(&self, venue: &str) -> bool {
        let venues = self.venues.as_ref();
        venues.is_none_or(|venues| venues.iter().any(|shown| shown == venue))
    }

    /// Whether `event` is one of a kind and of an exchange shown. One of no
    /// exchange is of none that is left out.
    pub fn allows(&self, event: &Event) -> bool {
        let venue = event.exchange.as_deref();
        self.shows_kind(event.kind) && venue.is_none_or(|venue| self.shows_venue(venue))
    }

    /// Whether `event` shows in the list.
    pub fn shows(&self, event: &Event) -> bool {
        event.importance >= self.least() && self.allows(event)
    }

    pub fn before(&self) -> Before {
        self.before.unwrap_or_default()
    }

    /// Whether the widget tells of what is new.
    pub fn news(&self) -> bool {
        self.news
    }

    /// The link color whose markets it follows, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// The market whose coin's events show; `None` shows every coin's.
    pub fn market(&self) -> Option<&MarketSelection> {
        self.market.as_deref()
    }

    /// The coin of [`Self::market`].
    pub fn coin(&self) -> Option<String> {
        self.market().map(|market| {
            let native = market.exchange_market_id.as_deref();
            let native = native.or(Some(market.exchange_symbol.as_str()));
            coin::coin_of(&market.exchange, native, &market.base).coin
        })
    }

    pub fn with_list(mut self, list: List) -> Self {
        self.list = kept(list, List::default());
        self
    }

    fn with_kinds(mut self, shows: impl Fn(Kind) -> bool) -> Self {
        let usual = Kind::ALL
            .into_iter()
            .all(|kind| shows(kind) != QUIET.contains(&kind));
        self.kinds = (!usual).then(|| Kind::ALL.into_iter().filter(|&kind| shows(kind)).collect());
        self
    }

    /// These settings with `kind` shown if it is not, and not if it is.
    pub fn toggled_kind(self, kind: Kind) -> Self {
        let now = self.clone();
        self.with_kinds(|other| now.shows_kind(other) != (other == kind))
    }

    /// The same of `venue`, one of those `offered`; `None` when it is the last
    /// that shows.
    pub fn toggled_venue(&self, venue: &str, offered: &[&str]) -> Option<Self> {
        let shown: Vec<String> = offered
            .iter()
            .filter(|other| self.shows_venue(other) != (**other == venue))
            .map(|&other| other.to_owned())
            .collect();
        if shown.is_empty() {
            return None;
        }
        let mut next = self.clone();
        next.venues = (shown.len() < offered.len()).then_some(shown);
        Some(next)
    }

    pub fn with_least(mut self, least: Importance) -> Self {
        self.least = kept(least, Importance::default());
        self
    }

    pub fn with_before(mut self, before: Before) -> Self {
        self.before = kept(before, Before::default());
        self
    }

    pub fn with_news(mut self, news: bool) -> Self {
        self.news = news;
        self
    }

    /// These settings linked to `color`; without one, no market is followed.
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        if color.is_none() {
            self.market = None;
        }
        self
    }

    /// These settings once `market` was sent to their color.
    pub fn with_linked_market(mut self, market: MarketSelection) -> Self {
        self.market = Some(Box::new(market));
        self
    }

    /// These settings with every coin's events, whatever their color.
    pub fn without_market(mut self) -> Self {
        self.market = None;
        self
    }
}
