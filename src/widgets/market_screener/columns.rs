//! The screener's columns: what each shows, how a cell reads, and how rows
//! sort by it (the old app's `MarketScreener` `COLUMNS`, `metric` and
//! `MetricCell`).
//!
//! Values keep their native units. A cell never converts a price into
//! another basis, and a sort never ranks unlike units against each other:
//! rows sort within groups of the same unit, missing values last. Exact
//! values, units and where they came from are in each cell's tooltip
//! ([`tooltip`]).

use std::{borrow::Cow, cmp::Ordering, collections::HashMap, fmt::Write as _, hash::Hash, rc::Rc};

use serde::{Serialize, Serializer};

use crate::{
    data::ferris::{
        AssetClass, CapabilityState, Filed, Product,
        market_stats::{FieldState, StatsField, StatsFieldName, StatsFields},
        recorder::{self, Missing, Recorded, RecordedMarket},
        universe::{Derived, Family, Row, Universe},
        us_close::UsClose,
    },
    data::net::QueryState,
    format,
    widgets::common::{choice::Choice, table::columns::Arranged},
};

/// A column of the screener. Saved by its [`Choice::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Column {
    Exchange,
    Symbol,
    Quote,
    Family,
    /// What it is a price of: crypto, a stock, a commodity.
    Class,
    MarkPrice,
    LastPrice,
    IndexPrice,
    /// The 24h price change (Lattice's own column, 2026-12-10: the old
    /// app's statistics carried none).
    Change24h,
    /// How far the mark price is from what it was when New York's stock
    /// exchanges last closed.
    SinceUsClose,
    Funding1h,
    Funding8h,
    Funding1d,
    FundingApr,
    Settled1h,
    VolumeQuote,
    VolumeUsd,
    VolumeBase,
    OiBase,
    OiQuote,
    /// Open interest against what rests within 1% of the price.
    OiDepth,
}

/// A funding column's period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Period {
    OneHour,
    EightHours,
    OneDay,
    Annualized,
}

impl Period {
    fn basis(self) -> &'static str {
        match self {
            Self::OneHour => "oneHourPercent",
            Self::EightHours => "eightHourPercent",
            Self::OneDay => "oneDayPercent",
            Self::Annualized => "annualizedPercent",
        }
    }
}

/// Which denomination of a volume or open interest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Denomination {
    Base,
    Quote,
}

/// What a column shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Exchange,
    Symbol,
    Quote,
    Family,
    Class,
    Price(StatsFieldName),
    Funding(StatsFieldName, Period),
    Volume(Denomination),
    UsdVolume,
    OpenInterest(Denomination),
    /// The 24h price change, in percent.
    Change,
    /// The change since the last New York close, in percent.
    SinceClose,
    Crowding,
}

/// What the cells are read from.
pub(super) struct Data {
    pub universe: Rc<Universe>,
    /// Each exchange's prices at the last New York close.
    closes: Vec<(String, Answer<UsClose>)>,
    /// What Ferris's recorder has of the markets, as of the universe.
    recorded: Result<Option<Rc<Recorded>>, Missing>,
}

/// What the columns besides the statistics' read, each by a request of its
/// own: there only while the column shows.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Beside {
    pub closes: Vec<(String, Answer<UsClose>)>,
    pub recorded: Option<Answer<Recorded>>,
}

/// What a request last answered: equal while that is the same value and
/// error, so a fetch merely starting changes nothing.
#[derive(Clone)]
pub(super) struct Answer<T>(pub QueryState<T>);

impl<T> PartialEq for Answer<T> {
    fn eq(&self, other: &Self) -> bool {
        let at = |answer: &Self| answer.0.data.as_ref().map(Rc::as_ptr);
        at(self) == at(other) && self.0.error == other.0.error
    }
}

/// A market's open interest against what rests within 1% of its price.
struct Crowding<'a> {
    market: &'a RecordedMarket,
    /// How many times over the thinner side's orders it is.
    times: f64,
    /// At most that: the book read ends before 1%.
    at_most: bool,
}

/// The open interest, in dollars, from which Ferris records a market's book.
const BOOKS_FROM: f64 = 5_000_000.0;

impl Data {
    pub fn new(universe: Rc<Universe>, beside: Beside) -> Self {
        let recorded = beside.recorded.map_or(Ok(None), |Answer(state)| {
            recorder::answer(&state, universe.evaluated_at)
        });
        Self {
            universe,
            closes: beside.closes,
            recorded,
        }
    }

    /// What the recorder has of `row`'s market.
    fn recorded(&self, row: &Row) -> Option<&RecordedMarket> {
        let (feed, market) = (self.universe.feed(row), self.universe.market(row));
        let recorded = self.recorded.as_ref().ok()?.as_ref()?;
        let recorded = recorded.market(&market.market_id)?;
        (recorded.exchange == feed.scope.exchange).then_some(recorded)
    }

    /// `row`'s open interest against its book.
    fn crowding(&self, row: &Row) -> Option<Crowding<'_>> {
        let market = self.recorded(row)?;
        let thinner = market.bids_usd?.min(market.asks_usd?);
        let times = market.oi_usd? / thinner;
        (thinner > 0.0 && times.is_finite()).then_some(Crowding {
            market,
            times,
            at_most: market.depth_complete == Some(false),
        })
    }

    /// Why `row` has none.
    fn uncrowded(&self, row: &Row) -> String {
        match &self.recorded {
            Ok(None) => return "Waiting for the recorded markets.".to_owned(),
            Err(Missing::Off) => {
                return "The server does not record the markets, so it has no depth of them."
                    .to_owned();
            }
            Err(Missing::Unserved) => {
                return "The server is too old to record the markets, so it has no depth of them."
                    .to_owned();
            }
            Err(Missing::Failed(why)) => {
                return format!("The recorded markets could not be read: {why}");
            }
            Err(Missing::Stale(Some(at))) => {
                return format!(
                    "Nothing has been recorded since {}.",
                    format::iso_time(Some(*at))
                );
            }
            Err(Missing::Stale(None)) => return "Nothing has been recorded yet.".to_owned(),
            // Of one market, which is looked for here.
            Err(
                Missing::Unlisted | Missing::NoInterest | Missing::Until(_) | Missing::Unmeasured,
            )
            | Ok(Some(_)) => {}
        }
        let Some(market) = self.recorded(row) else {
            return "The server has no recent value of this market.".to_owned();
        };
        match (market.oi_usd, market.bids_usd, market.asks_usd) {
            (Some(open), _, _) if open < BOOKS_FROM => {
                "Under $5M open: the books of such small markets are not recorded.".to_owned()
            }
            (None, _, _) => "Its open interest is not known.".to_owned(),
            (_, Some(_), Some(_)) => {
                "Nothing rested within 1% of the price on one side.".to_owned()
            }
            _ => "No order book of this market has been recorded yet; they are read once an hour."
                .to_owned(),
        }
    }

    /// What is known of `exchange`'s last New York close.
    fn close(&self, exchange: &str) -> Option<&Answer<UsClose>> {
        let mut closes = self.closes.iter();
        closes
            .find(|(of, _)| of == exchange)
            .map(|(_, answer)| answer)
    }

    /// What `row`'s market was worth at that close, and when it was.
    fn closed(&self, row: &Row) -> Option<(f64, f64)> {
        let (feed, market) = (self.universe.feed(row), self.universe.market(row));
        let close = self.close(&feed.scope.exchange)?.0.data.as_ref()?;
        close.price(&market.market_id)
    }

    /// Why there is no price of `row`'s market at that close.
    fn unclosed(&self, row: &Row) -> String {
        let exchange = &self.universe.feed(row).scope.exchange;
        let Some(Answer(answer)) = self.close(exchange) else {
            return "Waiting for the prices at the last New York close.".to_owned();
        };
        match (&answer.data, &answer.error) {
            (Some(close), _) => match close.closed_at {
                Some(at) => format!(
                    "No price of this market was recorded at the last New York close, {}.",
                    format::iso_time(Some(at))
                ),
                None => "No New York close has been recorded yet.".to_owned(),
            },
            (None, None) => "Waiting for the prices at the last New York close.".to_owned(),
            (None, Some(error)) if error.status == Some(404) => {
                "The server is too old to have the prices at the New York close.".to_owned()
            }
            (None, Some(error)) if error.code == "RECORDER_OFF" => {
                "The server does not record prices, so it has none at the New York close."
                    .to_owned()
            }
            (None, Some(error)) => format!(
                "The prices at the New York close could not be read: {}",
                error.message
            ),
        }
    }
}

