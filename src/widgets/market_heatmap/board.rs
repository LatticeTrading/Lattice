//! What a map shows, before it is laid out: the markets of the exchange and
//! product chosen that have the measure they are sized by, the largest
//! first ([`Board`]), each with what its tile and the readout say of it
//! ([`Cell`]). Made from a
//! [`Universe`](crate::data::ferris::universe::Universe) of the statistics
//! polled, so nothing here asks for anything.
//!
//! A cell's change is its statistics' own
//! ([`FeedSnap::day`](crate::data::ferris::universe::FeedSnap::day)): the
//! venue's 24h percentage, or its mark price against the day's open where
//! the venue publishes that instead. Only a cell whose statistics carry no
//! change (an older backend, a venue without one) is measured from its
//! hourly candles ([`Cell::hours`], [`Board::wanted`]), and one whose
//! change is stale or unavailable has none, with why ([`Cell::unread`],
//! [`Board::uncolored`]).
//!
//! Sizes are in US dollars, or tiles of different quote assets could not
//! share a map:
//!
//! - 24h volume is the universe's own estimate (a perpetual's quote volume
//!   at its quote asset's dollar rate). A future has none there; one
//!   settled in its quote asset, quoted in an asset taken for a dollar,
//!   is sized by its quote volume.
//! - Open interest is the value the venue reports, or for a market settled
//!   in its quote asset its amount at this market's own price, at the quote
//!   asset's dollar rate.
//!
//! A market without the measure is left out and counted
//! ([`Board::left_out`]), never drawn as nothing; those whose open interest
//! Ferris has yet to read are told apart ([`Board::awaited`]). An exchange
//! that publishes no open interest has none to size by: the map is then
//! sized by volume and says so ([`Board::sized_by`], [`Board::unserved`]).
//!
//! Grouped by sector ([`Board::group`]), the same markets are told apart by
//! what Ferris says each is in; one that is in none is in [`OTHER`].

use std::{collections::HashMap, rc::Rc};

use super::{change, settings::Measure};
use crate::{
    data::ferris::{
        MarketSelection, Product, StatsFieldName,
        market_stats::{FieldMeta, StatsField, StatsMarket},
        sectors::Sectors,
        universe::{DayStat, Derived, Family, Row, Universe},
    },
    format,
};

/// What a figure that is not known reads.
pub(super) const NONE: &str = "—";
/// The block of the markets that are in no sector.
pub(super) const OTHER: &str = "Other";
/// The change a tile's color is full at, either way.
pub(super) const FULL_CHANGE: f64 = 0.10;
/// Quote assets taken for a dollar, as the universe's rates take them.
const DOLLARS: [&str; 4] = ["USD", "USDT", "USDC", "USDT0"];
/// The price a change is measured to where it is measured from candles,
/// in order of preference: what last traded, as the candles are of trades.
const PRICES: [StatsFieldName; 3] = [
    StatsFieldName::LastPrice,
    StatsFieldName::MarkPrice,
    StatsFieldName::IndexPrice,
];

/// Which way a market moved in a day: what colors its tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Up,
    Down,
    /// It is where it was, to the hundredth of a percent shown.
    Flat,
    /// Its change is not known (yet).
    Unknown,
}

impl Tone {
    /// The tone of a change, told from what shows: one that rounds to
    /// nothing is none.
    pub fn of(change: Option<f64>) -> Self {
        match change {
            None => Self::Unknown,
            Some(change) => match format::signed_percent(change).as_bytes().first() {
                Some(b'+') => Self::Up,
                Some(b'-') => Self::Down,
                _ => Self::Flat,
            },
        }
    }
}

/// `+1.25%`, or a dash while `change` is not known.
fn change_text(change: Option<f64>) -> String {
    change.map_or_else(|| NONE.to_owned(), format::signed_percent)
}

/// One market of the map.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cell {
    /// Its catalog id, which its statistics and its catalog row share.
    pub id: Rc<str>,
    /// What its tile is named: its base asset (`BTC`).
    pub name: Rc<str>,
    /// Its pair (`BTC/USDT`).
    pub symbol: Rc<str>,
    /// `PERP USDT-M`, once the catalog lists it; its product until then.
    pub tags: Rc<str>,
    /// The sector it is grouped in, while the map is grouped.
    pub sector: Option<Rc<str>>,
    /// What it trades at, in its quote asset.
    pub price: Option<f64>,
    /// How much its price is above a day ago's (`0.05`: five percent).
    pub change: Option<f64>,
    /// Its statistics carry no 24h change: it is measured from the
    /// market's hourly candles, which are asked for.
    pub hours: bool,
    /// Why its statistics' change is not shown, when they carry one that
    /// is stale or unavailable.
    pub unread: Option<Rc<str>>,
    /// What traded in 24 hours, in US dollars.
    pub volume: Option<f64>,
    /// Its open interest, in US dollars.
    pub interest: Option<f64>,
    /// What its tile's area is in proportion to: the measure sized by.
    pub weight: f64,
    /// The market as the catalog lists it, once it does: what a request
    /// for its candles names, and what a link color is sent.
    pub market: Option<Rc<MarketSelection>>,
}

