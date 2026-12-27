//! The DeFi Protocols' settings, saved in its tab's record:
//!
//! - `list`: `"chains"`; the protocols while left out;
//! - `chain`: the chain whose protocols are listed (`"Solana"`); every
//!   chain's while left out;
//! - `category`: the DefiLlama category listed (`"Derivatives"`); every
//!   category while left out;
//! - `sort` and `reversed`: the table's order ([`Sort`]), by a column's id
//!   (`"name"`, `"change7d"`); by TVL, largest first, while left out;
//! - `chainSort` and `chainReversed`: the chains' order, the same way.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: a column it does not know is the TVL, a category or a chain
//! that is not text is every one.

use std::borrow::Cow;

use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

use crate::{
    data::ferris::defillama::{Chain, ProtocolRow},
    widgets::{
        WidgetSettings,
        common::{
            choice::{self, Choice, Offer, save},
            table::{self, By, Sort, TableSettings},
        },
        host::KindSettings,
    },
};

/// The longest category or chain kept: DefiLlama's run to about thirty
/// characters.
const MAX_NAME: usize = 64;

/// Which list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum List {
    #[default]
    Protocols,
    Chains,
}

impl Choice for List {
    const ALL: &'static [Self] = &[Self::Protocols, Self::Chains];

    fn id(self) -> &'static str {
        match self {
            Self::Protocols => "protocols",
            Self::Chains => "chains",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Protocols => "Protocols",
            Self::Chains => "Chains",
        }
    }
}

/// A column of the protocols. The rank is the TVL's order already, so the
/// rows are not ordered by it; the chains are, by how many they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    /// The protocol's place by TVL among what is listed.
    Rank,
    Name,
    Tvl,
    Change1h,
    Change1d,
    Change7d,
    Category,
    Chains,
    Mcap,
    McapTvl,
}

impl Choice for Column {
    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Tvl,
        Self::Change1h,
        Self::Change1d,
        Self::Change7d,
        Self::Category,
        Self::Chains,
        Self::Mcap,
        Self::McapTvl,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Tvl => "tvl",
            Self::Change1h => "change1h",
            Self::Change1d => "change1d",
            Self::Change7d => "change7d",
            Self::Category => "category",
            Self::Chains => "chains",
            Self::Mcap => "mcap",
            Self::McapTvl => "mcapTvl",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Name",
            Self::Tvl => "TVL",
            Self::Change1h => "1H",
            Self::Change1d => "1D",
            Self::Change7d => "7D",
            Self::Category => "Category",
            Self::Chains => "Chains",
            Self::Mcap => "Mcap",
            Self::McapTvl => "Mcap/TVL",
        }
    }
}

impl table::Column for Column {
    type Row = ProtocolRow;

    const DEFAULT: Self = Self::Tvl;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place by TVL among the protocols listed",
            Self::Name => "The protocol, and its token's symbol",
            Self::Tvl => {
                "Total value locked on all of a protocol's chains, in US dollars. For a CEX: the \
                 assets in its known wallets"
            }
            Self::Change1h => "How its TVL moved over the last hour",
            Self::Change1d => "How its TVL moved over the last day",
            Self::Change7d => "How its TVL moved over the last week",
            Self::Category => "DefiLlama's category",
            Self::Chains => "The chains it is on: the first, and how many more",
            Self::Mcap => "Its token's market capitalization, in US dollars",
            Self::McapTvl => "Its token's market capitalization over its TVL",
        }
    }

    /// The name's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Rank => 40.0,
            Self::Name => 170.0,
            Self::Tvl | Self::Mcap | Self::McapTvl => 80.0,
            Self::Change1h | Self::Change1d | Self::Change7d => 72.0,
            Self::Category => 140.0,
            Self::Chains => 130.0,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Category | Self::Chains)
    }

    fn by(self) -> Option<By<ProtocolRow>> {
        Some(match self {
            Self::Rank => return None,
            Self::Name => By::Text(|row| Some(Cow::Borrowed(&row.name))),
            Self::Tvl => By::Figure(|row| row.tvl),
            Self::Change1h => By::Figure(|row| row.change_1h),
            Self::Change1d => By::Figure(|row| row.change_1d),
            Self::Change7d => By::Figure(|row| row.change_7d),
            Self::Category => By::Text(|row| row.category.as_deref().map(Cow::Borrowed)),
            Self::Chains => {
                By::Figure(|row| (!row.chains.is_empty()).then_some(row.chains.len() as f64))
            }
            Self::Mcap => By::Figure(|row| row.mcap),
            Self::McapTvl => By::Figure(ProtocolRow::mcap_to_tvl),
        })
    }
}