impl AssetClass {
    /// What a market of it is.
    fn name(self) -> &'static str {
        match self {
            Self::Crypto => "Crypto",
            Self::Stock => "Stock",
            Self::Index => "Index",
            Self::Commodity => "Commodity",
            Self::Fx => "FX",
            Self::PreIpo => "Pre-IPO",
            Self::Rates => "Rates",
        }
    }
}

/// What rows sort by before the user picks a column, largest first:
/// estimated USD volume when perpetuals and futures both show (their quote
/// assets differ), else quote volume, as the old app did.
pub(super) fn default_sort(products: &[Product]) -> Sort {
    Sort {
        column: if products.len() > 1 {
            Column::VolumeUsd
        } else {
            Column::VolumeQuote
        },
        descending: true,
    }
}

/// A column to sort by and its direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Sort {
    /// The sort after pressing `column`'s title: the same column ascending
    /// turns descending, anything else sorts ascending by it.
    pub fn pressed(self, column: Column) -> Self {
        Self {
            column,
            descending: self.column == column && !self.descending,
        }
    }
}

impl Serialize for Column {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl Choice for Column {
    /// In the order they start in: exchange and symbol lead, the quote asset
    /// trails.
    const ALL: &'static [Self] = &[
        Self::Exchange,
        Self::Symbol,
        Self::Family,
        Self::Class,
        Self::MarkPrice,
        Self::LastPrice,
        Self::IndexPrice,
        Self::Change24h,
        Self::SinceUsClose,
        Self::Funding1h,
        Self::Funding8h,
        Self::Funding1d,
        Self::FundingApr,
        Self::Settled1h,
        Self::VolumeQuote,
        Self::VolumeUsd,
        Self::VolumeBase,
        Self::OiBase,
        Self::OiQuote,
        Self::OiDepth,
        Self::Quote,
    ];

    /// The old app's column id, where it had the column.
    fn id(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Symbol => "symbol",
            Self::Quote => "quote",
            Self::Family => "family",
            Self::Class => "class",
            Self::MarkPrice => "markPrice",
            Self::LastPrice => "lastPrice",
            Self::IndexPrice => "indexPrice",
            Self::Change24h => "change24h",
            Self::SinceUsClose => "sinceUsClose",
            Self::Funding1h => "funding1h",
            Self::Funding8h => "funding8h",
            Self::Funding1d => "funding1d",
            Self::FundingApr => "fundingApr",
            Self::Settled1h => "settled1h",
            Self::VolumeQuote => "volumeQuote",
            Self::VolumeUsd => "volumeUsd",
            Self::VolumeBase => "volumeBase",
            Self::OiBase => "oiBase",
            Self::OiQuote => "oiQuote",
            Self::OiDepth => "oiDepth",
        }
    }

    /// Its title.
    fn label(self) -> &'static str {
        match self {
            Self::Exchange => "Ex",
            Self::Symbol => "Symbol",
            Self::Quote => "Quote",
            Self::Family => "Family",
            Self::Class => "Class",
            Self::MarkPrice => "Mark price",
            Self::LastPrice => "Last price",
            Self::IndexPrice => "Index price",
            Self::Change24h => "24h Change",
            Self::SinceUsClose => "Since US close",
            Self::Funding1h => "Funding 1h",
            Self::Funding8h => "Funding 8h",
            Self::Funding1d => "Funding 1d",
            Self::FundingApr => "Funding APR",
            Self::Settled1h => "Settled funding 1h",
            Self::VolumeQuote => "24h Vol (Quote)",
            Self::VolumeUsd => "24h Vol (USD)",
            Self::VolumeBase => "24h Vol (Base)",
            Self::OiBase => "OI amount",
            Self::OiQuote => "OI value",
            Self::OiDepth => "OI / Depth",
        }
    }
}

impl Arranged for Column {
    /// Exchange, symbol and quote.
    fn always(self) -> bool {
        matches!(self, Self::Exchange | Self::Symbol | Self::Quote)
    }

    fn starts(self) -> bool {
        matches!(
            self,
            Self::MarkPrice | Self::Funding8h | Self::VolumeQuote | Self::VolumeUsd | Self::OiBase
        )
    }
}

impl Column {
    fn kind(self) -> Kind {
        use {Denomination::*, Period::*, StatsFieldName as F};
        match self {
            Self::Exchange => Kind::Exchange,
            Self::Symbol => Kind::Symbol,
            Self::Quote => Kind::Quote,
            Self::Family => Kind::Family,
            Self::Class => Kind::Class,
            Self::MarkPrice => Kind::Price(F::MarkPrice),
            Self::LastPrice => Kind::Price(F::LastPrice),
            Self::IndexPrice => Kind::Price(F::IndexPrice),
            Self::Change24h => Kind::Change,
            Self::SinceUsClose => Kind::SinceClose,
            Self::Funding1h => Kind::Funding(F::Funding, OneHour),
            Self::Funding8h => Kind::Funding(F::Funding, EightHours),
            Self::Funding1d => Kind::Funding(F::Funding, OneDay),
            Self::FundingApr => Kind::Funding(F::Funding, Annualized),
            Self::Settled1h => Kind::Funding(F::LastSettledFunding, OneHour),
            Self::VolumeQuote => Kind::Volume(Quote),
            Self::VolumeUsd => Kind::UsdVolume,
            Self::VolumeBase => Kind::Volume(Base),
            Self::OiBase => Kind::OpenInterest(Base),
            Self::OiQuote => Kind::OpenInterest(Quote),
            Self::OiDepth => Kind::Crowding,
        }
    }

