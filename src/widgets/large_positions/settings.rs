//! The Large Positions' settings, saved in its tab's record:
//!
//! - `asset`: the coin whose positions show; every one while left out;
//! - `venues`: the exchanges they are on; every one Ferris counts while left
//!   out;
//! - `view`: what the table is of (`"changes"`; the positions while left
//!   out);
//! - `minNotional`: the least a position, or a change, is worth, in dollars
//!   (one of [`Least`]'s; 100,000 while left out);
//! - `positions` and `changes`: each table's order and columns, an object of
//!   its `sort`, `reversed`, `columns` and `columnOrder` ([`Arrangement`]);
//! - `linkColor`: the link color its markets are sent to.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default.

use std::borrow::Cow;

use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use super::session::{Holding, Moved};
use crate::{
    link::{LinkColor, WidgetLink},
    widgets::{
        WidgetSettings,
        common::{
            choice::{self, Choice, Offer, save},
            table::{
                self, By, Sort, TableSettings,
                columns::{Arranged, Arranging, ColumnChoice, ColumnOrder},
            },
        },
        host::KindSettings,
        liquidation_map::settings::{COUNTED, VENUES},
    },
};

/// The longest a coin's name is kept, in characters.
const ASSET_LIMIT: usize = 32;

/// What the table is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum List {
    #[default]
    Positions,
    Changes,
}

impl Choice for List {
    const ALL: &'static [Self] = &[Self::Positions, Self::Changes];

    fn id(self) -> &'static str {
        match self {
            Self::Positions => "positions",
            Self::Changes => "changes",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Positions => "Positions",
            Self::Changes => "Changes",
        }
    }
}

/// The least a row is worth. Ferris keeps no change under the first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Least {
    K50,
    #[default]
    K100,
    K250,
    K500,
    M1,
    M5,
}

impl Least {
    /// In US dollars.
    pub const fn dollars(self) -> u32 {
        match self {
            Self::K50 => 50_000,
            Self::K100 => 100_000,
            Self::K250 => 250_000,
            Self::K500 => 500_000,
            Self::M1 => 1_000_000,
            Self::M5 => 5_000_000,
        }
    }

    /// The largest offered that is no more than a saved figure, or the
    /// smallest there is; the default for what is no such figure.
    fn read(saved: Option<&Value>) -> Self {
        let Some(asked) = saved.and_then(Value::as_f64).filter(|asked| *asked > 0.0) else {
            return Self::default();
        };
        let mut offered = Self::ALL.iter().rev().copied();
        offered
            .find(|least| f64::from(least.dollars()) <= asked)
            .unwrap_or(Self::K50)
    }
}

impl Choice for Least {
    const ALL: &'static [Self] = &[
        Self::K50,
        Self::K100,
        Self::K250,
        Self::K500,
        Self::M1,
        Self::M5,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::K50 => "50000",
            Self::K100 => "100000",
            Self::K250 => "250000",
            Self::K500 => "500000",
            Self::M1 => "1000000",
            Self::M5 => "5000000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::K50 => "$50K",
            Self::K100 => "$100K",
            Self::K250 => "$250K",
            Self::K500 => "$500K",
            Self::M1 => "$1M",
            Self::M5 => "$5M",
        }
    }
}

/// The settings' choices as the controls pick them.
pub(super) const LIST: Offer<LargePositionsSettings, List> = Offer {
    name: "View",
    choices: List::ALL,
    read: LargePositionsSettings::list,
    write: LargePositionsSettings::with_list,
};
pub(super) const LEAST: Offer<LargePositionsSettings, Least> = Offer {
    name: "Worth at least",
    choices: Least::ALL,
    read: LargePositionsSettings::least,
    write: LargePositionsSettings::with_least,
};

/// A column of the positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PositionColumn {
    Wallet,
    Market,
    Side,
    Value,
    Entry,
    Liquidation,
    Leverage,
    Pnl,
}