impl Cell {
    /// `+1.25%`, or a dash while the change is not known.
    pub fn change_text(&self) -> String {
        change_text(self.change)
    }

    /// Which way it moved.
    pub fn tone(&self) -> Tone {
        Tone::of(self.change)
    }

    /// Its tags, and while the map is grouped the sector it is in.
    pub fn tags_text(&self) -> String {
        match &self.sector {
            Some(sector) => format!("{} · {sector}", self.tags),
            None => self.tags.to_string(),
        }
    }

    /// How strongly its tile is colored, from 0 to 1: full at
    /// [`FULL_CHANGE`], and rising fastest near nothing, where most days'
    /// changes are (a square root), so one percent is told from three.
    pub fn strength(&self) -> f64 {
        strength(self.change.unwrap_or(0.0))
    }

    pub fn price_text(&self) -> String {
        self.price
            .map_or_else(|| NONE.to_owned(), format::price_text)
    }

    /// `measure`'s figure (`$1.204B`), or a dash without one.
    pub fn figure(&self, measure: Measure) -> String {
        let figure = match measure {
            Measure::Volume => self.volume,
            Measure::OpenInterest => self.interest,
        };
        figure.map_or_else(|| NONE.to_owned(), format::compact_usd)
    }
}

/// How strongly a change of `change` colors a tile, from 0 to 1.
pub(super) fn strength(change: f64) -> f64 {
    if !change.is_finite() {
        return 0.0;
    }
    (change.abs() / FULL_CHANGE).min(1.0).sqrt()
}

/// The markets shown that are in one sector.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub name: Rc<str>,
    /// Which of [`Board::cells`], the largest first.
    pub cells: Vec<usize>,
    /// What they are sized by, together.
    pub weight: f64,
    /// Their changes, each counted by its market's size, over the markets
    /// that have one.
    pub change: Option<f64>,
    /// How many of them have none, and are not in it.
    pub unmeasured: usize,
}

impl Group {
    fn of(name: Rc<str>, members: Vec<usize>, cells: &[Cell]) -> Self {
        let (mut weight, mut measured, mut moved, mut unmeasured) = (0.0, 0.0, 0.0, 0);
        for cell in members.iter().map(|&at| &cells[at]) {
            weight += cell.weight;
            match cell.change {
                Some(change) => {
                    measured += cell.weight;
                    moved += cell.weight * change;
                }
                None => unmeasured += 1,
            }
        }
        Self {
            name,
            cells: members,
            weight,
            change: (measured > 0.0).then(|| moved / measured),
            unmeasured,
        }
    }

    /// `+1.25%`, or a dash while no market of it has a change.
    pub fn change_text(&self) -> String {
        change_text(self.change)
    }

    /// The whole of it, its markets sized by `measure`.
    pub fn said(&self, measure: Measure) -> String {
        let markets = match self.cells.len() {
            1 => "1 market".to_owned(),
            count => format!("{count} markets"),
        };
        let mut said = format!(
            "{}: {markets} shown, {} {} together. {} in 24 hours, each market counted by its size",
            self.name,
            format::compact_usd(self.weight),
            measure.label().to_lowercase(),
            self.change_text(),
        );
        if self.unmeasured > 0 {
            said.push_str(&format!("; {} without a change left out", self.unmeasured));
        }
        said.push('.');
        said
    }
}

/// What a map shows, as of the universe it was made from.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Board {
    /// The markets shown, the largest first.
    pub cells: Vec<Cell>,
    /// Their sectors, the largest first; none while the map is not grouped.
    pub groups: Vec<Group>,
    /// What the tiles are sized by: the measure asked for, or volume when
    /// the exchange serves none of it ([`Self::unserved`]).
    pub sized_by: Measure,
    /// The exchange publishes no open interest, which was asked for.
    pub unserved: bool,
    /// The markets the statistics list.
    pub listed: usize,
    /// How many of them have nothing to be sized by, and are left out.
    pub left_out: usize,
    /// How many of those only wait for Ferris to read their open interest.
    pub awaited: usize,
    /// What the statistics report besides their markets: a failed refresh,
    /// incomplete coverage.
    pub messages: Vec<String>,
    /// Some statistics asked for have not answered yet.
    pub waiting: bool,
    /// Some have answered, with statistics or an error.
    pub answered: bool,
    /// How many of the markets shown have a change in their statistics
    /// that cannot be shown right now, and why the first of them has none.
    pub uncolored: Option<(usize, Rc<str>)>,
}