    /// Its name for screen readers.
    pub fn name(self) -> &'static str {
        match self {
            Self::Exchange => "Exchange",
            other => other.label(),
        }
    }

    /// What its title's tooltip says it is, where the title does not.
    pub fn explained(self) -> Option<&'static str> {
        Some(match self {
            Self::SinceUsClose => {
                "The mark price against what it was when New York's stock exchanges last closed"
            }
            Self::OiDepth => {
                "How many times over the orders within 1% of the price, on the thinner side, the \
                 open interest is"
            }
            _ => return None,
        })
    }

    /// Its width before the table grows to fill the pane, in points.
    pub fn width(self) -> f32 {
        match self {
            Self::Exchange => 36.0,
            Self::Symbol => 132.0,
            Self::Quote => 60.0,
            Self::Class => 84.0,
            _ => 120.0,
        }
    }

    /// Whether its cells are numbers (right-aligned).
    pub fn numeric(self) -> bool {
        !matches!(
            self.kind(),
            Kind::Exchange | Kind::Symbol | Kind::Quote | Kind::Family | Kind::Class
        )
    }

    /// Whether its values are percentages, which a small `%` follows
    /// (funding, the changes).
    pub fn percent(self) -> bool {
        matches!(
            self.kind(),
            Kind::Funding(..) | Kind::Change | Kind::SinceClose
        )
    }

    /// Whether its unit depends on the market (volumes and open interest:
    /// base, quote, settlement asset or contracts).
    pub fn denominated(self) -> bool {
        matches!(self.kind(), Kind::Volume(_) | Kind::OpenInterest(_))
    }

    /// The statistics field it reads.
    fn field(self) -> Option<StatsFieldName> {
        match self.kind() {
            Kind::Price(field) | Kind::Funding(field, _) => Some(field),
            Kind::Volume(_) => Some(StatsFieldName::Volume24h),
            Kind::OpenInterest(_) => Some(StatsFieldName::OpenInterest),
            Kind::Change => Some(StatsFieldName::PriceChange24h),
            Kind::SinceClose => Some(StatsFieldName::MarkPrice),
            _ => None,
        }
    }
}

/// A number as the API sent it: decimal text (prices, funding) or a JSON
/// number (volumes, open interest).
#[derive(Clone, Copy, Debug)]
enum Amount<'a> {
    Text(&'a str),
    Number(f64),
}

impl<'a> Amount<'a> {
    fn text(self) -> Cow<'a, str> {
        match self {
            Self::Text(text) => Cow::Borrowed(text),
            Self::Number(number) => Cow::Owned(number.to_string()),
        }
    }

    fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.total_cmp(&b),
            (a, b) => format::compare_decimals(&a.text(), &b.text()),
        }
    }
}

/// An amount with the float nearest to it, which tells most apart without
/// reading their decimals again.
#[derive(Clone, Copy)]
struct Figure<'a> {
    amount: Amount<'a>,
    near: f64,
}

impl<'a> Figure<'a> {
    fn of(amount: Amount<'a>) -> Self {
        let near = match amount {
            Amount::Text(text) => format::nearest(text),
            Amount::Number(number) => number,
        };
        Self { amount, near }
    }

    /// As [`Amount::compare`].
    fn compare(self, other: Self) -> Ordering {
        match self.near.partial_cmp(&other.near) {
            Some(apart @ (Ordering::Less | Ordering::Greater)) => apart,
            _ => self.amount.compare(other.amount),
        }
    }
}

/// A cell's value with its unit and basis, the way it sorts.
struct Metric<'a> {
    amount: Option<Amount<'a>>,
    unit: Cow<'a, str>,
    basis: &'static str,
    /// The price it was converted with, whose freshness the cell then
    /// shares.
    conversion: Option<StatsFieldName>,
    /// What its tooltip says it is.
    detail: Detail,
}

impl Metric<'_> {
    const EMPTY: Metric<'static> = Metric {
        amount: None,
        unit: Cow::Borrowed(""),
        basis: "",
        conversion: None,
        detail: Detail::None,
    };
}

/// What a value is and where it came from, for its tooltip (written out
/// only when one is shown, not for every row a sort reads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Detail {
    None,
    UsdVolume,
    Funding(StatsFieldName),
    Volume(Denomination),
    /// Open interest as the exchange reported it.
    OpenInterest(Denomination),
    /// Open interest converted with this price field of the market.
    Converted(Denomination, StatsFieldName),
    /// Neither denomination, nor a price to convert the other with.
    Unconvertible,
    Price(StatsFieldName),
    /// The venue's own 24h percentage.
    Change,
    /// The mark price against the day's opening price, for a venue that
    /// publishes the open and no percentage.
    ChangeFromOpen,
    /// The mark price against the one at the last New York close, or why
    /// there is no such price.
    SinceClose,
    /// Open interest against depth, or why it is not known.
    Crowding,
}

