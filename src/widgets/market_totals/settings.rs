//! The Market Totals' settings, saved in its tab's record:
//!
//! - `by`: what a row adds up (`"exchange"`, or `"coin"`); exchanges while
//!   left out;
//! - `sort` and `reversed`: the table's order ([`Sort`]); by open interest,
//!   largest first, while left out;
//! - `columns` and `columnOrder`: the columns shown besides the name
//!   ([`ColumnChoice`]) and every one's place ([`ColumnOrder`]);
//! - `depthCoin`: whose books the exchanges are compared by (`"ETH"`,
//!   `"SOL"`); BTC's while left out;
//! - `linkColor`: the link color its coins' markets are sent to.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::Value;

use super::session::Line;
use crate::{
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer},
        table::{
            self, By, Sort, TableSettings,
            columns::{Arranged, Arranging, ColumnChoice, ColumnOrder},
        },
    },
};

/// What a row adds up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Exchange,
    Coin,
}

impl Choice for Group {
    const ALL: &'static [Self] = &[Self::Exchange, Self::Coin];

    fn id(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Coin => "coin",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Exchange => "Exchanges",
            Self::Coin => "Coins",
        }
    }
}

/// The bar's choice of what the rows are.
pub(super) const GROUP: Offer<MarketTotalsSettings, Group> = Offer {
    name: "List",
    choices: Group::ALL,
    read: MarketTotalsSettings::by,
    write: MarketTotalsSettings::with_by,
};

/// A coin whose books the exchanges are compared by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DepthCoin {
    Btc,
    Eth,
    Sol,
}

impl Choice for DepthCoin {
    const ALL: &'static [Self] = &[Self::Btc, Self::Eth, Self::Sol];

    /// What Ferris is asked for, too.
    fn id(self) -> &'static str {
        match self {
            Self::Btc => "BTC",
            Self::Eth => "ETH",
            Self::Sol => "SOL",
        }
    }

    fn label(self) -> &'static str {
        self.id()
    }
}

/// The settings panel's choice of whose spread and depth show.
pub(super) const DEPTH_COIN: Offer<MarketTotalsSettings, DepthCoin> = Offer {
    name: "Spread and depth of",
    choices: DepthCoin::ALL,
    read: MarketTotalsSettings::depth_coin,
    write: MarketTotalsSettings::with_depth_coin,
};

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Name,
    OpenInterest,
    OpenInterestShare,
    OpenInterest24h,
    Volume,
    VolumeShare,
    Funding,
    Markets,
    /// The exchanges compared: of no coin.
    Turnover,
    Spread,
    Depth,
    Timing,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Name,
        Self::OpenInterest,
        Self::OpenInterestShare,
        Self::OpenInterest24h,
        Self::Volume,
        Self::VolumeShare,
        Self::Funding,
        Self::Markets,
        Self::Turnover,
        Self::Spread,
        Self::Depth,
        Self::Timing,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::OpenInterest => "openInterest",
            Self::OpenInterestShare => "openInterestShare",
            Self::OpenInterest24h => "openInterest24h",
            Self::Volume => "volume",
            Self::VolumeShare => "volumeShare",
            Self::Funding => "funding",
            Self::Markets => "markets",
            Self::Turnover => "turnover",
            Self::Spread => "spread",
            Self::Depth => "depth",
            Self::Timing => "volumeTiming",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::OpenInterest => "OI",
            Self::OpenInterestShare => "OI share",
            Self::OpenInterest24h => "OI 24h",
            Self::Volume => "24h Vol",
            Self::VolumeShare => "Vol share",
            Self::Funding => "Funding 1Y",
            Self::Markets => "Markets",
            Self::Turnover => "Vol/OI",
            Self::Spread => "Spread bps",
            Self::Depth => "Depth 10 bps",
            Self::Timing => "Volume timing",
        }
    }
}

impl Column {
    /// Whether it compares exchanges, which coins do not have.
    pub fn compares(self) -> bool {
        matches!(
            self,
            Self::Turnover | Self::Spread | Self::Depth | Self::Timing
        )
    }
}

impl Arranged for Column {
    fn always(self) -> bool {
        self == Self::Name
    }
}

impl table::Column for Column {
    type Row = Line;

