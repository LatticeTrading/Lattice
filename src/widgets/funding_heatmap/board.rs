//! What a map shows ([`Board`]), worked out of what the session holds: the
//! coins of the statistics ([`coins`]), those that trade most or those
//! named, each a row of cells ([`Cell`]) that are stretches of time on one
//! exchange or the exchanges themselves. Nothing here asks for anything.
//!
//! Every rate is a percentage a year (simple, not compounded), so an hourly
//! exchange and an eight-hourly one compare as they are: Ferris restates the
//! current and the settled ones, and a mean by exchange is what its summary
//! says was paid over a window, spread over a year.
//!
//! A coin is what its markets are of, by name ([`coin_of`]) and by price:
//! markets of one name whose prices are further apart than [`SAME_PRICE`]
//! are two things that share a ticker, and two rows.
//!
//! A cell with no rate says why ([`Why`]), and is never a zero.

use std::{collections::HashMap, rc::Rc};

use super::settings::{Columns, HeatSettings, Order, Period};
use crate::{
    data::{
        ferris::{
            StatsFieldName,
            coin::{Named, coin_of, finds},
            funding_history::{Bucket, FundingGrid, WINDOWS},
            market_stats::{FieldState, StatsField},
            universe::{Derived, Row as StatsRow, Universe, is_dollar},
        },
        net::QueryState,
    },
    exchanges,
    shell::clock::{self, ClockPrefs},
    widgets::common::funding_paid::{Summary, unread},
};

/// The rate a cell's color is full at, either way, in percent a year.
pub(super) const FULL_RATE: f64 = 100.0;
/// How many times one price of a coin may be another's.
const SAME_PRICE: f64 = 1.1;
/// What a rate that is not known reads.
pub(super) const NONE: &str = "—";

/// A column of the map.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Column {
    /// A stretch of time from `start` (Unix milliseconds); `open` while it
    /// has not ended.
    Time {
        start: f64,
        bucket: Bucket,
        open: bool,
    },
    /// An exchange, by its id.
    Exchange(String),
}

/// The day of `start` (Unix milliseconds) in UTC: `Dec 14`.
fn day(start: f64) -> String {
    let date = clock::format_date((start / 1000.0).floor() as i64, ClockPrefs::default());
    date.rsplit_once(' ')
        .map_or(date.clone(), |(day, _)| day.to_owned())
}

/// Its number in its month.
fn number_of(start: f64) -> String {
    let day = day(start);
    day.rsplit_once(' ')
        .map_or(day.clone(), |(_, number)| number.to_owned())
}

/// The hour of the day `start` is, in UTC.
fn hour(start: f64) -> u32 {
    ((start / 3_600_000.0).floor().rem_euclid(24.0)) as u32
}

impl Column {
    /// It whole, as the strip reads it out: `Dec 14 08:00–16:00 UTC`.
    pub fn name(&self) -> String {
        match self {
            Self::Exchange(exchange) => exchanges::display_name(exchange).to_owned(),
            Self::Time {
                start,
                bucket,
                open,
            } => {
                let hours = match bucket {
                    Bucket::Day => String::new(),
                    Bucket::EightHours => {
                        let from = hour(*start);
                        format!(" {from:02}:00–{:02}:00", from + 8)
                    }
                };
                let far = if *open { ", so far" } else { "" };
                format!("{}{hours} UTC{far}", day(*start))
            }
        }
    }

    /// It as its title has room for in `width` points: a day's date or its
    /// number, the hour of what starts later in one, an exchange's name
    /// beside its logo. Nothing where it would be cut.
    pub fn title(&self, width: f32) -> String {
        let whole = |said: String| fits(&said, width).then_some(said);
        match self {
            Self::Exchange(exchange) => {
                let name = exchanges::display_name(exchange).to_owned();
                fits(&name, width - LOGO_ROOM).then_some(name)
            }
            Self::Time { start, .. } => match hour(*start) {
                0 => whole(day(*start)).or_else(|| whole(number_of(*start))),
                hour => whole(format!("{hour:02}h")),
            },
        }
        .unwrap_or_default()
    }

    /// What tells it apart.
    pub fn key(&self) -> String {
        match self {
            Self::Exchange(exchange) => exchange.clone(),
            Self::Time { start, .. } => format!("{start}"),
        }
    }
}