/// `column`'s value for `row`.
fn metric<'a>(data: &'a Data, row: &'a Row, column: Column) -> Metric<'a> {
    let universe = &*data.universe;
    let market = universe.market(row);
    let feed = universe.feed(row);
    let product = feed.scope.partition.product;
    let fields = &market.fields;
    let known_units = matches!(row.family, Family::Linear | Family::Inverse)
        || matches!(product, Product::Spot | Product::Option);
    let unknown = Cow::Borrowed("unknown unit");
    match column.kind() {
        Kind::UsdVolume => Metric {
            amount: (row.usd_volume.status != Derived::Unavailable)
                .then_some(row.usd_volume.value)
                .flatten()
                .map(Amount::Number),
            unit: Cow::Borrowed("USD"),
            basis: "estimated-usd-volume",
            conversion: None,
            detail: Detail::UsdVolume,
        },
        Kind::Funding(field, period) => {
            let Some(funding) = fields.funding(field).and_then(StatsField::usable) else {
                return Metric::EMPTY;
            };
            let equivalent = funding.equivalents.as_ref().and_then(|e| match period {
                Period::OneHour => e.one_hour_percent.as_ref(),
                Period::EightHours => e.eight_hour_percent.as_ref(),
                Period::OneDay => e.one_day_percent.as_ref(),
                Period::Annualized => e.annualized_percent.as_ref(),
            });
            Metric {
                amount: equivalent.map(|value| Amount::Text(value.as_str())),
                unit: Cow::Borrowed("%"),
                basis: period.basis(),
                conversion: None,
                detail: Detail::Funding(field),
            }
        }
        Kind::Volume(denomination) => {
            let Some(volume) = fields.volume24h.as_ref().and_then(StatsField::usable) else {
                return Metric::EMPTY;
            };
            let inverse = row.family == Family::Inverse;
            let (quantity, unit) = match denomination {
                Denomination::Base => (
                    volume.base_volume,
                    if inverse {
                        Cow::Borrowed("contracts")
                    } else {
                        Cow::Borrowed(market.base.as_str())
                    },
                ),
                Denomination::Quote => (
                    volume.quote_volume,
                    if inverse {
                        market
                            .settle
                            .as_deref()
                            .map_or(unknown.clone(), Cow::Borrowed)
                    } else {
                        Cow::Borrowed(market.quote.as_str())
                    },
                ),
            };
            Metric {
                amount: quantity.map(Amount::Number),
                unit: if known_units { unit } else { unknown },
                basis: "24h-volume",
                conversion: None,
                detail: Detail::Volume(denomination),
            }
        }
        Kind::OpenInterest(denomination) => {
            let Some(interest) = fields.open_interest.as_ref().and_then(StatsField::usable) else {
                return Metric::EMPTY;
            };
            let base = denomination == Denomination::Base;
            let contracts = row.family == Family::Inverse || product == Product::Option;
            let quote_unit = if known_units {
                market.quote.as_str()
            } else {
                "unknown unit"
            };
            let unit = if !known_units {
                unknown
            } else if base && contracts {
                Cow::Borrowed("contracts")
            } else if base {
                Cow::Borrowed(market.base.as_str())
            } else {
                Cow::Borrowed(quote_unit)
            };
            let (mut quantity, reported) = if base {
                (interest.open_interest_amount, interest.open_interest_value)
            } else {
                (interest.open_interest_value, interest.open_interest_amount)
            };
            let mut conversion = None;
            let mut detail = Detail::OpenInterest(denomination);
            // A linear market reporting only the other denomination is
            // converted with a price of this very market; contract counts
            // and other assets (stablecoins included) never are.
            if quantity.is_none() && row.family == Family::Linear && !contracts {
                detail = Detail::Unconvertible;
            }
            if quantity.is_none()
                && row.family == Family::Linear
                && !contracts
                && let Some(reported) = reported
            {
                for name in [
                    StatsFieldName::MarkPrice,
                    StatsFieldName::LastPrice,
                    StatsFieldName::IndexPrice,
                ] {
                    let supported = feed
                        .scope
                        .capability
                        .field(product, name)
                        .is_some_and(|support| support.state == CapabilityState::Supported);
                    let Some(field) = fields.price(name) else {
                        continue;
                    };
                    let Some(price) = field.usable() else {
                        continue;
                    };
                    if !supported
                        || price.base_asset != market.base
                        || price.quote_asset != quote_unit
                    {
                        continue;
                    }
                    let Some(rate) = price
                        .amount
                        .as_str()
                        .parse::<f64>()
                        .ok()
                        .filter(|rate| rate.is_finite() && *rate > 0.0)
                    else {
                        continue;
                    };
                    let derived = if base {
                        reported / rate
                    } else {
                        reported * rate
                    };
                    if derived.is_finite() {
                        quantity = Some(derived);
                        conversion = Some(name);
                        detail = Detail::Converted(denomination, name);
                        break;
                    }
                }
            }
            Metric {
                amount: quantity.map(Amount::Number),
                unit,
                basis: "open-interest",
                conversion,
                detail,
            }
        }
        Kind::Price(field) => match fields.price(field).and_then(StatsField::usable) {
            Some(price) => Metric {
                amount: Some(Amount::Text(price.amount.as_str())),
                unit: Cow::Borrowed(price.quote_asset.as_str()),
                basis: "price",
                conversion: None,
                detail: Detail::Price(field),
            },
            None => Metric::EMPTY,
        },
        Kind::Change => {
            let day = fields.price_change24h.as_ref().and_then(StatsField::usable);
            let Some(day) = day else {
                return Metric::EMPTY;
            };
            // The venue's own percentage, as sent. Where it publishes the
            // day's opening price instead (Hyperliquid, Phoenix), this
            // market's mark price against that open, whose freshness the
            // cell then shares.
            let mark = fields
                .mark_price
                .as_ref()
                .filter(|_| day.change_percent.is_none() && day.open_price.is_some());
            let percent = match mark {
                None => day.change_percent.filter(|percent| percent.is_finite()),
                Some(mark) => {
                    let price = mark
                        .usable()
                        .and_then(|price| price.amount.as_str().trim().parse::<f64>().ok());
                    day.change(price).map(|fraction| fraction * 100.0)
                }
            };
            Metric {
                amount: percent.map(Amount::Number),
                unit: Cow::Borrowed("%"),
                basis: "price-change-24h",
                conversion: mark.map(|_| StatsFieldName::MarkPrice),
                detail: if mark.is_some() {
                    Detail::ChangeFromOpen
                } else {
                    Detail::Change
                },
            }
        }
        Kind::SinceClose => {
            let mark = fields.mark_price.as_ref().and_then(StatsField::usable);
            let mark = mark.and_then(|price| price.amount.as_str().trim().parse::<f64>().ok());
            let moved = mark
                .zip(data.closed(row))
                .map(|(mark, (_, close))| (mark - close) / close * 100.0);
            Metric {
                amount: moved
                    .filter(|percent| percent.is_finite())
                    .map(Amount::Number),
                unit: Cow::Borrowed("%"),
                basis: "price-change-us-close",
                conversion: None,
                detail: Detail::SinceClose,
            }
        }
        Kind::Crowding => Metric {
            amount: data
                .crowding(row)
                .map(|crowding| Amount::Number(crowding.times)),
            unit: Cow::Borrowed("×"),
            basis: "open-interest-depth",
            conversion: None,
            detail: Detail::Crowding,
        },
        Kind::Exchange | Kind::Symbol | Kind::Quote | Kind::Family | Kind::Class => Metric::EMPTY,
    }
}

/// How a number cell reads its sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Positive,
    Negative,
}

/// A number cell as it shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct NumberCell {
    /// The value, or `-` when there is none to show.
    pub text: String,
    pub tone: Tone,
    /// A funding percentage: a small `%` follows.
    pub percent: bool,
    /// The value is past its freshness window: a badge follows.
    pub stale: bool,
}

impl NumberCell {
    pub const BLANK: Self = Self {
        text: String::new(),
        tone: Tone::Plain,
        percent: false,
        stale: false,
    };
}

/// `column`'s state and value for `row`, as its cell shows them.
fn evaluate<'a>(data: &'a Data, row: &'a Row, column: Column) -> (FieldState, Metric<'a>) {
    let universe = &*data.universe;
    let kind = column.kind();
    let feed = universe.feed(row);
    let product = feed.scope.partition.product;
    let state = match (kind, column.field()) {
        (Kind::UsdVolume, _) => match row.usd_volume.status {
            Derived::Available => FieldState::Available,
            Derived::Stale => FieldState::Stale,
            Derived::Unavailable => FieldState::Unavailable,
        },
        (Kind::Crowding, _) => match data.crowding(row) {
            Some(_) => FieldState::Available,
            None => FieldState::Unavailable,
        },
        (_, Some(field)) => {
            let support = feed.scope.capability.field(product, field).map(|s| s.state);
            match support {
                Some(CapabilityState::Supported) => universe.effective(row, field),
                Some(CapabilityState::NotApplicable) => FieldState::NotApplicable,
                Some(CapabilityState::Partial) => FieldState::Unavailable,
                _ => FieldState::Unsupported,
            }
        }
        (_, None) => FieldState::Unavailable,
    };
    let value = metric(data, row, column);
    // A converted figure is as fresh as the price it was converted with.
    let state = match (state, value.conversion) {
        (FieldState::Available, Some(price))
            if universe.effective(row, price) == FieldState::Stale =>
        {
            FieldState::Stale
        }
        // Of a close that is no longer the last one.
        (FieldState::Available, None)
            if kind == Kind::SinceClose
                && data
                    .close(&feed.scope.exchange)
                    .and_then(|answer| answer.0.data.as_ref())
                    .is_some_and(|close| close.is_outdated(universe.evaluated_at)) =>
        {
            FieldState::Stale
        }
        (state, _) => state,
    };
    (state, value)
}

