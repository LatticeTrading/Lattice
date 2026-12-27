//! The Top Traders' settings, saved in its tab's record:
//!
//! - `list`: `"vaults"`; the traders while left out;
//! - `period`: what the gains and the volume are of (`"day"`, `"week"`,
//!   `"allTime"`; a month while left out);
//! - `minValue`: the least a row is worth, in US dollars: an account's value
//!   or what is in a vault (one of [`Least`]'s; 10,000 while left out);
//! - `traders` and `vaults`: each list's order, an object of its `sort` and
//!   `reversed` ([`Sort`]): by PnL and by TVL, largest first, while left
//!   out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is its default.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::{
    data::{
        ferris::rankings::{Trader, Vault},
        portfolio::Period,
    },
    widgets::{
        WidgetSettings,
        common::{
            choice::{self, Choice, Offer, save},
            table::{self, By, Sort, TableSettings},
        },
        host::KindSettings,
    },
};

/// The period, and the least a row is worth, until told otherwise.
const DEFAULT_PERIOD: Period = Period::Month;
const DEFAULT_LEAST: Least = Least::TenThousand;

/// Which list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum List {
    #[default]
    Traders,
    Vaults,
}

impl Choice for List {
    const ALL: &'static [Self] = &[Self::Traders, Self::Vaults];

    fn id(self) -> &'static str {
        match self {
            Self::Traders => "traders",
            Self::Vaults => "vaults",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Traders => "Traders",
            Self::Vaults => "Vaults",
        }
    }
}

/// The least a row is worth, as the panel offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Least {
    Nothing,
    Thousand,
    TenThousand,
    HundredThousand,
    Million,
}

impl Least {
    /// In US dollars.
    pub fn dollars(self) -> u32 {
        match self {
            Self::Nothing => 0,
            Self::Thousand => 1_000,
            Self::TenThousand => 10_000,
            Self::HundredThousand => 100_000,
            Self::Million => 1_000_000,
        }
    }

    /// The largest offered that is no more than a saved figure; the default
    /// for what is no such figure.
    fn read(saved: Option<&Value>) -> Self {
        let Some(asked) = saved.and_then(Value::as_f64).filter(|asked| *asked >= 0.0) else {
            return DEFAULT_LEAST;
        };
        let offered = Self::ALL.iter().rev();
        offered
            .copied()
            .find(|least| f64::from(least.dollars()) <= asked)
            .unwrap_or(DEFAULT_LEAST)
    }
}

impl Choice for Least {
    const ALL: &'static [Self] = &[
        Self::Nothing,
        Self::Thousand,
        Self::TenThousand,
        Self::HundredThousand,
        Self::Million,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Nothing => "0",
            Self::Thousand => "1000",
            Self::TenThousand => "10000",
            Self::HundredThousand => "100000",
            Self::Million => "1000000",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Nothing => "Any",
            Self::Thousand => "$1K",
            Self::TenThousand => "$10K",
            Self::HundredThousand => "$100K",
            Self::Million => "$1M",
        }
    }
}

/// A column of the traders, whose order Ferris makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TraderColumn {
    /// The row's place in the order shown.
    Rank,
    Name,
    Value,
    Pnl,
    Roi,
    Volume,
}

/// A column of the vaults, whose order Ferris makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VaultColumn {
    Rank,
    Name,
    Tvl,
    Apr,
    Pnl,
    Age,
    Leader,
}