/// The text of the cells and the titles, and where columns are narrower than
/// [`TENTHS`]: smaller, up to the lines.
const TEXT: f32 = 10.0;
const SMALL: f32 = 9.0;
/// The narrowest column whose cells write tenths: `-99.9` with 2 clear at
/// each side, and the line.
const TENTHS: f32 = 35.0;
/// A character's width in the app's face, per point of text size.
const ADVANCE: f32 = 0.6;
/// What an exchange's logo and the gap after it take in its title.
const LOGO_ROOM: f32 = 16.0;

/// The size of the text in a column `width` points wide.
pub(super) fn text_size(width: f32) -> f32 {
    if width < TENTHS { SMALL } else { TEXT }
}

/// Whether `said` fits whole in a column `width` points wide.
fn fits(said: &str, width: f32) -> bool {
    let clear = if width < TENTHS { 1.5 } else { 5.0 };
    said.chars().count() as f32 * ADVANCE * text_size(width) + clear <= width
}

/// The room the number of a day takes where not every column can have its
/// title, with some clear of the next.
const DAY_ROOM: f32 = 17.0;

/// What `columns` are titled in `width` points each. Exchanges are named
/// where every one of them can be, and else their logos stand alone. Times
/// too narrow for a title each leave some days theirs, the newest first,
/// which reach over the columns beside them.
pub(super) fn titles(columns: &[Column], width: f32) -> Vec<String> {
    let mut titles: Vec<String> = columns.iter().map(|column| column.title(width)).collect();
    if fits("28", width) && !titles.iter().any(String::is_empty) {
        return titles;
    }
    titles.fill(String::new());
    let mut after: Option<usize> = None;
    for (at, column) in columns.iter().enumerate().rev() {
        let Column::Time { start, .. } = column else {
            continue;
        };
        let clear = after.is_none_or(|after| (after - at) as f32 * width >= DAY_ROOM);
        if clear && hour(*start) == 0 {
            titles[at] = number_of(*start);
            after = Some(at);
        }
    }
    titles
}

/// `rate` to `places`, a rate that rounds to nothing without a sign.
fn rounded(rate: f64, places: usize) -> String {
    let said = format!("{rate:.places$}");
    match said.strip_prefix('-') {
        Some(size) if size.bytes().all(|digit| matches!(digit, b'0' | b'.')) => size.to_owned(),
        _ => said,
    }
}

/// `rate` as the cells of columns `width` points wide write it: to a tenth
/// where one of two digits has room, else whole. One that does not fit is
/// not written, for a cut figure is another figure; and where `-99` does
/// not, none is, or the rates above zero alone would have figures.
pub(super) fn written(rate: f64, width: f32) -> String {
    let tenths = width >= TENTHS && rate.abs() < 99.95;
    let said = if rate.abs() >= 9_999.5 {
        format!("{}k", rounded(rate / 1_000.0, 0))
    } else {
        rounded(rate, usize::from(tenths))
    };
    if fits("-99", width) && fits(&said, width) {
        said
    } else {
        String::new()
    }
}

/// `rate` in full: `-66.27%`.
pub(super) fn percent(rate: f64) -> String {
    format!("{}%", rounded(rate, 2))
}

/// A market a cell is of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listing {
    pub exchange: String,
    pub market_id: String,
    pub symbol: String,
}

impl Listing {
    /// `Bybit 1000PEPE/USDT`.
    pub fn name(&self) -> String {
        format!(
            "{} {}",
            exchanges::display_name(&self.exchange),
            self.symbol
        )
    }
}

/// Why a cell has no rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// The exchange's statistics or its past are on their way.
    Loading,
    /// They could not be read.
    Unread,
    /// The exchange has no such perpetual.
    NotListed,
    /// It has, and no rate of it right now.
    NoRate,
    /// Nothing was settled in that time, as far as is known.
    NoSettlement,
    /// No settled rate of the market is known at all.
    NoPast,
    /// Settled rates of all of so many days are not known.
    TooLittle(u32),
}

impl Why {
    pub fn says(self) -> String {
        match self {
            Self::Loading => "Loading…".to_owned(),
            Self::Unread => "Could not be read".to_owned(),
            Self::NotListed => "Not listed".to_owned(),
            Self::NoRate => "No rate right now".to_owned(),
            Self::NoSettlement => "No funding settled".to_owned(),
            Self::NoPast => "No settled rates known".to_owned(),
            Self::TooLittle(days) => format!("Settled rates do not cover {days} days"),
        }
    }
}