/// What a cell in `state` shows of `value`: nothing unless it is available
/// or stale.
fn shown<'a>(state: FieldState, value: &Metric<'a>) -> Option<Amount<'a>> {
    value
        .amount
        .filter(|_| matches!(state, FieldState::Available | FieldState::Stale))
}

/// `column`'s number cell for `row`.
pub(super) fn number_cell(data: &Data, row: &Row, column: Column) -> NumberCell {
    let kind = column.kind();
    let (state, value) = evaluate(data, row, column);
    let stale = state == FieldState::Stale;
    let Some(amount) = shown(state, &value) else {
        return NumberCell {
            text: "-".to_owned(),
            stale,
            ..NumberCell::BLANK
        };
    };
    if let (Kind::Change | Kind::SinceClose, Amount::Number(percent)) = (kind, amount) {
        // Signed, to the hundredth; a change that rounds to nothing has
        // no sign and no color.
        let written = format::signed_percent(percent / 100.0);
        let text = written.trim_end_matches('%').to_owned();
        let tone = match text.as_bytes().first() {
            Some(b'+') => Tone::Positive,
            Some(b'-') => Tone::Negative,
            _ => Tone::Plain,
        };
        return NumberCell {
            text,
            tone,
            percent: true,
            stale,
        };
    }
    let amount = amount.text();
    match kind {
        Kind::UsdVolume => NumberCell {
            text: format!("${}", format::compact_amount(&amount)),
            stale,
            ..NumberCell::BLANK
        },
        Kind::Funding(..) => {
            let text = format::funding_rate(&amount);
            let tone = if text.starts_with('-') {
                Tone::Negative
            } else {
                Tone::Positive
            };
            NumberCell {
                text,
                tone,
                percent: true,
                stale,
            }
        }
        Kind::Crowding => {
            let at_most = data.crowding(row).is_some_and(|crowding| crowding.at_most);
            NumberCell {
                text: match value.amount {
                    Some(Amount::Number(times)) => times_text(times, at_most),
                    _ => "-".to_owned(),
                },
                stale,
                ..NumberCell::BLANK
            }
        }
        Kind::Volume(_) | Kind::OpenInterest(_) => NumberCell {
            text: format::compact_amount(&amount),
            stale,
            ..NumberCell::BLANK
        },
        _ => NumberCell {
            text: amount.into_owned(),
            stale,
            ..NumberCell::BLANK
        },
    }
}

/// `38×`, a small one to the tenth; `≤38×` for at most that.
fn times_text(times: f64, at_most: bool) -> String {
    let places = usize::from(!format::reaches(times, 10.0, 1));
    let most = if at_most { "≤" } else { "" };
    format!("{most}{}×", format::grouped(times, places))
}

/// A text column's text for `row`; empty for a class nobody says.
pub(super) fn text_of<'a>(universe: &'a Universe, row: &Row, column: Column) -> &'a str {
    let market = universe.market(row);
    match column.kind() {
        Kind::Exchange => &universe.feed(row).label,
        Kind::Symbol => &market.symbol,
        Kind::Quote => &market.quote,
        Kind::Family => row.family.label(),
        Kind::Class => market.asset_class.class().map_or("", AssetClass::name),
        _ => "",
    }
}

/// What a field says about itself besides its value.
struct Envelope<'a> {
    reason: Option<&'a str>,
    source: Option<&'a str>,
    exchange_timestamp: Option<f64>,
    received_timestamp: Option<f64>,
}

impl<'a> Envelope<'a> {
    fn of<T>(field: &'a StatsField<T>) -> Self {
        Self {
            reason: field.meta().why(),
            source: field.source.as_deref(),
            exchange_timestamp: field.exchange_timestamp,
            received_timestamp: field.received_timestamp,
        }
    }

    fn find(fields: &'a StatsFields, name: StatsFieldName) -> Option<Self> {
        match name {
            StatsFieldName::Funding | StatsFieldName::LastSettledFunding => {
                fields.funding(name).map(Self::of)
            }
            StatsFieldName::IndexPrice | StatsFieldName::LastPrice | StatsFieldName::MarkPrice => {
                fields.price(name).map(Self::of)
            }
            StatsFieldName::OpenInterest => fields.open_interest.as_ref().map(Self::of),
            StatsFieldName::PriceChange24h => fields.price_change24h.as_ref().map(Self::of),
            StatsFieldName::Volume24h => fields.volume24h.as_ref().map(Self::of),
        }
    }
}

/// `column`'s tooltip for `row`: the cell's state and why, the exact value
/// and unit, how it was derived, and when and where it was received (the
/// old app's cell `title`s). Empty for a cell with none.
pub(super) fn tooltip(data: &Data, row: &Row, column: Column) -> String {
    let universe = &*data.universe;
    let market = universe.market(row);
    let feed = universe.feed(row);
    match column.kind() {
        Kind::Exchange => return feed.label.clone(),
        Kind::Symbol => return format!("{} · Market ID: {}", market.symbol, market.market_id),
        Kind::Quote | Kind::Family => return String::new(),
        Kind::Class => {
            return match market.asset_class {
                Filed::As(_) => String::new(),
                Filed::Unknown => "The exchange does not say what this market is of.".to_owned(),
                Filed::Unsaid => "The server is too old to say what markets are of.".to_owned(),
            };
        }
        _ => {}
    }
    if column.kind() == Kind::Crowding {
        return crowded(data, row);
    }
    let product = feed.scope.partition.product;
    let (state, value) = evaluate(data, row, column);
    let amount = shown(state, &value);
    let envelope = column
        .field()
        .and_then(|field| Envelope::find(&market.fields, field));
    let support = column
        .field()
        .and_then(|field| feed.scope.capability.field(product, field))
        .and_then(|support| support.reason.as_deref());
    let mut lines: Vec<String> = Vec::new();
    let label = match (state, amount.is_some()) {
        (FieldState::Stale, _) => "Stale",
        (_, true) => "",
        (FieldState::Unsupported, false) => "Unsupported",
        (FieldState::NotApplicable, false) => "Not applicable",
        _ => "Unavailable",
    };
    lines.push(label.to_owned());
    lines.push(
        envelope
            .as_ref()
            .and_then(|envelope| envelope.reason)
            .or(support)
            .unwrap_or_default()
            .to_owned(),
    );
    lines.push(
        feed.error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_default(),
    );
    lines.push(detail(data, row, &value));
    if let Some(amount) = amount {
        let mut line = format!("Value: {}", amount.text());
        if !value.unit.is_empty() {
            let _ = write!(line, " {}", value.unit);
        }
        lines.push(line);
    }
    let received = envelope.as_ref().and_then(|e| e.received_timestamp);
    let exchange = envelope.as_ref().and_then(|e| e.exchange_timestamp);
    lines.push(format!("Received: {}", format::iso_time(received)));
    lines.push(format!(
        "Exchange timestamp: {}",
        format::iso_time(exchange)
    ));
    if let Some(source) = envelope.as_ref().and_then(|e| e.source) {
        lines.push(format!("Source: {source}"));
    }
    lines.retain(|line| !line.is_empty());
    lines.join(
        "
",
    )
}

