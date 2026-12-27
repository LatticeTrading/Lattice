//! The Unusual Activity's settings, saved in its tab's record:
//!
//! - `exchange`: the one exchange shown, by id; all while left out;
//! - `leastOi`: the least open interest of a market shown, in dollars
//!   ([`LeastOi`]); five million while left out;
//! - `measures`: what is watched, by id ([`Measured`]); all while left out;
//! - `notifyFrom`: how many times its usual a row is told of from
//!   ([`NotifyFrom`]); none is while left out;
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id;
//!   the most times first while left out;
//! - `columnOrder`: the columns' places ([`ColumnOrder`]);
//! - `linkColor`: the link color its rows' markets are sent to; blue while
//!   left out, `""` for none.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::{
        Venue,
        unusual::{Deviation, Measure},
    },
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        table::{
            self, By, Sort, TableSettings,
            columns::{Arranging, ColumnOrder},
        },
    },
};

/// The least open interest of a market shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LeastOi {
    /// Any, and one that says none.
    Any,
    M1,
    #[default]
    M5,
    M10,
    M50,
    M100,
}

impl LeastOi {
    /// In dollars.
    const fn usd(self) -> f64 {
        match self {
            Self::Any => 0.0,
            Self::M1 => 1e6,
            Self::M5 => 5e6,
            Self::M10 => 1e7,
            Self::M50 => 5e7,
            Self::M100 => 1e8,
        }
    }
}

impl Choice for LeastOi {
    const ALL: &'static [Self] = &[
        Self::Any,
        Self::M1,
        Self::M5,
        Self::M10,
        Self::M50,
        Self::M100,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Any => "off",
            Self::M1 => "1000000",
            Self::M5 => "5000000",
            Self::M10 => "10000000",
            Self::M50 => "50000000",
            Self::M100 => "100000000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::M1 => "$1M",
            Self::M5 => "$5M",
            Self::M10 => "$10M",
            Self::M50 => "$50M",
            Self::M100 => "$100M",
        }
    }
}

/// How many times its usual a row is told of from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NotifyFrom {
    #[default]
    Off,
    X3,
    X5,
    X10,
}

impl NotifyFrom {
    /// The times; none while nothing is told.
    pub const fn times(self) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::X3 => Some(3.0),
            Self::X5 => Some(5.0),
            Self::X10 => Some(10.0),
        }
    }
}

impl Choice for NotifyFrom {
    const ALL: &'static [Self] = &[Self::Off, Self::X3, Self::X5, Self::X10];

    fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::X3 => "3",
            Self::X5 => "5",
            Self::X10 => "10",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::X3 => "3×",
            Self::X5 => "5×",
            Self::X10 => "10×",
        }
    }
}

/// A [`Measure`] as settings name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Measured(pub Measure);

impl Choice for Measured {
    const ALL: &'static [Self] = &[
        Self(Measure::OpenInterest),
        Self(Measure::Price),
        Self(Measure::Funding),
        Self(Measure::Volume),
    ];

    fn id(self) -> &'static str {
        match self.0 {
            Measure::OpenInterest => "openInterest",
            Measure::Price => "price",
            Measure::Funding => "funding",
            Measure::Volume => "volume",
        }
    }

    fn label(self) -> &'static str {
        match self.0 {
            Measure::OpenInterest => "Open interest in 1h",
            Measure::Price => "Price in 1h",
            Measure::Funding => "Funding",
            Measure::Volume => "24h volume",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Since,
    Market,
    What,
    Usual,
    Times,
    OpenInterest,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Since,
        Self::Market,
        Self::What,
        Self::Usual,
        Self::Times,
        Self::OpenInterest,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Since => "since",
            Self::Market => "market",
            Self::What => "what",
            Self::Usual => "usual",
            Self::Times => "times",
            Self::OpenInterest => "openInterest",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Since => "Since",
            Self::Market => "Market",
            Self::What => "What",
            Self::Usual => "Usual large",
            Self::Times => "Times",
            Self::OpenInterest => "OI",
        }
    }
}

impl table::Column for Column {
    type Row = Deviation;

    const DEFAULT: Self = Self::Times;
    const NAME: Self = Self::Market;

    fn hint(self) -> &'static str {
        match self {
            Self::Since => "Since when it has been over 2× its usual large move",
            Self::Market => "The market, held against its own last 30 days",
            Self::What => {
                "What is unusual: open interest or price in the last hour, funding a year, or the \
                 last 24 hours' volume over its median"
            }
            Self::Usual => {
                "The market's usual large move: 95 times of 100 it is no further than this from \
                 its median"
            }
            Self::Times => "How many times its usual large move it is from its median now",
            Self::OpenInterest => "The market's open interest, in dollars",
        }
    }

    /// The market's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Since => 118.0,
            Self::Market => 130.0,
            Self::What => 176.0,
            Self::Usual => 96.0,
            Self::Times => 70.0,
            Self::OpenInterest => 84.0,
        }
    }

    fn numeric(self) -> bool {
        matches!(self, Self::Usual | Self::Times | Self::OpenInterest)
    }

    fn by(self) -> Option<By<Deviation>> {
        Some(match self {
            Self::Since => By::Figure(|row| row.since_ms),
            Self::Market => By::Text(|row| Some(Cow::Borrowed(&row.symbol))),
            Self::What => By::Text(|row| Some(Cow::Owned(super::view::what(row)))),
            Self::Usual => By::Figure(|row| row.usual_large),
            Self::Times => By::Figure(|row| Some(row.times)),
            Self::OpenInterest => By::Figure(|row| row.oi_usd),
        })
    }
}