/// A column of the chains. The rank is the TVL's order already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChainColumn {
    Rank,
    Name,
    Tvl,
    DexVolume24h,
    DexVolume30d,
    AppFees,
    ChainFees,
    Stablecoins,
    StablecoinsChange,
}

impl Choice for ChainColumn {
    const ALL: &'static [Self] = &[
        Self::Rank,
        Self::Name,
        Self::Tvl,
        Self::DexVolume24h,
        Self::DexVolume30d,
        Self::AppFees,
        Self::ChainFees,
        Self::Stablecoins,
        Self::StablecoinsChange,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Name => "name",
            Self::Tvl => "tvl",
            Self::DexVolume24h => "dexVolume24h",
            Self::DexVolume30d => "dexVolume30d",
            Self::AppFees => "appFees24h",
            Self::ChainFees => "chainFees24h",
            Self::Stablecoins => "stablecoins",
            Self::StablecoinsChange => "stablecoinsChange7d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rank => "#",
            Self::Name => "Chain",
            Self::Tvl => "TVL",
            Self::DexVolume24h => "DEX 24H",
            Self::DexVolume30d => "DEX 30D",
            Self::AppFees => "App Fees 24H",
            Self::ChainFees => "Chain Fees 24H",
            Self::Stablecoins => "Stables",
            Self::StablecoinsChange => "Stables 7D",
        }
    }
}

impl table::Column for ChainColumn {
    type Row = Chain;

    const DEFAULT: Self = Self::Tvl;
    const NAME: Self = Self::Name;

    fn hint(self) -> &'static str {
        match self {
            Self::Rank => "Place by TVL among every chain",
            Self::Name => "The chain, and its token's symbol. A press lists its protocols",
            Self::Tvl => "Total value locked on the chain, in US dollars",
            Self::DexVolume24h => {
                "What was traded on its decentralized exchanges over the last day, in US dollars"
            }
            Self::DexVolume30d => {
                "What was traded on its decentralized exchanges over the last 30 days, in US dollars"
            }
            Self::AppFees => "What users paid the apps on it over the last day, in US dollars",
            Self::ChainFees => {
                "What users paid the chain itself for transactions over the last day, in US dollars"
            }
            Self::Stablecoins => "The dollar stablecoins on it, in US dollars",
            Self::StablecoinsChange => "How its dollar stablecoins moved over the last week",
        }
    }

    /// The name's is its narrowest.
    fn width(self) -> f32 {
        match self {
            Self::Rank => 40.0,
            Self::Name => 150.0,
            Self::Tvl | Self::DexVolume24h | Self::DexVolume30d | Self::Stablecoins => 80.0,
            Self::AppFees => 100.0,
            Self::ChainFees => 114.0,
            Self::StablecoinsChange => 90.0,
        }
    }

    fn numeric(self) -> bool {
        self != Self::Name
    }

    fn by(self) -> Option<By<Chain>> {
        Some(match self {
            Self::Rank => return None,
            Self::Name => By::Text(|row| Some(Cow::Borrowed(&row.name))),
            Self::Tvl => By::Figure(|row| row.tvl),
            Self::DexVolume24h => By::Figure(|row| row.dex_volume_24h),
            Self::DexVolume30d => By::Figure(|row| row.dex_volume_30d),
            Self::AppFees => By::Figure(|row| row.app_fees_24h),
            Self::ChainFees => By::Figure(|row| row.chain_fees_24h),
            Self::Stablecoins => By::Figure(|row| row.stablecoins),
            Self::StablecoinsChange => By::Figure(|row| row.stablecoins_change_7d),
        })
    }
}