/// What is to be known of a cell's rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Note {
    /// It is older than its exchange's freshness window.
    Stale,
    /// Its exchange publishes no past rates: it is the mean of the ones seen
    /// nearest each settlement.
    Sampled,
}

impl Note {
    pub const fn says(self) -> &'static str {
        match self {
            Self::Stale => "Not up to date",
            Self::Sampled => "By the rates seen nearest each settlement",
        }
    }
}

/// One cell of the map.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cell {
    /// In percent a year.
    pub rate: Result<f64, Why>,
    pub note: Option<Note>,
    pub market: Option<Rc<Listing>>,
}

impl Cell {
    fn none(why: Why, market: Option<Rc<Listing>>) -> Self {
        Self {
            rate: Err(why),
            note: None,
            market,
        }
    }
}

/// One coin's row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub coin: Rc<str>,
    /// What it traded in 24 hours on the exchanges shown, in US dollars.
    pub volume: Option<f64>,
    /// The mean of its cells that have a rate, in percent a year.
    pub mean: Option<f64>,
    /// Its market that trades most.
    pub market: Rc<Listing>,
    /// A cell a column.
    pub cells: Vec<Cell>,
}

/// What a map shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// What is on its way.
    pub loading: Option<String>,
    /// What is wrong, a sentence each.
    pub troubles: Vec<String>,
}

/// What is known of settled rates.
#[derive(Default)]
pub(super) struct Past {
    /// The grid of the exchange shown over time, while one is.
    pub grid: Option<QueryState<FundingGrid>>,
    /// The summaries of the exchanges whose means show, by exchange.
    pub summaries: Vec<(String, Summary)>,
}

/// One coin of the statistics.
#[derive(Debug)]
struct Coin {
    name: String,
    volume: Option<f64>,
    /// The price of one of it, by its market that trades most and says.
    price: Option<f64>,
    /// Each exchange's market of it that trades most, the most traded first.
    markets: Vec<StatsRow>,
}

impl Coin {
    /// Whether something priced `price` can be it; what has no price can.
    fn is(&self, price: Option<f64>) -> bool {
        match (self.price, price) {
            (Some(own), Some(other)) => own / other <= SAME_PRICE && other / own <= SAME_PRICE,
            _ => true,
        }
    }
}

/// What a dollar-quoted market trades at.
fn price_of(universe: &Universe, row: &StatsRow) -> Option<f64> {
    let market = universe.market(row);
    let field = market.fields.mark_price.as_ref();
    let price = field.and_then(StatsField::usable)?.amount.as_str();
    let price = price.trim().parse::<f64>().ok()?;
    (is_dollar(&market.quote) && price.is_finite() && price > 0.0).then_some(price)
}

/// What `row` traded in 24 hours, in US dollars.
fn volume_of(row: &StatsRow) -> Option<f64> {
    row.usd_volume
        .value
        .filter(|_| row.usd_volume.status != Derived::Unavailable)
}

/// Every coin of `universe`, the most traded first; those whose volume
/// nobody says after them, by name.
fn coins(universe: &Universe) -> Vec<Coin> {
    let mut rows: Vec<(StatsRow, Option<f64>)> = universe
        .rows
        .iter()
        .map(|row| (*row, volume_of(row)))
        .collect();
    // The market a coin is priced by comes before those held against it.
    rows.sort_by(|(a, a_volume), (b, b_volume)| {
        b_volume
            .unwrap_or(-1.0)
            .total_cmp(&a_volume.unwrap_or(-1.0))
            .then_with(|| universe.compare_keys(a, b))
    });
    let mut coins: Vec<Coin> = Vec::new();
    // The coins of a name: more than one where a ticker is shared.
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (row, volume) in rows {
        let market = universe.market(&row);
        let exchange = universe.feed(&row).scope.exchange.as_str();
        let base = price_of(universe, &row);
        let Named { coin, units } = coin_of(
            exchange,
            market.exchange_market_id.as_deref(),
            &market.base,
            market.asset_class,
        );
        let price = base.map(|price| price / units);
        let found = |name: &str, price: Option<f64>| {
            let named = by_name.get(name)?;
            named.iter().copied().find(|at| coins[*at].is(price))
        };
        // Nado writes `kPEPE` in capitals and numbers its markets: only the
        // price tells it from a coin that starts with K.
        let thousands = || {
            let (rest, price) = (coin.strip_prefix('K')?, base? / 1_000.0);
            (exchange == "nado").then(|| found(rest, Some(price)))?
        };
        match found(&coin, price).or_else(thousands) {
            Some(at) => {
                let coin = &mut coins[at];
                coin.price = coin.price.or(price);
                coin.volume = match (coin.volume, volume) {
                    (Some(all), Some(more)) => Some(all + more),
                    (all, more) => all.or(more),
                };
                let listed = |held: &StatsRow| universe.feed(held).scope.exchange == exchange;
                if !coin.markets.iter().any(listed) {
                    coin.markets.push(row);
                }
            }
            None => {
                by_name.entry(coin.clone()).or_default().push(coins.len());
                coins.push(Coin {
                    name: coin,
                    volume,
                    price,
                    markets: vec![row],
                });
            }
        }
    }
    coins.sort_by(|a, b| {
        b.volume
            .unwrap_or(-1.0)
            .total_cmp(&a.volume.unwrap_or(-1.0))
            .then_with(|| a.name.cmp(&b.name))
    });
    coins
}