impl Choice for PositionColumn {
    const ALL: &'static [Self] = &[
        Self::Wallet,
        Self::Market,
        Self::Side,
        Self::Value,
        Self::Entry,
        Self::Liquidation,
        Self::Leverage,
        Self::Pnl,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Wallet => "wallet",
            Self::Market => "market",
            Self::Side => "side",
            Self::Value => "value",
            Self::Entry => "entry",
            Self::Liquidation => "liquidation",
            Self::Leverage => "leverage",
            Self::Pnl => "pnl30d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wallet => "Wallet",
            Self::Market => "Market",
            Self::Side => "Side",
            Self::Value => "Value",
            Self::Entry => "Entry",
            Self::Liquidation => "To Liq.",
            Self::Leverage => "Lev.",
            Self::Pnl => "30D PnL",
        }
    }
}

impl Arranged for PositionColumn {
    fn always(self) -> bool {
        self == Self::Wallet
    }
}

impl table::Column for PositionColumn {
    type Row = Holding;

    const DEFAULT: Self = Self::Value;
    const NAME: Self = Self::Wallet;

    fn hint(self) -> &'static str {
        match self {
            Self::Wallet => "Whose it is. A press opens the wallet's card.",
            Self::Market => "What it is in, and on which exchange.",
            Self::Side => "Whether it is long or short.",
            Self::Value => "What it is worth at the mark price, in US dollars.",
            Self::Entry => "The average price it was opened at.",
            Self::Liquidation => "How far the mark price has to move for the exchange to close it.",
            Self::Leverage => "The leverage it was set to.",
            Self::Pnl => {
                "What the wallet made over the last 30 days on the exchange, in US dollars."
            }
        }
    }

    /// Together they fit a pane a third of a wide window.
    fn width(self) -> f32 {
        match self {
            Self::Wallet => 110.0,
            Self::Market => 96.0,
            Self::Side => 52.0,
            Self::Value => 72.0,
            Self::Entry => 84.0,
            Self::Liquidation => 74.0,
            Self::Leverage => 46.0,
            Self::Pnl => 78.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Wallet | Self::Market | Self::Side)
    }

    fn by(self) -> Option<By<Holding>> {
        Some(match self {
            // What a wallet is called is the user's to change.
            Self::Wallet => return None,
            Self::Market => By::Text(|row| Some(Cow::Borrowed(&row.coin))),
            Self::Side => By::Text(|row| Some(Cow::Borrowed(row.side()))),
            Self::Value => By::Figure(|row| row.value),
            Self::Entry => By::Figure(|row| row.held.entry_price),
            Self::Liquidation => By::Figure(|row| row.away().map(f64::abs)),
            Self::Leverage => By::Figure(|row| row.held.leverage),
            Self::Pnl => By::Figure(|row| row.held.pnl_30d),
        })
    }
}

/// A column of the changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeColumn {
    Time,
    Wallet,
    Market,
    Kind,
    From,
    To,
    Value,
    Price,
    Pnl,
}

impl Choice for ChangeColumn {
    const ALL: &'static [Self] = &[
        Self::Time,
        Self::Wallet,
        Self::Market,
        Self::Kind,
        Self::From,
        Self::To,
        Self::Value,
        Self::Price,
        Self::Pnl,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Wallet => "wallet",
            Self::Market => "market",
            Self::Kind => "change",
            Self::From => "from",
            Self::To => "to",
            Self::Value => "value",
            Self::Price => "price",
            Self::Pnl => "pnl30d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Wallet => "Wallet",
            Self::Market => "Market",
            Self::Kind => "Change",
            Self::From => "From",
            Self::To => "To",
            Self::Value => "Worth",
            Self::Price => "Mark",
            Self::Pnl => "30D PnL",
        }
    }
}

impl Arranged for ChangeColumn {
    fn always(self) -> bool {
        self == Self::Wallet
    }

    fn starts(self) -> bool {
        self != Self::Price
    }
}

impl table::Column for ChangeColumn {
    type Row = Moved;

    const DEFAULT: Self = Self::Time;
    const NAME: Self = Self::Wallet;