/// The names the chains' order is saved under, beside the protocols'.
const CHAIN_SORT: &str = "chainSort";
const CHAIN_REVERSED: &str = "chainReversed";

/// The order of the chains, as the settings of their own table, which the
/// view gives it ([`TabContext::project`](crate::widgets::TabContext::project)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChainsOrder(Sort<ChainColumn>);

impl Serialize for ChainsOrder {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut saved = serializer.serialize_map(None)?;
        if let Some(column) = choice::kept(self.0.column(), table::Column::DEFAULT) {
            saved.serialize_entry(CHAIN_SORT, column.id())?;
        }
        if self.0.reversed() {
            saved.serialize_entry(CHAIN_REVERSED, &true)?;
        }
        saved.end()
    }
}

impl KindSettings for ChainsOrder {
    fn of(settings: &WidgetSettings) -> Option<&Self> {
        DefiProtocolsSettings::of(settings).map(|settings| &settings.chains)
    }

    fn wrap(self) -> WidgetSettings {
        DefiProtocolsSettings::default().with_chains(self).wrap()
    }
}

impl TableSettings for ChainsOrder {
    type Column = ChainColumn;

    fn sorting(&self) -> Sort<ChainColumn> {
        self.0
    }

    fn with_sorting(self, sorting: Sort<ChainColumn>) -> Self {
        Self(sorting)
    }
}

/// `name` as the settings keep one: `None` for none, and for one too long
/// to be DefiLlama's.
fn kept(name: Option<&str>) -> Option<String> {
    name.map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= MAX_NAME)
        .map(str::to_owned)
}

/// One DeFi Protocols' settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DefiProtocolsSettings {
    /// `None` is the protocols.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    list: Option<List>,
    /// `None` lists every chain's protocols.
    #[serde(skip_serializing_if = "Option::is_none")]
    chain: Option<String>,
    /// `None` lists every category.
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<String>,
    #[serde(flatten)]
    sorting: Sort<Column>,
    #[serde(flatten)]
    chains: ChainsOrder,
}

impl From<Value> for DefiProtocolsSettings {
    fn from(value: Value) -> Self {
        Self {
            sorting: Sort::read(&value),
            chains: ChainsOrder(Sort::read_as(&value, CHAIN_SORT, CHAIN_REVERSED)),
            ..Self::default()
        }
        .with_list(choice::read(&value, "list", List::default()))
        .with_chain(value.get("chain").and_then(Value::as_str))
        .with_category(value.get("category").and_then(Value::as_str))
    }
}

impl TableSettings for DefiProtocolsSettings {
    type Column = Column;

    fn sorting(&self) -> Sort<Column> {
        self.sorting
    }

    fn with_sorting(mut self, sorting: Sort<Column>) -> Self {
        self.sorting = sorting;
        self
    }
}

/// The list as the bar's select picks it.
pub(super) const LIST: Offer<DefiProtocolsSettings, List> = Offer {
    name: "List",
    choices: List::ALL,
    read: DefiProtocolsSettings::list,
    write: DefiProtocolsSettings::with_list,
};

impl DefiProtocolsSettings {
    pub fn list(&self) -> List {
        self.list.unwrap_or_default()
    }

    #[must_use]
    pub fn with_list(mut self, list: List) -> Self {
        self.list = choice::kept(list, List::default());
        self
    }

    /// The chain whose protocols are listed; `None` for every one's.
    pub fn chain(&self) -> Option<&str> {
        self.chain.as_deref()
    }

    /// These settings listing the protocols on `chain`, or on every one.
    #[must_use]
    pub fn with_chain(mut self, chain: Option<&str>) -> Self {
        self.chain = kept(chain);
        self
    }

    pub fn chains(&self) -> ChainsOrder {
        self.chains
    }

    #[must_use]
    pub fn with_chains(mut self, order: ChainsOrder) -> Self {
        self.chains = order;
        self
    }

    /// The category listed; `None` for every one.
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }

    /// These settings listing `category`, or every one.
    #[must_use]
    pub fn with_category(mut self, category: Option<&str>) -> Self {
        self.category = kept(category);
        self
    }
}