/// The tooltip of `row`'s open interest against its book: both of them and
/// the time, or why there is none.
fn crowded(data: &Data, row: &Row) -> String {
    let Some(crowding) = data.crowding(row) else {
        return format!("Unavailable\n{}", data.uncrowded(row));
    };
    let Crowding {
        market,
        times,
        at_most,
    } = crowding;
    let usd = |value: Option<f64>| value.map_or_else(|| "unknown".to_owned(), format::compact_usd);
    let at_least = if at_most { "at least " } else { "" };
    let recorded = data.recorded.as_ref().ok().and_then(Option::as_ref);
    let mut lines = vec![
        format!(
            "Open interest is {}{} times what rests within 1% of the price, on the thinner side.",
            if at_most { "at most " } else { "" },
            times_text(times, false).trim_end_matches('×')
        ),
        format!("Open interest: {}", usd(market.oi_usd)),
        format!("Bids within 1%: {at_least}{}", usd(market.bids_usd)),
        format!("Asks within 1%: {at_least}{}", usd(market.asks_usd)),
        "The depth is the median of the hourly books of up to a day.".to_owned(),
    ];
    if at_most {
        lines.push("The book the exchange gives ends before 1%.".to_owned());
    }
    lines.push(format!(
        "Recorded: {}",
        format::iso_time(recorded.and_then(|recorded| recorded.recorded_at))
    ));
    lines.join("\n")
}

/// What `value` is and how it was derived.
fn detail(data: &Data, row: &Row, value: &Metric<'_>) -> String {
    let universe = &*data.universe;
    let market = universe.market(row);
    let fields = &market.fields;
    let side = |denomination: Denomination| match denomination {
        Denomination::Base => "base",
        Denomination::Quote => "quote",
    };
    match value.detail {
        Detail::None => String::new(),
        Detail::UsdVolume => universe.usd_detail(row),
        Detail::Funding(field) => {
            let Some(funding) = fields.funding(field).and_then(StatsField::usable) else {
                return String::new();
            };
            let interval = funding.payment_interval_ms.map_or_else(
                || "unknown".to_owned(),
                |ms| format!("{}h", ms / 3_600_000.0),
            );
            format!(
                "Native rate: {} {}; {}; payment interval: {interval}. API-supplied equivalent; APR is simple, not compounded.",
                funding.rate.as_str(),
                funding.rate_unit.as_deref().unwrap_or("unknown unit"),
                funding.kind.as_deref().unwrap_or("unknown kind"),
            )
        }
        Detail::Volume(denomination) => format!(
            "24h {} volume; unit: {}. No denomination fallback or currency conversion.",
            side(denomination),
            value.unit
        ),
        Detail::OpenInterest(denomination) => format!(
            "Open interest {}; unit: {}. Exchange-reported.",
            match denomination {
                Denomination::Base => "amount",
                Denomination::Quote => "value",
            },
            value.unit
        ),
        Detail::Unconvertible => {
            "Missing open interest or a usable matching price for conversion.".to_owned()
        }
        Detail::Converted(denomination, name) => {
            let Some(field) = fields.price(name) else {
                return String::new();
            };
            let Some(price) = field.value.as_ref() else {
                return String::new();
            };
            format!(
                "Calculated: OI {}; {}: {} {} per {}. Price received: {}; price exchange timestamp: {}; price source: {}.",
                match denomination {
                    Denomination::Base => "value / price",
                    Denomination::Quote => "amount × price",
                },
                name.as_str(),
                price.amount.as_str(),
                price.quote_asset,
                price.base_asset,
                format::iso_time(field.received_timestamp),
                format::iso_time(field.exchange_timestamp),
                field.source.as_deref().unwrap_or("unknown"),
            )
        }
        Detail::Price(name) => fields
            .price(name)
            .and_then(StatsField::usable)
            .map(|price| format!("{} per {}.", price.quote_asset, price.base_asset))
            .unwrap_or_default(),
        Detail::Change => "The last traded price against the price 24 hours ago (a rolling \
                           window). Exchange-reported."
            .to_owned(),
        Detail::SinceClose => match data.closed(row) {
            Some((at, close)) => format!(
                "Calculated: (mark price − mark price at the last New York close) / that price. \
                 It closed at {}, the mark price then: {close}.",
                format::iso_time(Some(at)),
            ),
            None => data.unclosed(row),
        },
        Detail::Crowding => data.uncrowded(row),
        Detail::ChangeFromOpen => {
            let open = fields
                .price_change24h
                .as_ref()
                .and_then(StatsField::usable)
                .and_then(|day| day.open_price);
            let mark = fields.mark_price.as_ref();
            format!(
                "Calculated: (mark price − price 24 hours ago) / price 24 hours ago; the \
                 exchange publishes that price ({}) and no percentage. Mark price: {}; \
                 received: {}.",
                open.map_or_else(|| "unknown".to_owned(), |open| open.to_string()),
                mark.and_then(|field| field.value.as_ref())
                    .map_or("unknown", |price| price.amount.as_str()),
                format::iso_time(mark.and_then(|field| field.received_timestamp)),
            )
        }
    }
}

/// Where each of `values` comes among the different ones, in the order of
/// their `key`s: equal values share a place.
fn places<V: Copy + Eq + Hash, K: Ord>(values: &[V], key: impl Fn(V) -> K) -> Vec<usize> {
    let mut known: HashMap<V, usize> = HashMap::new();
    let mut different: Vec<V> = Vec::new();
    let found: Vec<usize> = values
        .iter()
        .map(|&value| {
            *known.entry(value).or_insert_with(|| {
                different.push(value);
                different.len() - 1
            })
        })
        .collect();
    let mut order: Vec<usize> = (0..different.len()).collect();
    order.sort_by_cached_key(|&at| key(different[at]));
    let mut places = vec![0; different.len()];
    for (place, at) in order.into_iter().enumerate() {
        places[at] = place;
    }
    found.into_iter().map(|at| places[at]).collect()
}