    fn hint(self) -> &'static str {
        match self {
            Self::Time => "When it was noticed. Each wallet is read every few minutes.",
            Self::Wallet => "Whose position it is. A press opens the wallet's card.",
            Self::Market => "What the position is in, and on which exchange.",
            Self::Kind => "What was done to the position.",
            Self::From => "What the wallet held before, in the coin. A short is below zero.",
            Self::To => "What it holds since, in the coin. A short is below zero.",
            Self::Value => "What the change is worth in US dollars, not the whole position.",
            Self::Price => {
                "The mark price when it was noticed, which is not what the wallet traded at."
            }
            Self::Pnl => {
                "What the wallet made over the last 30 days on the exchange, in US dollars."
            }
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Time => 98.0,
            Self::Wallet => 110.0,
            Self::Market => 96.0,
            Self::Value => 72.0,
            Self::Pnl => 78.0,
            Self::Kind | Self::From | Self::To | Self::Price => 84.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Time | Self::Wallet | Self::Market | Self::Kind)
    }

    fn by(self) -> Option<By<Moved>> {
        Some(match self {
            Self::Wallet => return None,
            Self::Time => By::Figure(|row| Some(row.change.before_ms)),
            Self::Market => By::Text(|row| Some(Cow::Borrowed(&row.coin))),
            Self::Kind => By::Text(|row| Some(Cow::Borrowed(row.did()))),
            // Coins of different markets are no measure of each other: their
            // worth is.
            Self::From | Self::To => return None,
            Self::Value => By::Figure(|row| row.change.notional),
            Self::Price => By::Figure(|row| row.change.mark_price),
            Self::Pnl => By::Figure(|row| row.change.pnl_30d),
        })
    }
}

/// One table's order and columns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(bound = "C: Choice")]
pub(crate) struct Arrangement<C> {
    #[serde(flatten)]
    sorting: Sort<C>,
    #[serde(flatten)]
    shown: ColumnChoice<C>,
    #[serde(flatten)]
    order: ColumnOrder<C>,
}

impl<C> Default for Arrangement<C> {
    fn default() -> Self {
        Self {
            sorting: Sort::default(),
            shown: ColumnChoice::default(),
            order: ColumnOrder::default(),
        }
    }
}

impl<C: table::Column + Arranged> Arrangement<C> {
    fn read(saved: Option<&Value>) -> Self {
        let nothing = Map::new();
        let members = saved.and_then(Value::as_object).unwrap_or(&nothing);
        Self {
            sorting: Sort::read(saved.unwrap_or(&Value::Null)),
            shown: ColumnChoice::read(members),
            order: ColumnOrder::read(members),
        }
        .ordered_by_what_shows()
    }

    /// The columns shown, in order.
    fn columns(&self) -> Vec<C> {
        self.order.arranged(|column| self.shows(column))
    }

    pub fn shows(&self, column: C) -> bool {
        self.shown.shows(column)
    }

    /// It with `column` shown or hidden; `None` when it is the last one that
    /// can be hidden.
    pub fn toggled(&self, column: C) -> Option<Self> {
        let shown = self.shown.toggled(column)?;
        let next = Self {
            shown,
            ..self.clone()
        };
        Some(next.ordered_by_what_shows())
    }

    /// It ordered as a new table is when the column it is ordered by does
    /// not show.
    fn ordered_by_what_shows(mut self) -> Self {
        if !self.shows(self.sorting.column()) {
            self.sorting = Sort::default();
        }
        self
    }
}

impl<C: table::Column + Arranged + std::fmt::Debug> TableSettings for Arrangement<C>
where
    Self: KindSettings,
{
    type Column = C;

    const ARRANGING: Option<Arranging<Self, C>> = Some(Arranging {
        shown: Self::columns,
        order: |settings| &settings.order,
        with_order: |settings, order| Self { order, ..settings },
    });

    fn sorting(&self) -> Sort<C> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<C>) -> Self {
        self.sorting = sorting;
        self
    }
}

/// A table's order and columns as the settings of that table alone, which
/// the view gives it ([`TabContext::project`](crate::widgets::TabContext::project)).
impl KindSettings for Arrangement<PositionColumn> {
    fn of(settings: &WidgetSettings) -> Option<&Self> {
        LargePositionsSettings::of(settings).map(|settings| &settings.positions)
    }

    fn wrap(self) -> WidgetSettings {
        LargePositionsSettings::default()
            .with_positions(self)
            .wrap()
    }
}

impl KindSettings for Arrangement<ChangeColumn> {
    fn of(settings: &WidgetSettings) -> Option<&Self> {
        LargePositionsSettings::of(settings).map(|settings| &settings.changes)
    }

    fn wrap(self) -> WidgetSettings {
        LargePositionsSettings::default().with_changes(self).wrap()
    }
}