impl Board {
    /// The `count` largest markets of `universe` by `measure`. `listed` is
    /// the exchange's catalog by catalog id, and `was` what each market
    /// traded at a day ago, for those whose statistics carry no change.
    pub fn project(
        universe: &Universe,
        measure: Measure,
        count: usize,
        listed: &HashMap<String, Rc<MarketSelection>>,
        was: &HashMap<Rc<str>, f64>,
    ) -> Self {
        let served = universe.feeds.iter().any(|feed| {
            !feed.absent() && feed.scope.fields.contains(&StatsFieldName::OpenInterest)
        });
        let polled = universe.feeds.iter().any(|feed| !feed.absent());
        let unserved = measure == Measure::OpenInterest && polled && !served;
        let sized_by = if unserved { Measure::Volume } else { measure };

        let mut cells: Vec<Cell> = universe
            .rows
            .iter()
            .filter_map(|row| cell(universe, row, sized_by, listed, was))
            .collect();
        let left_out = universe.rows.len() - cells.len();
        let awaited = match sized_by {
            Measure::Volume => 0,
            Measure::OpenInterest => universe
                .rows
                .iter()
                .filter_map(|row| {
                    let fields = &universe.market(row).fields;
                    fields.meta(StatsFieldName::OpenInterest)
                })
                .filter(FieldMeta::not_read_yet)
                .count(),
        };
        cells.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| a.id.cmp(&b.id)));
        cells.truncate(count);
        let unread = cells.iter().filter(|cell| cell.unread.is_some()).count();
        let uncolored = cells
            .iter()
            .find_map(|cell| cell.unread.clone())
            .map(|why| (unread, why));
        Self {
            cells,
            groups: Vec::new(),
            sized_by,
            unserved,
            listed: universe.rows.len(),
            left_out,
            awaited,
            messages: universe.messages.clone(),
            waiting: universe.waiting,
            answered: universe.answered,
            uncolored,
        }
    }

    /// Puts the markets shown together by the sector each is in.
    pub fn group(&mut self, sectors: &Sectors) {
        let other: Rc<str> = OTHER.into();
        let mut found: Vec<(Rc<str>, Vec<usize>)> = Vec::new();
        for (at, cell) in self.cells.iter_mut().enumerate() {
            let name = sectors.of(&cell.id).unwrap_or(&other);
            match found.iter_mut().find(|(known, _)| known == name) {
                Some((_, members)) => members.push(at),
                None => found.push((name.clone(), vec![at])),
            }
            cell.sector = Some(name.clone());
        }
        self.groups = found
            .into_iter()
            .map(|(name, members)| Group::of(name, members, &self.cells))
            .collect();
        self.groups.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    }

    /// The markets shown whose change is measured from candles
    /// ([`Cell::hours`]) and whose candles a request can name, in the
    /// map's order: whose price a day ago is wanted.
    pub fn wanted(&self) -> Vec<change::Wanted> {
        self.cells
            .iter()
            .filter(|cell| cell.hours)
            .filter_map(|cell| {
                Some(change::Wanted {
                    id: cell.id.clone(),
                    market: cell.market.clone()?,
                })
            })
            .collect()
    }
}

/// `row`'s cell, when it has something to be sized by.
fn cell(
    universe: &Universe,
    row: &Row,
    sized_by: Measure,
    listed: &HashMap<String, Rc<MarketSelection>>,
    was: &HashMap<Rc<str>, f64>,
) -> Option<Cell> {
    let market = universe.market(row);
    let (volume, interest) = (volume(universe, row), interest(universe, row));
    let weight = match sized_by {
        Measure::Volume => volume,
        Measure::OpenInterest => interest,
    }
    .filter(|weight| *weight > 0.0)?;
    let id: Rc<str> = market.market_id.as_str().into();
    let price = price(market);
    let day = universe.feed(row).day(market, universe.evaluated_at);
    let (change, hours, unread) = match day.change {
        DayStat::Known(change) => (Some(change), false, None),
        DayStat::Missing => {
            let change = price
                .zip(was.get(&id).copied())
                .and_then(|(price, was)| change::change(price, was));
            (change, true, None)
        }
        DayStat::Absent(why) => (None, false, Some(why)),
    };
    let selection = listed.get(&market.market_id).cloned();
    let tags = selection.as_ref().map_or_else(
        || product_tag(market.product).to_owned(),
        |selection| selection.tags(),
    );
    Some(Cell {
        id,
        name: market.base.as_str().into(),
        symbol: market.symbol.as_str().into(),
        tags: tags.into(),
        sector: None,
        price,
        change,
        hours,
        unread,
        volume,
        interest,
        weight,
        market: selection,
    })
}