/// A column of a list Ferris orders.
pub(super) trait RankedColumn: table::Column {
    /// What Ferris calls the order, and whether it runs the other way: the
    /// oldest vault is the one made first.
    fn asked(self) -> (&'static str, bool);
}

impl RankedColumn for TraderColumn {
    fn asked(self) -> (&'static str, bool) {
        let sort = match self {
            Self::Value => "accountValue",
            Self::Roi => "roi",
            Self::Volume => "volume",
            Self::Rank | Self::Name | Self::Pnl => "pnl",
        };
        (sort, false)
    }
}

impl RankedColumn for VaultColumn {
    fn asked(self) -> (&'static str, bool) {
        match self {
            Self::Apr => ("apr", false),
            Self::Pnl => ("pnl", false),
            Self::Age => ("createdAt", true),
            Self::Rank | Self::Name | Self::Tvl | Self::Leader => ("tvl", false),
        }
    }
}

impl Choice for TraderColumn {
    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Value,
        Self::Pnl,
        Self::Roi,
        Self::Volume,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Value => "accountValue",
            Self::Pnl => "pnl",
            Self::Roi => "roi",
            Self::Volume => "volume",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Trader",
            Self::Value => "Account Value",
            Self::Pnl => "PnL",
            Self::Roi => "ROI",
            Self::Volume => "Volume",
        }
    }
}

impl Choice for VaultColumn {
    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Tvl,
        Self::Apr,
        Self::Pnl,
        Self::Age,
        Self::Leader,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Tvl => "tvl",
            Self::Apr => "apr",
            Self::Pnl => "pnl",
            Self::Age => "age",
            Self::Leader => "leader",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Vault",
            Self::Tvl => "TVL",
            Self::Apr => "APR",
            Self::Pnl => "PnL",
            Self::Age => "Age",
            Self::Leader => "Leader",
        }
    }
}

impl table::Column for TraderColumn {
    type Row = Trader;

    const DEFAULT: Self = Self::Pnl;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place in the order shown",
            Self::Name => {
                "Your name for the wallet, the one it chose on Hyperliquid, or its address"
            }
            Self::Value => {
                "What the leaderboard says the account is worth, in US dollars: more than its perpetuals' \
                 balance where it holds other coins"
            }
            Self::Pnl => "What it made over the period, in US dollars",
            Self::Roi => "What it made over the period against what it had",
            Self::Volume => "What it traded over the period, in US dollars",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Rank => 36.0,
            Self::Name => 150.0,
            Self::Value => 110.0,
            Self::Pnl | Self::Roi | Self::Volume => 90.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Name
    }

    /// Which of them order the list: Ferris does it, over the whole of it.
    fn by(self) -> Option<By<Trader>> {
        Some(By::Figure(match self {
            Self::Rank | Self::Name => return None,
            Self::Value => |row| row.account_value,
            Self::Pnl => |row| row.pnl,
            Self::Roi => |row| row.roi,
            Self::Volume => |row| row.volume,
        }))
    }
}

impl table::Column for VaultColumn {
    type Row = Vault;

    const DEFAULT: Self = Self::Tvl;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place in the order shown",
            Self::Name => "Your name for the vault, or its own",
            Self::Tvl => "What is in the vault, in US dollars, with what is in the vaults under it",
            Self::Apr => "What it returned lately, as a year's rate",
            Self::Pnl => "What it made over the period, in US dollars",
            Self::Age => "How long ago it was made",
            Self::Leader => "The wallet that runs it",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Rank => 36.0,
            Self::Name => 150.0,
            Self::Tvl | Self::Apr | Self::Pnl => 84.0,
            Self::Age => 72.0,
            Self::Leader => 108.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Leader)
    }

    fn by(self) -> Option<By<Vault>> {
        Some(By::Figure(match self {
            Self::Rank | Self::Name | Self::Leader => return None,
            Self::Tvl => |row| row.tvl,
            Self::Apr => |row| row.apr,
            Self::Pnl => |row| row.pnl,
            Self::Age => |row| row.created_ms.map(|made| -made),
        }))
    }
}

/// The order of the traders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct TradersOrder(Sort<TraderColumn>);

/// The order of the vaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct VaultsOrder(Sort<VaultColumn>);

/// One Top Traders' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct TopTradersSettings {
    /// `None` is the traders.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    list: Option<List>,
    /// `None` is a month.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    period: Option<Period>,
    /// `None` is 10,000.
    #[serde(
        rename = "minValue",
        skip_serializing_if = "Option::is_none",
        serialize_with = "in_dollars"
    )]
    least: Option<Least>,
    #[serde(skip_serializing_if = "is_default")]
    traders: TradersOrder,
    #[serde(skip_serializing_if = "is_default")]
    vaults: VaultsOrder,
}