/// One Large Positions' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct LargePositionsSettings {
    /// `None` is every coin.
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<String>,
    /// `None` is [`VENUES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    venues: Option<Vec<&'static str>>,
    /// `None` is the positions.
    #[serde(
        rename = "view",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    list: Option<List>,
    /// `None` is 100,000.
    #[serde(
        rename = "minNotional",
        skip_serializing_if = "Option::is_none",
        serialize_with = "in_dollars"
    )]
    least: Option<Least>,
    #[serde(skip_serializing_if = "is_default")]
    positions: Arrangement<PositionColumn>,
    #[serde(skip_serializing_if = "is_default")]
    changes: Arrangement<ChangeColumn>,
    #[serde(flatten)]
    link: WidgetLink,
}

fn in_dollars<S: Serializer>(least: &Option<Least>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(least.unwrap_or_default().dollars())
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl From<Value> for LargePositionsSettings {
    fn from(value: Value) -> Self {
        let list = choice::read(&value, "view", List::default());
        let Value::Object(members) = value else {
            return Self::default();
        };
        let asset = members.get("asset").and_then(Value::as_str);
        let saved = members.get("venues").and_then(Value::as_array);
        let named = |venue: &str| {
            let mut saved = saved.into_iter().flatten().filter_map(Value::as_str);
            saved.any(|saved| saved == venue)
        };
        let venues = COUNTED.into_iter().filter(|venue| named(venue)).collect();
        Self {
            positions: Arrangement::read(members.get("positions")),
            changes: Arrangement::read(members.get("changes")),
            link: WidgetLink::read(&members),
            ..Self::default()
        }
        .with_asset(asset)
        .with_venues(venues)
        .with_list(list)
        .with_least(Least::read(members.get("minNotional")))
    }
}

impl LargePositionsSettings {
    /// The coin whose positions show; none is every one.
    pub fn asset(&self) -> Option<&str> {
        self.asset.as_deref()
    }

    /// These settings showing `asset`, or every coin.
    #[must_use]
    pub fn with_asset(mut self, asset: Option<&str>) -> Self {
        let asset = asset.map(|asset| asset.trim().chars().take(ASSET_LIMIT).collect::<String>());
        self.asset = asset.filter(|asset| !asset.is_empty());
        self
    }

    /// The exchanges shown.
    pub fn venues(&self) -> &[&'static str] {
        self.venues.as_deref().unwrap_or(&VENUES)
    }

    /// These settings showing `venues`, in [`COUNTED`]'s order (none:
    /// [`VENUES`]).
    fn with_venues(mut self, venues: Vec<&'static str>) -> Self {
        self.venues = (!venues.is_empty() && venues != VENUES).then_some(venues);
        self
    }

    /// These settings with `venue` shown or left out; the last one stays.
    #[must_use]
    pub fn toggled(self, venue: &'static str) -> Self {
        let shown = self.venues();
        let venues: Vec<&'static str> = COUNTED
            .into_iter()
            .filter(|kept| shown.contains(kept) != (*kept == venue))
            .collect();
        if venues.is_empty() {
            return self;
        }
        self.with_venues(venues)
    }

    /// What the table is of.
    pub fn list(&self) -> List {
        self.list.unwrap_or_default()
    }

    #[must_use]
    pub fn with_list(mut self, list: List) -> Self {
        self.list = choice::kept(list, List::default());
        self
    }

    /// The least a row is worth.
    pub fn least(&self) -> Least {
        self.least.unwrap_or_default()
    }

    #[must_use]
    pub fn with_least(mut self, least: Least) -> Self {
        self.least = choice::kept(least, Least::default());
        self
    }

    pub fn positions(&self) -> &Arrangement<PositionColumn> {
        &self.positions
    }

    #[must_use]
    pub fn with_positions(mut self, positions: Arrangement<PositionColumn>) -> Self {
        self.positions = positions;
        self
    }

    pub fn changes(&self) -> &Arrangement<ChangeColumn> {
        &self.changes
    }

    #[must_use]
    pub fn with_changes(mut self, changes: Arrangement<ChangeColumn>) -> Self {
        self.changes = changes;
        self
    }

    /// The link color its markets are sent to, if any.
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