/// A product as a market's tags name it.
fn product_tag(product: Product) -> &'static str {
    match product {
        Product::Perp => "PERP",
        Product::Future => "FUTURE",
        Product::Spot => "SPOT",
        Product::Option => "OPTION",
        Product::Other => "",
    }
}

/// A usable figure: a number that is not negative.
fn figure(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value >= 0.0)
}

/// Whether `market` is quoted in an asset taken for a dollar.
fn in_dollars(market: &StatsMarket) -> bool {
    DOLLARS.contains(&market.quote.trim().to_ascii_uppercase().as_str())
}

/// What `market` trades at, in its quote asset.
fn price(market: &StatsMarket) -> Option<f64> {
    PRICES.into_iter().find_map(|field| {
        let price = market.fields.price(field)?.usable()?;
        price
            .amount
            .as_str()
            .parse::<f64>()
            .ok()
            .filter(|price| price.is_finite() && *price > 0.0)
    })
}

/// The quote volume of `market`, as a number.
fn quote_volume(market: &StatsMarket) -> Option<f64> {
    let volume = market
        .fields
        .volume24h
        .as_ref()
        .and_then(StatsField::usable)?;
    figure(volume.quote_volume)
}

/// What `row` traded in 24 hours, in US dollars.
fn volume(universe: &Universe, row: &Row) -> Option<f64> {
    if row.usd_volume.status != Derived::Unavailable
        && let Some(volume) = figure(row.usd_volume.value)
    {
        return Some(volume);
    }
    // The universe estimates perpetuals only. A future settled in its
    // quote asset reports its volume in it.
    let market = universe.market(row);
    (market.product == Product::Future && row.family == Family::Linear && in_dollars(market))
        .then(|| quote_volume(market))
        .flatten()
}

/// What one of `row`'s quote asset is worth in US dollars: one for an
/// asset taken for a dollar, else the rate the universe converted this
/// market's volume at.
fn dollar_rate(universe: &Universe, row: &Row) -> Option<f64> {
    let market = universe.market(row);
    if in_dollars(market) {
        return Some(1.0);
    }
    if row.usd_volume.status == Derived::Unavailable {
        return None;
    }
    let quote = quote_volume(market).filter(|quote| *quote > 0.0)?;
    figure(row.usd_volume.value).map(|usd| usd / quote)
}

/// `row`'s open interest, in US dollars.
fn interest(universe: &Universe, row: &Row) -> Option<f64> {
    let market = universe.market(row);
    let interest = market
        .fields
        .open_interest
        .as_ref()
        .and_then(StatsField::usable)?;
    // Its value is in the quote asset. An amount is the base asset's only
    // for a market settled in its quote asset (else it counts contracts),
    // and is worth what this very market trades at.
    let value = figure(interest.open_interest_value).or_else(|| {
        let amount = figure(interest.open_interest_amount)?;
        (row.family == Family::Linear).then_some(amount * price(market)?)
    })?;
    figure(Some(value * dollar_rate(universe, row)?))
}

/// What a tile writes, by the room it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Label {
    /// Nothing: the tile is too small for its name.
    None,
    /// Its name alone, small.
    Name,
    /// Its name over its change.
    Both,
    /// The same, larger: there is room to spare.
    Large,
}

/// A character's width in the app's face, per point of text size.
const ADVANCE: f64 = 0.6;
/// A line's height, per point of text size.
const LINE: f64 = 1.35;
/// The room kept clear of a tile's edges, each side.
const INSET: f64 = 4.0;

impl Label {
    /// The sizes of its name and its change, in points.
    pub const fn sizes(self) -> (f32, f32) {
        match self {
            Self::None | Self::Name => (10.0, 10.0),
            Self::Both => (11.0, 10.0),
            Self::Large => (13.0, 12.0),
        }
    }

    /// Whether the change is written under the name.
    pub const fn both(self) -> bool {
        matches!(self, Self::Both | Self::Large)
    }

    /// What a tile `width` by `height` inside its edges writes of a name
    /// `name` characters long and a change `change` characters long: the
    /// most that fits whole, since a cut name names another market.
    pub fn fit(width: f64, height: f64, name: usize, change: usize) -> Self {
        let fits = |label: Self| {
            let (name_size, change_size) = label.sizes();
            let (name_size, change_size) = (f64::from(name_size), f64::from(change_size));
            let name_width = name as f64 * ADVANCE * name_size;
            let (wide, high) = if label.both() {
                (
                    name_width.max(change as f64 * ADVANCE * change_size),
                    (name_size + change_size) * LINE,
                )
            } else {
                (name_width, name_size * LINE)
            };
            width >= wide + 2.0 * INSET && height >= high + 2.0 * INSET
        };
        [Self::Large, Self::Both, Self::Name]
            .into_iter()
            .find(|label| fits(*label))
            .unwrap_or(Self::None)
    }
}