/// What of the unusual shows, and is told of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Filter {
    exchange: Option<String>,
    least_oi: LeastOi,
    measures: Vec<Measure>,
}

impl Filter {
    /// Whether it lets `row` through. A market whose open interest is not
    /// known has no least.
    pub fn takes(&self, row: &Deviation) -> bool {
        self.exchange.as_ref().is_none_or(|id| *id == row.exchange)
            && self.measures.contains(&row.measure)
            && (self.least_oi == LeastOi::Any
                || row.oi_usd.is_some_and(|usd| usd >= self.least_oi.usd()))
    }
}

/// One Unusual Activity's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct UnusualSettings {
    /// `None` is every one.
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<String>,
    #[serde(
        rename = "leastOi",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    least_oi: Option<LeastOi>,
    /// In their order, never none; `None` is all.
    #[serde(skip_serializing_if = "Option::is_none")]
    measures: Option<Vec<&'static str>>,
    #[serde(
        rename = "notifyFrom",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    notify_from: Option<NotifyFrom>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for UnusualSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        let measures = members.get("measures").and_then(Value::as_array);
        let measures = measures.map(|ids| {
            let ids = ids.iter().filter_map(Value::as_str);
            ids.filter_map(Measured::from_id).collect::<Vec<_>>()
        });
        Self {
            sorting: Sort::read(&value),
            order: ColumnOrder::read(members),
            link: WidgetLink::read(members),
            ..Self::default()
        }
        .with_exchange(members.get("exchange").and_then(Value::as_str))
        .with_least_oi(choice::read(&value, "leastOi", LeastOi::default()))
        .with_measures(&measures.unwrap_or_default())
        .with_notify_from(choice::read(&value, "notifyFrom", NotifyFrom::default()))
    }
}

pub(super) const LEAST_OI: Offer<UnusualSettings, LeastOi> = Offer {
    name: "Least open interest",
    choices: LeastOi::ALL,
    read: UnusualSettings::least_oi,
    write: UnusualSettings::with_least_oi,
};

pub(super) const NOTIFY_FROM: Offer<UnusualSettings, NotifyFrom> = Offer {
    name: "Notify from",
    choices: NotifyFrom::ALL,
    read: UnusualSettings::notify_from,
    write: UnusualSettings::with_notify_from,
};

impl TableSettings for UnusualSettings {
    type Column = Column;

    const ARRANGING: Option<Arranging<Self, Column>> = Some(Arranging {
        shown: |settings| settings.order.arranged(|_| true),
        order: |settings| &settings.order,
        with_order: |settings, order| Self { order, ..settings },
    });

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

impl UnusualSettings {
    /// The one exchange shown, by id; `None` for every one.
    pub fn exchange(&self) -> Option<&str> {
        self.exchange.as_deref()
    }

    /// These settings of `exchange` alone, or of every one: also for one
    /// Lattice does not know.
    #[must_use]
    pub fn with_exchange(mut self, exchange: Option<&str>) -> Self {
        let venue = exchange.and_then(Venue::listed);
        self.exchange = venue.map(|venue| venue.id.to_owned());
        self
    }

    pub fn least_oi(&self) -> LeastOi {
        self.least_oi.unwrap_or_default()
    }

    #[must_use]
    pub fn with_least_oi(mut self, least: LeastOi) -> Self {
        self.least_oi = choice::kept(least, LeastOi::default());
        self
    }

    /// What is watched, in their order.
    pub fn measures(&self) -> Vec<Measured> {
        let every = Measured::ALL.iter().copied();
        every.filter(|measure| self.watches(*measure)).collect()
    }

    pub fn watches(&self, measure: Measured) -> bool {
        let watched = self.measures.as_ref();
        watched.is_none_or(|ids| ids.contains(&measure.id()))
    }

    /// These settings watching `measures`; all of them for none.
    #[must_use]
    fn with_measures(mut self, measures: &[Measured]) -> Self {
        let every = Measured::ALL.iter();
        let kept: Vec<&str> = every
            .filter(|measure| measures.contains(measure))
            .map(|measure| measure.id())
            .collect();
        let some = !kept.is_empty() && kept.len() < Measured::ALL.len();
        self.measures = some.then_some(kept);
        self
    }

    /// These settings with `measure` watched or not; `None` for the last one
    /// watched.
    pub fn toggled(&self, measure: Measured) -> Option<Self> {
        let mut watched = self.measures();
        if self.watches(measure) {
            watched.retain(|kept| *kept != measure);
        } else {
            watched.push(measure);
        }
        (!watched.is_empty()).then(|| self.clone().with_measures(&watched))
    }

    pub fn notify_from(&self) -> NotifyFrom {
        self.notify_from.unwrap_or_default()
    }

    #[must_use]
    pub fn with_notify_from(mut self, from: NotifyFrom) -> Self {
        self.notify_from = choice::kept(from, NotifyFrom::default());
        self
    }

    /// What shows and is told of.
    pub(super) fn filter(&self) -> Filter {
        Filter {
            exchange: self.exchange.clone(),
            least_oi: self.least_oi(),
            measures: self
                .measures()
                .into_iter()
                .map(|measure| measure.0)
                .collect(),
        }
    }

    /// The link color its rows' markets are sent to, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    /// These settings linked to `color` (`None`: to no color).
    #[must_use]
    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }
}