/// What `row` pays now: its funding a year while that is available or stale
/// and the API restates it, as the Funding Rates' 1Y column has it.
fn rate_now(universe: &Universe, row: &StatsRow) -> Result<(f64, Option<Note>), Why> {
    let state = universe.effective(row, StatsFieldName::Funding);
    if !matches!(state, FieldState::Available | FieldState::Stale) {
        return Err(Why::NoRate);
    }
    let read = || {
        let funding = universe
            .market(row)
            .fields
            .funding
            .as_ref()?
            .value
            .as_ref()?;
        let rate = funding.equivalents.as_ref()?.annualized_percent.as_ref()?;
        let rate = rate.as_str().trim().parse::<f64>().ok()?;
        rate.is_finite().then_some(rate)
    };
    let rate = read().ok_or(Why::NoRate)?;
    Ok((rate, (state == FieldState::Stale).then_some(Note::Stale)))
}

/// What the market `id` paid over `days` days, a year, by its exchange's
/// summary.
fn mean_of(state: Option<&Summary>, id: &str, days: u32) -> Result<(f64, Option<Note>), Why> {
    let state = state.ok_or(Why::Loading)?;
    let Some(summary) = &state.data else {
        return Err(if state.error.is_some() {
            Why::Unread
        } else {
            Why::Loading
        });
    };
    let settled = summary.markets.get(id).ok_or(Why::NoPast)?;
    let window = WINDOWS.iter().position(|window| *window == days);
    let paid = window.and_then(|at| settled.paid[at]);
    let paid = paid.ok_or(Why::TooLittle(days))?;
    let note = summary.sampled.then_some(Note::Sampled);
    Ok((paid / f64::from(days) * 365.0, note))
}

/// Names apart by commas, `and` before the last.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The exchanges polled, each once, in the capabilities' order.
fn exchanges_of(universe: &Universe) -> Vec<&str> {
    let mut exchanges: Vec<&str> = Vec::new();
    for feed in universe.feeds.iter().filter(|feed| !feed.absent()) {
        if !exchanges.contains(&feed.scope.exchange.as_str()) {
            exchanges.push(&feed.scope.exchange);
        }
    }
    exchanges
}