/// The rows of `universe` (indices) sorted by `sort`.
///
/// A number column sorts within groups of one unit and basis (the groups
/// in a fixed order), estimated USD volume available before stale, and
/// rows without a value last, whichever the direction. A text column
/// sorts by its text, rows without one last. Ties fall back on the scope and market.
///
/// What a row sorts by is worked out once, not at each comparison.
pub(super) fn sort_rows(data: &Data, rows: &mut [usize], sort: Sort) {
    let universe = &*data.universe;
    let column = sort.column;
    let direct = |ordering: Ordering| {
        if sort.descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    let row = |at: usize| &universe.rows[at];
    let tie = |a: usize, b: usize| universe.compare_keys(row(a), row(b));
    if !column.numeric() {
        let texts: Vec<&str> = rows
            .iter()
            .map(|&at| text_of(universe, row(at), column))
            .collect();
        let missing = texts.iter().map(|text| text.is_empty());
        let mut keyed: Vec<((bool, usize), usize)> = missing
            .zip(places(&texts, format::text_key))
            .zip(rows.iter().copied())
            .collect();
        keyed.sort_by(|((a_missing, a), a_row), ((b_missing, b), b_row)| {
            a_missing
                .cmp(b_missing)
                .then_with(|| direct(a.cmp(b)))
                .then_with(|| tie(*a_row, *b_row))
        });
        write_back(rows, keyed);
        return;
    }
    let metrics: Vec<Metric<'_>> = rows
        .iter()
        .map(|&at| metric(data, row(at), column))
        .collect();
    let units: Vec<(&str, &str)> = metrics.iter().map(|m| (&*m.unit, m.basis)).collect();
    // Without a value; stale (estimated USD volume alone); its unit's place.
    type Group = (bool, bool, usize);
    let mut keyed: Vec<((Group, Option<Figure<'_>>), usize)> = metrics
        .iter()
        .zip(places(&units, |unit| unit))
        .zip(rows.iter().copied())
        .map(|((metric, unit), at)| {
            let figure = metric.amount.map(Figure::of);
            let group = match figure {
                None => (true, false, 0),
                Some(_) => {
                    let stale = column == Column::VolumeUsd
                        && row(at).usd_volume.status != Derived::Available;
                    (false, stale, unit)
                }
            };
            ((group, figure), at)
        })
        .collect();
    keyed.sort_by(|((a_group, a), a_row), ((b_group, b), b_row)| {
        a_group
            .cmp(b_group)
            .then_with(|| match (a, b) {
                (Some(a), Some(b)) => direct(a.compare(*b)),
                _ => Ordering::Equal,
            })
            .then_with(|| tie(*a_row, *b_row))
    });
    write_back(rows, keyed);
}

/// Writes the rows of `keyed` over `rows`, in their order.
fn write_back<K>(rows: &mut [usize], keyed: Vec<(K, usize)>) {
    for (slot, (_, row)) in rows.iter_mut().zip(keyed) {
        *slot = row;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::data::ferris::universe::{
        FeedSnap,
        testing::{RECEIVED, STALE_AFTER, perp, priced, scope, snapshot, swept, with},
    };

    /// [`sort_rows`] by its definition: each comparison reads both rows.
    fn sorted_by_definition(data: &Data, sort: Sort) -> Vec<usize> {
        let universe = &*data.universe;
        let direct = |ordering: Ordering| match sort.descending {
            true => ordering.reverse(),
            false => ordering,
        };
        let mut rows: Vec<usize> = (0..universe.rows.len()).collect();
        rows.sort_by(|&a, &b| {
            let (a, b) = (&universe.rows[a], &universe.rows[b]);
            let tie = || universe.compare_keys(a, b);
            if !sort.column.numeric() {
                let texts = [a, b].map(|row| text_of(universe, row, sort.column));
                let missing = texts.map(str::is_empty);
                return missing[0]
                    .cmp(&missing[1])
                    .then_with(|| direct(format::compare_text(texts[0], texts[1])))
                    .then_with(tie);
            }
            let (x, y) = (metric(data, a, sort.column), metric(data, b, sort.column));
            let (Some(left), Some(right)) = (x.amount, y.amount) else {
                return x.amount.is_none().cmp(&y.amount.is_none()).then_with(tie);
            };
            let stale = |row: &Row| {
                sort.column == Column::VolumeUsd && row.usd_volume.status != Derived::Available
            };
            stale(a)
                .cmp(&stale(b))
                .then_with(|| (&*x.unit, x.basis).cmp(&(&*y.unit, y.basis)))
                .then_with(|| direct(left.compare(right)))
                .then_with(tie)
        });
        rows
    }

    /// A market whose every figure is made of `at`, so rows share some of
    /// them, write some differently, and lack or outlive others.
    fn edge(exchange: &str, at: usize) -> Value {
        const DECIMALS: [&str; 16] = [
            "0.01",
            "0.0100",
            "1e-2",
            "0",
            "0.000",
            "-0.01",
            "-0.0100",
            "-1",
            "1",
            "100",
            "1e2",
            // Told apart by more digits than a float holds.
            "0.10000000000000000001",
            "0.10000000000000000002",
            "0.1",
            "9007199254740992",
            "9007199254740993",
        ];
        let decimal = |step: usize| DECIMALS[(at * step + at / 5) % DECIMALS.len()];
        let base = ["BTC", "btc", "ETH", "0G", "Aave", "AAVE"][at % 6];
        let quote = ["USDT", "USDC", "BTC", "EUR"][at / 2 % 4];
        let mut market = perp(exchange, base, quote);
        // As scopes list them: ids apart, symbols the same.
        market["marketId"] = format!("{:03}", (at * 37) % 101).into();
        market["settle"] = match at % 7 {
            0 => json!(base),
            1 => json!("USDX"),
            2 => Value::Null,
            _ => json!(quote),
        };
        market["assetClass"] = match at % 5 {
            0 => Value::Null,
            of => json!(["crypto", "stock", "fx", "preIpo"][of - 1]),
        };
        // Some are past their freshness window by the time they are read.
        let received = RECEIVED - if at % 8 == 3 { STALE_AFTER } else { 0.0 };
        for (step, field) in ["markPrice", "lastPrice", "indexPrice"].iter().enumerate() {
            if !(at + step).is_multiple_of(6) {
                market = priced(market, field, decimal(step + 3), received);
            }
        }
        for (step, field) in ["funding", "lastSettledFunding"].iter().enumerate() {
            if !(at + step).is_multiple_of(4) {
                let equivalents = json!({
                    "oneHourPercent": decimal(step + 5), "eightHourPercent": decimal(step + 7),
                    "oneDayPercent": decimal(step + 9), "annualizedPercent": decimal(step + 11),
                });
                let funding = json!({ "rate": "0.1", "equivalents": equivalents });
                market = with(market, field, funding, received);
            }
        }
        let figure = |step: usize| match at * step % 5 {
            0 => Value::Null,
            of => json!([0.0, 1.0, 1.0, 2.5e9, 0.1 + 0.2][of]),
        };
        market = with(
            market,
            "volume24h",
            json!({ "baseVolume": figure(1), "quoteVolume": figure(3) }),
            received,
        );
        let interest = json!({ "openInterestAmount": figure(2), "openInterestValue": figure(4) });
        market = with(market, "openInterest", interest, received);
        let change = match at % 3 {
            0 => json!({ "changePercent": (at % 4) as f64 - 1.5 }),
            1 => json!({ "openPrice": 0.02 }),
            _ => json!({}),
        };
        let mut market = with(market, "priceChange24h", change, received);
        if at.is_multiple_of(11) {
            market["fields"]["markPrice"]["state"] = "unavailable".into();
        }
        market
    }

    #[test]
    fn open_interest_read_market_by_market_shows_until_its_own_time_is_up_or_says_it_comes() {
        let now = RECEIVED + 300_000.0;
        let btc = priced(perp("binance", "BTC", "USDT"), "markPrice", "50000", now);
        let btc = with(
            btc,
            "openInterest",
            json!({ "openInterestAmount": 90_000.0, "openInterestValue": null }),
            RECEIVED,
        );
        let mut small = perp("binance", "SMALL", "USDT");
        small["fields"]["openInterest"] = json!({
            "state": "unavailable", "value": null, "reason": "not-read-yet",
        });
        let feed = FeedSnap::new(
            swept("binance:linear-perp"),
            Some(snapshot(vec![btc, small])),
            None,
        );
        let data = Data::new(Rc::new(Universe::build(vec![feed], now)), Beside::default());
        let [btc, small] = [&data.universe.rows[0], &data.universe.rows[1]];
        for (column, text) in [(Column::OiBase, "90k"), (Column::OiQuote, "4.5B")] {
            let cell = number_cell(&data, btc, column);
            assert_eq!((cell.text.as_str(), cell.stale), (text, false));
            let cell = number_cell(&data, small, column);
            assert_eq!((cell.text.as_str(), cell.stale), ("-", false));
            assert!(
                tooltip(&data, small, column)
                    .starts_with("Unavailable\nnot read yet; it comes in the first minutes"),
            );
        }
    }

    /// What a request that brought `read` holds.
    fn answered<T>(read: Result<T, crate::data::net::ApiError>) -> Answer<T> {
        Answer(QueryState {
            data: Some(Rc::new(read.expect("the reply"))),
            error: None,
            updated_at_ms: Some(RECEIVED),
            fetching: false,
            partial: false,
        })
    }

    #[test]
    fn open_interest_against_depth_is_of_the_thinner_side_or_says_why_not() {
        let bases = ["BTC", "PEPE", "WIF", "TINY", "NEW", "GONE"];
        let markets = bases.map(|base| perp("binance", base, "USDT")).to_vec();
        let feed = FeedSnap::new(scope("binance:linear-perp"), Some(snapshot(markets)), None);
        let universe = Rc::new(Universe::build(vec![feed], RECEIVED));
        let recorded = |stale: bool| {
            let row = |id: &str, open: f64, bids: Value, asks: Value, whole: Value| {
                json!(["binance", id, open, bids, asks, whole])
            };
            Recorded::read(&json!({
                "recordedAt": RECEIVED, "stale": stale,
                "columns": ["exchange", "marketId", "oiUsd", "bids1pctUsd", "asks1pctUsd",
                            "depthComplete"],
                "rows": [
                    row("BTC-USDT", 3.8e9, json!(2e8), json!(1e8), json!(false)),
                    row("PEPE-USDT", 1.54e7, json!(402_000.0), json!(388_000.0), json!(true)),
                    row("WIF-USDT", 6e6, json!(4e6), json!(5e6), json!(true)),
                    row("TINY-USDT", 4e6, Value::Null, Value::Null, Value::Null),
                    row("NEW-USDT", 9e6, Value::Null, Value::Null, Value::Null),
                    json!(["bybit", "GONE-USDT", 9e6, 1.0, 1.0, true]),
                ],
            }))
        };
        let of = |recorded: Option<Answer<Recorded>>| {
            let beside = Beside {
                recorded,
                ..Beside::default()
            };
            Data::new(universe.clone(), beside)
        };
        let data = of(Some(answered(recorded(false))));
        let said = |data: &Data, base: &str| {
            let of = |row: &&Row| universe.market(row).base == base;
            let row = universe.rows.iter().find(of).expect("a row");
            (
                number_cell(data, row, Column::OiDepth).text,
                tooltip(data, row, Column::OiDepth),
            )
        };
        let (text, why) = said(&data, "BTC");
        assert_eq!(text, "≤38×");
        assert!(why.contains("at most 38 times") && why.contains("Asks within 1%: at least $100"));
        let (text, why) = said(&data, "PEPE");
        assert_eq!(text, "40×");
        assert!(why.contains("Bids within 1%: $402"), "{why}");
        assert_eq!(said(&data, "WIF").0, "1.5×");
        for (base, why) in [
            ("TINY", "Under $5M open"),
            ("NEW", "No order book"),
            // Recorded of another exchange.
            ("GONE", "no recent value of this market"),
        ] {
            let (text, said) = said(&data, base);
            assert_eq!(text, "-");
            assert!(said.contains(why), "{said}");
        }
        // The most crowded first, those without a figure last.
        let mut rows: Vec<usize> = (0..universe.rows.len()).collect();
        let sort = Sort {
            column: Column::OiDepth,
            descending: true,
        };
        sort_rows(&data, &mut rows, sort);
        let sorted = rows
            .iter()
            .map(|&at| &*universe.market(&universe.rows[at]).base);
        assert_eq!(sorted.take(3).collect::<Vec<_>>(), ["PEPE", "BTC", "WIF"]);
        // Nothing old stands for now.
        let old = said(&of(Some(answered(recorded(true)))), "BTC");
        assert!(old.0 == "-" && old.1.contains("Nothing has been recorded since"));
        assert!(said(&of(None), "BTC").1.contains("Waiting"));
    }

    #[test]
    fn rows_sort_as_comparing_them_one_by_one_does_by_every_column_both_ways() {
        let feeds = ["bybit:linear-perp", "aster:perp", "extended:perp"]
            .into_iter()
            .enumerate()
            .map(|(feed, id)| {
                let scope = scope(id);
                let exchange = scope.exchange.clone();
                let markets = (0..70).map(|at| edge(&exchange, at + feed * 3)).collect();
                FeedSnap::new(scope, Some(snapshot(markets)), None)
            })
            .collect();
        let universe = Universe::build(feeds, RECEIVED + 1_000.0);
        assert_eq!(universe.rows.len(), 210);
        // What the exchanges' markets were worth at New York's close, but for
        // one exchange, and for some of the others'.
        let close = |exchange: &str, step: usize| {
            let prices: Vec<Value> = (0..101)
                .step_by(step)
                .map(|id| json!([format!("{id:03}"), 0.02 + (id % 4) as f64]))
                .collect();
            let close = json!({
                "closedAt": 1.0, "columns": ["marketId", "price"], "prices": prices,
            });
            (exchange.to_owned(), answered(UsClose::read(&close)))
        };
        let recorded: Vec<Value> = (0..101)
            .map(|id| {
                let exchange = ["bybit", "aster", "extended"][id % 3];
                let bids = if id % 7 == 0 {
                    Value::Null
                } else {
                    json!(1.0 + (id % 5) as f64)
                };
                json!([exchange, format!("{id:03}"), 6e6, bids, 3.0, id % 2 == 0])
            })
            .collect();
        let recorded = json!({
            "columns": ["exchange", "marketId", "oiUsd", "bids1pctUsd", "asks1pctUsd",
                        "depthComplete"],
            "rows": recorded,
        });
        let beside = Beside {
            closes: vec![close("bybit", 2), close("aster", 3)],
            recorded: Some(answered(Recorded::read(&recorded))),
        };
        let data = Data::new(Rc::new(universe), beside);
        let universe = &*data.universe;
        // Of what the volume column tells apart, some of each.
        for status in [Derived::Available, Derived::Stale, Derived::Unavailable] {
            let of = |row: &&Row| row.usd_volume.status == status;
            assert!(universe.rows.iter().filter(of).count() > 5, "{status:?}");
        }
        for column in Column::ALL.iter().copied() {
            for descending in [false, true] {
                let sort = Sort { column, descending };
                let mut rows: Vec<usize> = (0..universe.rows.len()).collect();
                sort_rows(&data, &mut rows, sort);
                assert_eq!(rows, sorted_by_definition(&data, sort), "{sort:?}");
                // A part of the rows, in any order, sorts the same.
                let mut part: Vec<usize> = (0..universe.rows.len()).rev().step_by(3).collect();
                rows.retain(|row| part.contains(row));
                sort_rows(&data, &mut part, sort);
                assert_eq!(part, rows, "{sort:?}");
            }
        }
    }
}