fn in_dollars<S: Serializer>(least: &Option<Least>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(least.unwrap_or(DEFAULT_LEAST).dollars())
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl From<Value> for TopTradersSettings {
    fn from(value: Value) -> Self {
        let order = |name: &str| value.get(name).unwrap_or(&Value::Null);
        Self {
            traders: TradersOrder(Sort::read(order("traders"))),
            vaults: VaultsOrder(Sort::read(order("vaults"))),
            ..Self::default()
        }
        .with_list(choice::read(&value, "list", List::default()))
        .with_period(choice::read(&value, "period", DEFAULT_PERIOD))
        .with_least(Least::read(value.get("minValue")))
    }
}

/// The settings' choices as the controls pick them.
pub(super) const LIST: Offer<TopTradersSettings, List> = Offer {
    name: "List",
    choices: List::ALL,
    read: TopTradersSettings::list,
    write: TopTradersSettings::with_list,
};
pub(super) const PERIOD: Offer<TopTradersSettings, Period> = Offer {
    name: "Period",
    choices: &Period::ALL,
    read: TopTradersSettings::period,
    write: TopTradersSettings::with_period,
};
pub(super) const LEAST: Offer<TopTradersSettings, Least> = Offer {
    name: "Worth at least",
    choices: Least::ALL,
    read: TopTradersSettings::least,
    write: TopTradersSettings::with_least,
};

impl TopTradersSettings {
    pub fn list(&self) -> List {
        self.list.unwrap_or_default()
    }

    #[must_use]
    pub fn with_list(mut self, list: List) -> Self {
        self.list = choice::kept(list, List::default());
        self
    }

    /// What the gains and the volume are of.
    pub fn period(&self) -> Period {
        self.period.unwrap_or(DEFAULT_PERIOD)
    }

    #[must_use]
    pub fn with_period(mut self, period: Period) -> Self {
        self.period = choice::kept(period, DEFAULT_PERIOD);
        self
    }

    /// The least a row is worth.
    pub fn least(&self) -> Least {
        self.least.unwrap_or(DEFAULT_LEAST)
    }

    #[must_use]
    pub fn with_least(mut self, least: Least) -> Self {
        self.least = choice::kept(least, DEFAULT_LEAST);
        self
    }

    pub fn traders(&self) -> TradersOrder {
        self.traders
    }

    #[must_use]
    pub fn with_traders(mut self, order: TradersOrder) -> Self {
        self.traders = order;
        self
    }

    pub fn vaults(&self) -> VaultsOrder {
        self.vaults
    }

    #[must_use]
    pub fn with_vaults(mut self, order: VaultsOrder) -> Self {
        self.vaults = order;
        self
    }
}

/// A list's order as the settings of its own table, which the view gives it
/// ([`TabContext::project`](crate::widgets::TabContext::project)).
impl KindSettings for TradersOrder {
    fn of(settings: &WidgetSettings) -> Option<&Self> {
        TopTradersSettings::of(settings).map(|settings| &settings.traders)
    }

    fn wrap(self) -> WidgetSettings {
        TopTradersSettings::default().with_traders(self).wrap()
    }
}

impl KindSettings for VaultsOrder {
    fn of(settings: &WidgetSettings) -> Option<&Self> {
        TopTradersSettings::of(settings).map(|settings| &settings.vaults)
    }

    fn wrap(self) -> WidgetSettings {
        TopTradersSettings::default().with_vaults(self).wrap()
    }
}

impl TableSettings for TradersOrder {
    type Column = TraderColumn;

    fn sorting(&self) -> Sort<TraderColumn> {
        self.0
    }

    fn with_sorting(self, sorting: Sort<TraderColumn>) -> Self {
        Self(sorting)
    }
}

impl TableSettings for VaultsOrder {
    type Column = VaultColumn;

    fn sorting(&self) -> Sort<VaultColumn> {
        self.0
    }

    fn with_sorting(self, sorting: Sort<VaultColumn>) -> Self {
        Self(sorting)
    }
}