/// The map of `universe`'s coins `settings` ask for, as far as `past` knows.
pub(super) fn board_of(universe: &Universe, past: &Past, settings: &HeatSettings) -> Board {
    let mut board = Board::default();
    statistics(universe, &mut board);
    let over_time = settings.columns() == Columns::Time;
    let grid = if over_time {
        let grid = grid_of(past, settings, &mut board);
        let Some(grid) = grid.filter(|grid| !grid.times.is_empty()) else {
            // Without a column there is no map, whatever trades.
            return board;
        };
        let (bucket, _) = settings.span().buckets();
        board.columns = grid
            .times
            .iter()
            .map(|start| Column::Time {
                start: *start,
                bucket,
                open: start + bucket.ms() > universe.evaluated_at,
            })
            .collect();
        Some(grid)
    } else {
        let exchanges = exchanges_of(universe);
        summaries(past, settings.period(), &exchanges, &mut board);
        let columns = exchanges.into_iter().map(str::to_owned);
        board.columns = columns.map(Column::Exchange).collect();
        None
    };

    let mut coins = coins(universe);
    let assets = settings.assets();
    if assets.is_empty() {
        coins.truncate(settings.count().most());
        // Nobody says what trades most: which coins these are is said.
        if !coins.is_empty() && coins.iter().all(|coin| coin.volume.is_none()) && !universe.waiting
        {
            board.troubles.push(
                "No 24h volume is published here: the coins are the first by name.".to_owned(),
            );
        }
    } else {
        coins.retain(|coin| assets.iter().any(|asset| finds(asset, &coin.name)));
        let unlisted: Vec<&str> = assets
            .iter()
            .filter(|asset| !coins.iter().any(|coin| finds(asset, &coin.name)))
            .map(String::as_str)
            .collect();
        if !unlisted.is_empty() && universe.answered && !universe.waiting {
            let place = if over_time {
                exchanges::display_name(settings.exchange())
            } else {
                "any exchange"
            };
            board.troubles.push(format!(
                "There is no perpetual of {} on {place}.",
                listed(&unlisted)
            ));
        }
    }

    board.rows = coins
        .iter()
        .map(|coin| {
            let cells = match &grid {
                Some(grid) => over(universe, coin, grid),
                None => across(universe, coin, &board.columns, past, settings.period()),
            };
            row(universe, coin, cells)
        })
        .collect();
    if settings.order() == Order::Rate {
        // Those with no rate last; what ties stays by volume.
        board.rows.sort_by(|a, b| match (a.mean, b.mean) {
            (Some(a), Some(b)) => b.total_cmp(&a),
            (a, b) => b.is_some().cmp(&a.is_some()),
        });
    }
    board
}

fn listing(universe: &Universe, row: &StatsRow) -> Rc<Listing> {
    let market = universe.market(row);
    Rc::new(Listing {
        exchange: universe.feed(row).scope.exchange.clone(),
        market_id: market.market_id.clone(),
        symbol: market.symbol.clone(),
    })
}

fn row(universe: &Universe, coin: &Coin, cells: Vec<Cell>) -> Row {
    let rates = || cells.iter().filter_map(|cell| cell.rate.ok());
    let known = rates().count();
    Row {
        coin: coin.name.as_str().into(),
        volume: coin.volume,
        mean: (known > 0).then(|| rates().sum::<f64>() / known as f64),
        market: listing(universe, &coin.markets[0]),
        cells,
    }
}

/// `coin`'s cells over time: its market's rates in `grid`.
fn over(universe: &Universe, coin: &Coin, grid: &FundingGrid) -> Vec<Cell> {
    let market = listing(universe, &coin.markets[0]);
    let known = grid.markets.get(&market.market_id);
    (0..grid.times.len())
        .map(|at| {
            let rate = match known {
                Some(rates) => rates[at].ok_or(Why::NoSettlement),
                None => Err(Why::NoPast),
            };
            Cell {
                rate,
                note: None,
                market: Some(market.clone()),
            }
        })
        .collect()
}

/// `coin`'s cells across the exchanges of `columns`: what its market on each
/// pays now, or paid on average.
fn across(
    universe: &Universe,
    coin: &Coin,
    columns: &[Column],
    past: &Past,
    period: Period,
) -> Vec<Cell> {
    let cell = |exchange: &str| {
        let on = |row: &&StatsRow| universe.feed(row).scope.exchange == exchange;
        let Some(row) = coin.markets.iter().find(on) else {
            let feeds = universe.feeds.iter();
            let mut feeds = feeds.filter(|feed| feed.scope.exchange == exchange);
            let missing = feeds.find(|feed| !feed.absent() && feed.snapshot.is_none());
            let why = match missing {
                Some(feed) if feed.error.is_some() => Why::Unread,
                Some(_) => Why::Loading,
                None => Why::NotListed,
            };
            return Cell::none(why, None);
        };
        let market = Some(listing(universe, row));
        let read = match period.days() {
            None => rate_now(universe, row),
            Some(days) => {
                let mut summaries = past.summaries.iter();
                let summary = summaries.find(|(of, _)| of == exchange);
                let id = &universe.market(row).market_id;
                mean_of(summary.map(|(_, state)| state), id, days)
            }
        };
        match read {
            Ok((rate, note)) => Cell {
                rate: Ok(rate),
                note,
                market,
            },
            Err(why) => Cell::none(why, market),
        }
    };
    columns
        .iter()
        .map(|column| match column {
            Column::Exchange(exchange) => cell(exchange),
            Column::Time { .. } => Cell::none(Why::NotListed, None),
        })
        .collect()
}