    const DEFAULT: Self = Self::OpenInterest;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Name => "The exchange, or the coin.",
            Self::OpenInterest => "Open interest in US dollars, each contract counted once.",
            Self::OpenInterestShare => "Its share of the open interest of everything recorded.",
            Self::OpenInterest24h => {
                "How its open interest moved in 24 hours, in dollars, so with the price."
            }
            Self::Volume => {
                "What was traded in 24 hours, in US dollars, as the exchange publishes it."
            }
            Self::VolumeShare => "Its share of the volume of everything recorded.",
            Self::Funding => "Its perpetuals' funding a year, weighted by open interest.",
            Self::Markets => "How many markets it adds up.",
            Self::Turnover => "The day's volume of its perpetuals over their open interest.",
            Self::Spread => {
                "Between the best bid and offer, in basis points, on the coin the settings name."
            }
            Self::Depth => {
                "What rests within 10 basis points of the middle on the thinner side, in US \
                 dollars: the median of 24 hours, on the coin the settings name."
            }
            Self::Timing => {
                "How closely its BTC volume, minute by minute, moves with the largest exchange's: \
                 1 is alike, 0 unrelated. A low one is unusual, not proof of anything."
            }
        }
    }

    /// The name's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Name => 130.0,
            Self::Markets => 72.0,
            Self::Funding | Self::Spread => 92.0,
            Self::Depth | Self::Timing => 108.0,
            _ => 84.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Name
    }

    fn by(self) -> Option<By<Line>> {
        Some(match self {
            Self::Name => By::Text(|line| Some(Cow::Borrowed(&line.name))),
            Self::OpenInterest => By::Figure(|line| line.total.open_interest),
            Self::OpenInterestShare => By::Figure(|line| line.total.open_interest_share),
            Self::OpenInterest24h => By::Figure(|line| line.total.open_interest_24h),
            Self::Volume => By::Figure(|line| line.total.volume_24h),
            Self::VolumeShare => By::Figure(|line| line.total.volume_share),
            Self::Funding => By::Figure(|line| line.total.funding_apr),
            Self::Markets => By::Figure(|line| line.total.markets),
            Self::Turnover => By::Figure(|line| line.compared()?.turnover()),
            Self::Spread => By::Figure(|line| line.compared()?.spread_bps),
            Self::Depth => By::Figure(|line| line.compared()?.depth),
            Self::Timing => By::Figure(|line| line.compared()?.timing),
        })
    }
}

/// One Market Totals' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct MarketTotalsSettings {
    /// `None` is by exchange.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    by: Option<Group>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    shown: ColumnChoice<Column>,
    #[serde(flatten)]
    order: ColumnOrder<Column>,
    /// `None` is BTC.
    #[serde(
        rename = "depthCoin",
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    depth_coin: Option<DepthCoin>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for MarketTotalsSettings {
    fn from(value: Value) -> Self {
        let sorting = Sort::read(&value);
        let by = choice::read(&value, "by", Group::Exchange);
        let coin = choice::read(&value, "depthCoin", DepthCoin::Btc);
        let Value::Object(members) = value else {
            return Self::default();
        };
        Self {
            by: None,
            sorting,
            shown: ColumnChoice::read(&members),
            order: ColumnOrder::read(&members),
            depth_coin: choice::kept(coin, DepthCoin::Btc),
            link: WidgetLink::read(&members),
        }
        .with_by(by)
    }
}

impl TableSettings for MarketTotalsSettings {
    type Column = Column;

    const ARRANGING: Option<Arranging<Self, Column>> = Some(Arranging {
        shown: Self::columns,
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

impl MarketTotalsSettings {
    /// What a row adds up.
    pub fn by(&self) -> Group {
        self.by.unwrap_or(Group::Exchange)
    }

    /// These settings with rows of `by`.
    #[must_use]
    pub fn with_by(mut self, by: Group) -> Self {
        self.by = choice::kept(by, Group::Exchange);
        self.ordered_by_what_shows()
    }

    /// The columns shown, in order.
    pub fn columns(&self) -> Vec<Column> {
        self.order.arranged(|column| self.shows(column))
    }

    /// Whether `column` shows.
    pub fn shows(&self, column: Column) -> bool {
        self.shown.shows(column) && (self.by() == Group::Exchange || !column.compares())
    }

    /// Whose books the exchanges are compared by.
    pub fn depth_coin(&self) -> DepthCoin {
        self.depth_coin.unwrap_or(DepthCoin::Btc)
    }

    /// These settings comparing the exchanges by `coin`'s books.
    #[must_use]
    pub fn with_depth_coin(mut self, coin: DepthCoin) -> Self {
        self.depth_coin = choice::kept(coin, DepthCoin::Btc);
        self
    }

    /// The coin the exchanges are compared by, while a column does.
    pub fn compares(&self) -> Option<DepthCoin> {
        let mut columns = Column::ALL.iter();
        columns
            .any(|column| column.compares() && self.shows(*column))
            .then(|| self.depth_coin())
    }

    /// These settings with `column` shown or hidden; `None` when it is the
    /// last one that can be hidden.
    pub fn toggled(&self, column: Column) -> Option<Self> {
        let shown = self.shown.toggled(column)?;
        let next = Self {
            shown,
            ..self.clone()
        };
        Some(next.ordered_by_what_shows())
    }

    /// These settings, ordered as a new table is when the column they are
    /// ordered by does not show.
    fn ordered_by_what_shows(mut self) -> Self {
        if !self.shows(self.sorting.column()) {
            self.sorting = Sort::default();
        }
        self
    }

    /// The link color its coins' markets are sent to, if any.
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