/// What is to be said of the statistics the coins and the rates of now are
/// of.
fn statistics(universe: &Universe, board: &mut Board) {
    if universe.waiting {
        board.loading = Some("Loading the exchanges' statistics…".to_owned());
    }
    let mut failed: Vec<(&str, &str)> = Vec::new();
    for feed in universe.feeds.iter().filter(|feed| !feed.absent()) {
        if let Some(error) = &feed.error {
            failed.push((&feed.label, &error.message));
        }
    }
    if !failed.is_empty() {
        let said: Vec<String> = failed
            .iter()
            .map(|(label, why)| format!("{label}: {why}"))
            .collect();
        board.troubles.push(format!(
            "Could not refresh the statistics. {}",
            said.join(" ")
        ));
    }
}

/// The grid of the exchange shown over time, and what is to be said of it.
fn grid_of(past: &Past, settings: &HeatSettings, board: &mut Board) -> Option<Rc<FundingGrid>> {
    let exchange = exchanges::display_name(settings.exchange());
    let state = past.grid.as_ref().filter(|state| !state.is_loading());
    let Some(state) = state else {
        board.loading = Some(format!("Loading the funding history of {exchange}…"));
        return None;
    };
    let failed = state.error.as_ref();
    let Some(grid) = &state.data else {
        // The rates of now need no history.
        const ELSEWHERE: &str = "What every exchange pays now is under By exchange.";
        board
            .troubles
            .extend(failed.map(|error| match error.status {
                Some(501) => format!("{exchange} has no funding history. {ELSEWHERE}"),
                _ => format!("{} {ELSEWHERE}", unread("funding history", error)),
            }));
        return None;
    };
    if grid.markets.is_empty() {
        let nothing = format!("There is no funding history of {exchange} yet.");
        board.troubles.push(nothing);
        return None;
    }
    if grid.stale || failed.is_some() {
        let old = format!("The funding history of {exchange} is not up to date.");
        board.troubles.push(old);
    }
    Some(grid.clone())
}

/// What is to be said of the summaries the means over `period` are of, for
/// `exchanges`.
fn summaries(past: &Past, period: Period, exchanges: &[&str], board: &mut Board) {
    if period.days().is_none() {
        return;
    }
    let states = || {
        let summaries = past.summaries.iter();
        summaries.filter(|(exchange, _)| exchanges.contains(&exchange.as_str()))
    };
    let filling: Vec<&str> = states()
        .filter(|(_, state)| state.data.as_ref().is_some_and(|summary| !summary.complete))
        .map(|(exchange, _)| exchanges::display_name(exchange))
        .collect();
    if states().any(|(_, state)| state.is_loading()) {
        board.loading = Some("Loading what the exchanges have paid…".to_owned());
    } else if !filling.is_empty() {
        let filling = listed(&filling);
        board.loading = Some(format!("The past of {filling} is still being fetched."));
    }
    let mut failures: Vec<(String, Vec<&str>)> = Vec::new();
    let mut old: Vec<&str> = Vec::new();
    for (exchange, state) in states() {
        match (&state.data, &state.error) {
            (None, Some(error)) => {
                let why = match error.status {
                    Some(501) => "No funding history.".to_owned(),
                    _ => unread("funding history", error),
                };
                match failures.iter_mut().find(|(said, _)| *said == why) {
                    Some((_, names)) => names.push(exchanges::display_name(exchange)),
                    None => failures.push((why, vec![exchanges::display_name(exchange)])),
                }
            }
            (Some(summary), error) if summary.stale || error.is_some() => {
                old.push(exchanges::display_name(exchange))
            }
            _ => {}
        }
    }
    let all = states().count();
    for (why, names) in failures {
        board.troubles.push(if names.len() == all && all > 1 {
            why
        } else {
            format!("{}: {why}", listed(&names))
        });
    }
    if !old.is_empty() {
        board
            .troubles
            .push(format!("What {} paid is not up to date.", listed(&old)));
    }
}
