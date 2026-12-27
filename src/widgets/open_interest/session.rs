//! The Open Interest Tracker's session ([`Tracker`]): the statistics
//! watches and candle feeds its markets need, the open interest it has
//! sampled from them ([`Samples`]), and the rows its view shows (the
//! widget's data, described in the parent module).
//!
//! Everything a row says is worked out by functions of what was read and
//! when ([`reading`], [`Samples::change`], [`bars_change`], [`Tag::of`],
//! [`row`]); the session only keeps them fed.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::{OpenInterestSettings, Window};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, CandleFeed, Capabilities, Ferris, MarketKey, MarketSelection, MarketStatsScope,
            MarketType, Product, StatsFieldName, StatsSnapshot, Timeframe,
            market_stats::{FieldState, OpenInterest, StatsMarket},
            stats_scopes,
            universe::FeedSnap,
        },
        net::{QueryState, Watch},
    },
    exchanges, format,
    widgets::common::{Keyed, Shared},
};

/// What has open interest: the products whose statistics are asked for.
pub(super) const PRODUCTS: [Product; 2] = [Product::Perp, Product::Future];
/// The fields asked for: the open interest, and the prices it is valued
/// at.
pub(super) const FIELDS: [StatsFieldName; 3] = [
    StatsFieldName::OpenInterest,
    StatsFieldName::MarkPrice,
    StatsFieldName::LastPrice,
];
/// The price open interest is valued at, in order of preference: the mark,
/// which positions are valued at.
const PRICES: [StatsFieldName; 2] = [StatsFieldName::MarkPrice, StatsFieldName::LastPrice];
/// Quote assets taken for a dollar, as the app's other figures take them.
const DOLLARS: [&str; 4] = ["USD", "USDT", "USDC", "USDT0"];
/// How often the rows are made again while shown: a window warms up, a
/// value turns stale and a price moves without new statistics.
const TICK: Duration = Duration::from_secs(2);
/// What a cell with nothing to show reads.
pub(super) const NONE: &str = "—";
/// What a change reads until its window is spanned.
pub(super) const WARMING: &str = "warming up";

/// The least time between two samples of a market, in milliseconds: a
/// minute, which a day of is 1,440 samples.
pub(super) const CADENCE: f64 = 60_000.0;
/// The samples kept of a market at most: a day at [`CADENCE`], and what
/// [`slack`] allows before it.
pub(super) const MAX_SAMPLES: usize = 1_600;
/// The candles a price's change is measured from: five-minute bars, whose
/// history reaches five days back.
pub(super) const TIMEFRAME: Timeframe = Timeframe::M5;

/// How much older than `window` a sample may be and still be what the
/// change is measured from, in milliseconds: a twentieth of the window, and
/// no less than three samples' time (or than the figure sampled counted as
/// fresh for: [`Sample::lasts`]). Sampling stops while the statistics do
/// (the app asleep, the exchange unreachable), and a change measured across
/// such a gap would not be the window's.
pub(super) fn slack(window: Window) -> f64 {
    (window.millis() / 20.0).max(3.0 * CADENCE)
}

/// What a sampled figure counts: one is never measured against the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Basis {
    /// The base asset (or contracts): what the venue reports, or its value
    /// at the market's own price.
    Amount,
    /// The quote asset: all there is where the venue reports a value that
    /// cannot be turned into an amount.
    Value,
}

/// A market's open interest and price at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sample {
    /// When the backend received the open interest (Unix milliseconds).
    pub at: f64,
    /// The open interest, in the samples' [`Basis`].
    pub interest: f64,
    /// What the market traded at, when the statistics said.
    pub price: Option<f64>,
    /// How long its open interest counted as fresh, in milliseconds: where
    /// that is read every five minutes, the next sample is as far off.
    pub lasts: f64,
}

/// What the samples hold for a moment in the past.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// The sample to measure from.
    At(Sample),
    /// None yet: the milliseconds until one is old enough.
    Warming(f64),
}

/// One market's samples, oldest first: a ring of at most [`MAX_SAMPLES`],
/// no two closer than [`CADENCE`], none older than the longest window and
/// its [`slack`]. Ferris serves no open interest history, so these are all
/// a change can be measured from: they start when the session starts
/// watching the market, and end with it.
#[derive(Debug, Default)]
pub(super) struct Samples {
    basis: Option<Basis>,
    kept: VecDeque<Sample>,
}

impl Samples {
    /// Keeps `sample` when it is at least [`CADENCE`] after the newest
    /// kept, and drops what is too old to measure the longest window from.
    /// A sample counted in another `basis` starts the ring again. Says
    /// whether it was kept.
    pub fn record(&mut self, basis: Basis, sample: Sample) -> bool {
        if !(sample.at.is_finite() && sample.interest.is_finite()) {
            return false;
        }
        if self.basis != Some(basis) {
            self.kept.clear();
            self.basis = Some(basis);
        }
        if self
            .kept
            .back()
            .is_some_and(|newest| sample.at < newest.at + CADENCE)
        {
            return false;
        }
        self.kept.push_back(sample);
        let oldest = sample.at - Window::LONGEST.millis() - slack(Window::LONGEST);
        while self.kept.len() > MAX_SAMPLES
            || self.kept.front().is_some_and(|kept| kept.at < oldest)
        {
            self.kept.pop_front();
        }
        true
    }

    /// How many samples are kept.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    /// The sample to measure `window`'s change from as of `now`: the newest
    /// taken a window ago or earlier, unless it is older than [`slack`]
    /// allows. Without one, how long until the oldest sample after it is a
    /// window old: the whole window when there is none.
    fn then(&self, window: Window, now: f64) -> Then {
        let target = now - window.millis();
        let after = self.kept.partition_point(|sample| sample.at <= target);
        let before = after.checked_sub(1).and_then(|at| self.kept.get(at));
        match (before, self.kept.get(after)) {
            (Some(sample), _) if target - sample.at <= slack(window).max(sample.lasts) => {
                Then::At(*sample)
            }
            (_, Some(next)) => Then::Warming(next.at - target),
            (_, None) => Then::Warming(window.millis()),
        }
    }

    /// How far the open interest, `current` now in `basis`, moved over
    /// `window`: warming up until the samples span the window.
    pub fn change(&self, basis: Basis, window: Window, now: f64, current: f64) -> Change {
        if self.basis.is_some_and(|kept| kept != basis) {
            return Change::warming(window.millis());
        }
        match self.then(window, now) {
            Then::At(sample) => Change::between(sample.interest, current),
            Then::Warming(left) => Change::warming(left),
        }
    }

    /// How far the price, `current` now, moved over `window`, from the
    /// prices sampled with the open interest: what is shown of a market
    /// whose candles do not reach.
    pub fn price_change(&self, window: Window, now: f64, current: f64) -> Change {
        match self.then(window, now) {
            Then::At(sample) => sample
                .price
                .map_or(Change::Unknown, |then| Change::between(then, current)),
            Then::Warming(left) => Change::warming(left),
        }
    }
}

/// Which way a figure moved, to the hundredth of a percent shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Up,
    Down,
    Flat,
}

impl Direction {
    pub fn of(fraction: f64) -> Self {
        let points = (fraction * 10_000.0).round();
        if points > 0.0 {
            Self::Up
        } else if points < 0.0 {
            Self::Down
        } else {
            Self::Flat
        }
    }
}

/// A figure's change over a window, as its cell shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Change {
    /// The fraction it moved by.
    Moved(f64),
    /// Not known until the samples span the window: in about this many
    /// minutes.
    Warming(u32),
    /// Its candles are on their way.
    Loading,
    /// There is nothing to measure.
    Unknown,
}

impl Change {
    /// The change from `then` to `now`; unknown from nothing.
    fn between(then: f64, now: f64) -> Self {
        let fraction = now / then - 1.0;
        if then > 0.0 && fraction.is_finite() {
            Self::Moved(fraction)
        } else {
            Self::Unknown
        }
    }

    /// Warming up for `left` more milliseconds.
    fn warming(left: f64) -> Self {
        // `as` saturates.
        Self::Warming((left / 60_000.0).ceil().max(1.0) as u32)
    }

    /// Which way it moved, when it is known.
    pub fn direction(self) -> Option<Direction> {
        match self {
            Self::Moved(fraction) => Some(Direction::of(fraction)),
            _ => None,
        }
    }

    /// What its cell reads: `+1.25%`, `warming up`, `—`.
    pub fn text(self) -> String {
        match self {
            Self::Moved(fraction) => format::signed_percent(fraction),
            Self::Warming(_) => WARMING.to_owned(),
            Self::Loading => "loading…".to_owned(),
            Self::Unknown => NONE.to_owned(),
        }
    }
}

/// A span of minutes as a hint says it: `42m`, `23h 5m`.
pub(super) fn minutes_text(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// What a price and an open interest moving together say of who is
/// trading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Quadrant {
    /// Price up, open interest up.
    LongsOpening,
    /// Price down, open interest up.
    ShortsOpening,
    /// Price down, open interest down.
    LongsClosing,
    /// Price up, open interest down.
    ShortsCovering,
}

impl Quadrant {
    /// The quadrant of a price and an open interest that both moved; none
    /// while either is flat.
    pub fn of(price: Direction, interest: Direction) -> Option<Self> {
        match (price, interest) {
            (Direction::Up, Direction::Up) => Some(Self::LongsOpening),
            (Direction::Down, Direction::Up) => Some(Self::ShortsOpening),
            (Direction::Down, Direction::Down) => Some(Self::LongsClosing),
            (Direction::Up, Direction::Down) => Some(Self::ShortsCovering),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LongsOpening => "Longs opening",
            Self::ShortsOpening => "Shorts opening",
            Self::LongsClosing => "Longs closing",
            Self::ShortsCovering => "Shorts covering",
        }
    }

    /// Whether the price rose: what colors the tag.
    pub const fn rising(self) -> bool {
        matches!(self, Self::LongsOpening | Self::ShortsCovering)
    }
}

/// A row's positioning tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tag {
    Is(Quadrant),
    /// The price or the open interest is where it was.
    Flat,
    /// One of the changes is warming up: for about this many minutes.
    Warming(u32),
    /// One of the changes is not known.
    Unknown,
}

impl Tag {
    /// The tag of a window's price change and open interest change.
    pub fn of(price: Change, interest: Change) -> Self {
        match (price, interest) {
            (Change::Moved(price), Change::Moved(interest)) => {
                Quadrant::of(Direction::of(price), Direction::of(interest))
                    .map_or(Self::Flat, Self::Is)
            }
            (Change::Warming(a), Change::Warming(b)) => Self::Warming(a.max(b)),
            (Change::Warming(left), Change::Moved(_))
            | (Change::Moved(_), Change::Warming(left)) => Self::Warming(left),
            _ => Self::Unknown,
        }
    }

    /// What its cell reads.
    pub const fn text(self) -> &'static str {
        match self {
            Self::Is(quadrant) => quadrant.label(),
            Self::Flat => "Flat",
            Self::Warming(_) => WARMING,
            Self::Unknown => NONE,
        }
    }
}

/// How far the price moved over `window` as of `now` (Unix milliseconds),
/// from [`TIMEFRAME`] `bars`, oldest first: from where it was a window ago
/// (within the bar that held that moment, as far from its open to its close
/// as the moment is into it) to the newest bar's close. `None` when the
/// bars do not reach a window back, hold nothing near that moment, or have
/// stopped.
pub(super) fn bars_change(bars: &[Candle], window: Window, now: f64) -> Option<f64> {
    let step = TIMEFRAME.seconds();
    // A quiet market skips a bar or two.
    let near = 3.0 * step;
    let now = now / 1_000.0;
    let newest = bars.last()?;
    if now - newest.time > near {
        return None;
    }
    let target = now - window.millis() / 1_000.0;
    let held = bars
        .partition_point(|bar| bar.time <= target)
        .checked_sub(1)?;
    let bar = bars[held];
    let into = target - bar.time;
    let then = if into < step {
        bar.open + (bar.close - bar.open) * (into / step)
    } else if into <= near {
        bar.close
    } else {
        return None;
    };
    let fraction = newest.close / then - 1.0;
    (then > 0.0 && fraction.is_finite()).then_some(fraction)
}

/// A market's candles as a row reads them.
#[derive(Clone, Copy, Debug)]
pub(super) enum Bars<'a> {
    /// Their history is on its way.
    Loading,
    /// What the feed holds, oldest first.
    Known(&'a [Candle]),
    /// No feed is held for the market.
    Missing,
}

/// Why a row shows no open interest: said in its place, and above the
/// table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Trouble {
    /// In the row, where the figure would be.
    pub short: &'static str,
    /// The whole of it.
    pub why: String,
    /// It only has to be waited for: nothing to warn of.
    pub passing: bool,
}

/// A market's open interest, as its statistics give it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interest {
    /// What is open, in the base asset or in contracts: the amount
    /// reported, or the value reported at the market's own price where the
    /// market is settled in its quote asset.
    pub amount: Option<f64>,
    /// Whether the amount counts contracts: a market settled in its base
    /// asset reports those.
    pub contracts: bool,
    /// What it is worth in the quote asset: the value reported, or the
    /// amount at the market's own price where the market is settled in its
    /// quote asset.
    pub value: Option<f64>,
    /// Whether it is within its exchange's freshness window.
    pub fresh: bool,
    /// How long that window is, in milliseconds.
    pub lasts: f64,
    /// When the backend received it (Unix milliseconds), if it says.
    pub received: Option<f64>,
}

impl Interest {
    /// The figure sampled, and what it counts: the amount where there is
    /// one, so a price moving does not read as positions opening.
    pub fn measure(&self) -> Option<(Basis, f64)> {
        self.amount
            .map(|amount| (Basis::Amount, amount))
            .or(self.value.map(|value| (Basis::Value, value)))
    }
}

/// What a market's statistics say of it at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Reading {
    pub interest: Option<Interest>,
    /// What the market trades at, in its quote asset.
    pub price: Option<f64>,
    /// Why there is no open interest; none while it is only on its way.
    pub trouble: Option<Trouble>,
}

impl Reading {
    /// The sample this reading makes at `now`: none without open interest,
    /// or of one that is stale (it was sampled when it was received).
    pub fn sample(&self, now: f64) -> Option<(Basis, Sample)> {
        let interest = self.interest.as_ref().filter(|interest| interest.fresh)?;
        let (basis, measure) = interest.measure()?;
        let at = interest
            .received
            .filter(|at| at.is_finite())
            .map_or(now, |at| at.min(now));
        Some((
            basis,
            Sample {
                at,
                interest: measure,
                price: self.price,
                lasts: interest.lasts,
            },
        ))
    }
}

/// The statistics polled, as of one moment.
pub(super) struct Polled {
    /// The exchanges whose scopes were looked for: one of them with no
    /// feed serves no statistics, while one not among them is not known
    /// yet.
    pub exchanges: Vec<String>,
    pub snaps: Vec<FeedSnap>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A usable figure: a number that is not negative.
fn figure(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value >= 0.0)
}

/// The settlement asset a selection names: its own member, or what follows
/// the colon of its request symbol (`BTC/USDT:USDT`, `BTC/USD:BTC-261225`).
fn settlement(market: &MarketSelection) -> Option<&str> {
    market.settle.as_deref().or_else(|| {
        let (_, settled) = market.request_symbol.split_once(':')?;
        settled.split('-').next().filter(|asset| !asset.is_empty())
    })
}

/// `market`'s statistics and the feed they came in, among `snaps` (its
/// exchange's, of its product), as the Market Data finds them: by its
/// catalog id, which the statistics share; a perpetual without one (the
/// default market, a selection saved by an old build) by its base and
/// quote, and its settlement where both say one.
fn statistics<'a>(
    snaps: &[&'a FeedSnap],
    market: &MarketSelection,
) -> Option<(&'a FeedSnap, &'a StatsMarket)> {
    let listed = |stats: &StatsMarket| match market.market_id.as_deref() {
        Some(id) => stats.market_id == id,
        None => {
            market.kind == MarketType::Perp
                && stats.product == Product::Perp
                && same(&stats.base, &market.base)
                && same(&stats.quote, &market.quote)
                && match (stats.settle.as_deref(), settlement(market)) {
                    (Some(theirs), Some(mine)) => same(theirs, mine),
                    _ => true,
                }
        }
    };
    snaps
        .iter()
        .copied()
        .filter_map(|snap| {
            let markets = &snap.snapshot.as_ref()?.markets;
            let stats = markets.iter().rev().find(|stats| listed(stats))?;
            Some((snap, stats))
        })
        .next_back()
}

/// What `stats`' market trades at, in its quote asset.
fn price(stats: &StatsMarket) -> Option<f64> {
    PRICES.into_iter().find_map(|field| {
        let price = stats.fields.price(field)?.usable()?;
        price
            .amount
            .as_str()
            .parse::<f64>()
            .ok()
            .filter(|price| price.is_finite() && *price > 0.0)
    })
}

/// `reported` as the widget shows it: each denomination as reported, and
/// the one that is not worked out from the other at the market's own
/// `price` where the market is settled in its quote asset (a contract count
/// and another asset never are). `None` when neither is reported.
fn interest_of(
    stats: &StatsMarket,
    reported: &OpenInterest,
    price: Option<f64>,
    (fresh, lasts): (bool, f64),
    received: Option<f64>,
) -> Option<Interest> {
    let amount = figure(reported.open_interest_amount);
    let value = figure(reported.open_interest_value);
    if amount.is_none() && value.is_none() {
        return None;
    }
    let settled_in = |asset: &str| {
        stats
            .settle
            .as_deref()
            .is_some_and(|settle| same(settle, asset))
    };
    let price = price.filter(|_| settled_in(&stats.quote));
    Some(Interest {
        amount: amount.or_else(|| Some(value? / price?)),
        contracts: amount.is_some() && settled_in(&stats.base),
        value: value.or_else(|| Some(amount? * price?)),
        fresh,
        lasts,
        received,
    })
}

/// What the statistics `polled` say of `market` as of `now` (Unix
/// milliseconds), and why when they hold no open interest for it: the
/// exchange does not publish it; its statistics failed, do not list the
/// market, or mark the figure unavailable, or not read yet.
pub(super) fn reading(market: &MarketSelection, polled: &Polled, now: f64) -> Reading {
    let exchange = exchanges::display_name(&market.exchange);
    let product = market.kind.product();
    let mine: Vec<&FeedSnap> = polled
        .snaps
        .iter()
        .filter(|snap| {
            same(&snap.scope.exchange, &market.exchange)
                && snap.scope.partition.product == product
                && !snap.absent()
        })
        .collect();
    let found = statistics(&mine, market);
    let price = found.and_then(|(_, stats)| price(stats));
    let absent = |short: &'static str, why: String| Reading {
        interest: None,
        price,
        trouble: Some(Trouble {
            short,
            why,
            passing: false,
        }),
    };
    if !polled
        .exchanges
        .iter()
        .any(|known| same(known, &market.exchange))
    {
        // Its exchange's scopes are not known yet.
        return Reading::default();
    }
    let field = StatsFieldName::OpenInterest;
    if !mine.iter().any(|snap| snap.scope.fields.contains(&field)) {
        let products = if product == Product::Future {
            "futures"
        } else {
            "perpetuals"
        };
        return absent(
            "not published",
            format!("{exchange} does not publish open interest for its {products}."),
        );
    }
    let Some((snap, stats)) = found else {
        let waited = mine.iter().filter(|snap| snap.snapshot.is_none());
        let failed = waited.clone().find_map(|snap| snap.error.as_ref());
        return match failed {
            Some(error) => absent(
                "failed",
                format!(
                    "{exchange}'s statistics could not be read: {}",
                    error.message
                ),
            ),
            // On their way.
            None if waited.count() > 0 => Reading::default(),
            None => absent(
                "not listed",
                format!("{exchange}'s statistics do not list {}.", market.symbol),
            ),
        };
    };
    let listed = stats.fields.open_interest.as_ref();
    let fresh = snap.effective(stats, field, now) == FieldState::Available;
    let lasts = snap.scope.capability.stale_after(product, field);
    let interest = listed.and_then(|field| {
        interest_of(
            stats,
            field.usable()?,
            price,
            (fresh, lasts),
            field.received_timestamp,
        )
    });
    match interest {
        Some(interest) => Reading {
            interest: Some(interest),
            price,
            trouble: None,
        },
        // Said of the exchange, so several such rows say it once.
        None if listed.is_some_and(|field| field.meta().not_read_yet()) => Reading {
            interest: None,
            price,
            trouble: Some(Trouble {
                short: NONE,
                why: format!(
                    "Not read yet: {exchange}'s open interest comes in the first minutes, the \
                     largest markets first."
                ),
                passing: true,
            }),
        },
        None => {
            let reason = listed.and_then(|field| field.meta().why());
            absent(
                "unavailable",
                match reason {
                    Some(reason) => format!(
                        "{exchange} has no open interest for {} right now: {reason}",
                        market.symbol
                    ),
                    None => format!(
                        "{exchange} has no open interest for {} right now.",
                        market.symbol
                    ),
                },
            )
        }
    }
}

/// A figure in a short form: `532.4`, `19.30K`, `1.204B`.
fn compact(value: f64) -> String {
    if value.abs() < 1_000.0 {
        return format::quantity(value);
    }
    let short = format::compact_usd(value);
    short.replacen('$', "", 1)
}

/// A watched market, with what its row is known by.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Watched {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
    /// Whether it is the market the widget's link color was last sent.
    pub linked: bool,
}

/// The markets `settings` show, in the table's order: the linked one, then
/// the watched ones as they were added.
pub(super) fn ordered(settings: &OpenInterestSettings) -> Vec<Watched> {
    let linked = settings.linked().map(MarketSelection::identity);
    settings
        .markets()
        .into_iter()
        .map(|market| {
            let key = market.identity();
            Watched {
                linked: linked.as_ref() == Some(&key),
                key,
                market: Rc::new(market),
            }
        })
        .collect()
}

/// One watched market's row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
    pub linked: bool,
    /// What is open, as the venue counts it: `52,310.5 BTC`,
    /// `1.204M contracts`.
    pub coins: String,
    /// What it is worth: `$3.139B`, or in the quote asset where that is
    /// not taken for a dollar (`1.2M EUR`).
    pub worth: String,
    /// How far the open interest moved over each of [`Window::ALL`].
    pub interest: [Change; 2],
    /// How far the price moved over each of [`Window::ALL`].
    pub price: [Change; 2],
    /// What the two say together, over the window the settings name.
    pub tag: Tag,
    /// Why there is no open interest to show.
    pub trouble: Option<Trouble>,
    /// The open interest is older than its exchange's freshness window.
    pub stale: bool,
}

/// `watched`'s row as of `now` (Unix milliseconds): its open interest from
/// the statistics `polled`, its changes from its `samples`, its price's
/// from its `bars` (and from the samples where they do not reach), and its
/// tag over `tag_window`.
pub(super) fn row(
    watched: &Watched,
    polled: &Polled,
    samples: Option<&Samples>,
    bars: Bars<'_>,
    tag_window: Window,
    now: f64,
) -> Row {
    let market = &watched.market;
    let reading = reading(market, polled, now);
    let none = Samples::default();
    let samples = samples.unwrap_or(&none);
    let measure = reading.interest.as_ref().and_then(Interest::measure);
    let interest = Window::ALL.map(|window| match measure {
        Some((basis, current)) => samples.change(basis, window, now, current),
        None => Change::Unknown,
    });
    let price = Window::ALL.map(|window| {
        let charted = match bars {
            Bars::Known(bars) => bars_change(bars, window, now),
            Bars::Loading | Bars::Missing => None,
        };
        match (charted, reading.price) {
            (Some(fraction), _) => Change::Moved(fraction),
            (None, _) if matches!(bars, Bars::Loading) => Change::Loading,
            (None, Some(current)) => samples.price_change(window, now, current),
            (None, None) => Change::Unknown,
        }
    });
    let at = tag_window.index();
    let shown = reading.interest.as_ref();
    let coins = shown.and_then(|interest| {
        let unit = if interest.contracts {
            "contracts"
        } else {
            market.base.as_str()
        };
        Some(format!("{} {unit}", compact(interest.amount?)))
    });
    let worth = shown.and_then(|interest| {
        let value = interest.value?;
        let quote = market.quote.trim().to_ascii_uppercase();
        Some(if DOLLARS.contains(&quote.as_str()) {
            format::compact_usd(value)
        } else {
            format!("{} {quote}", compact(value))
        })
    });
    Row {
        key: watched.key.clone(),
        market: market.clone(),
        linked: watched.linked,
        coins: coins.unwrap_or_else(|| NONE.to_owned()),
        worth: worth.unwrap_or_else(|| NONE.to_owned()),
        interest,
        price,
        tag: Tag::of(price[at], interest[at]),
        stale: shown.is_some_and(|interest| !interest.fresh),
        trouble: reading.trouble,
    }
}

/// What the widget says above its rows, besides them.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// No exchange serves open interest statistics.
    Unsupported,
    Ready,
}

/// One scope the session polls, and its query's state.
#[derive(Clone)]
struct Feed {
    scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
    }
}

/// The scopes polled, and the exchanges they were looked for.
#[derive(Clone, Default, PartialEq)]
struct Polling {
    exchanges: Vec<String>,
    feeds: Vec<Feed>,
}

impl Polling {
    /// What the feeds hold now (tracked).
    fn polled(&self) -> Polled {
        let snaps = self
            .feeds
            .iter()
            .map(|feed| {
                feed.state.with(|state| {
                    FeedSnap::new(feed.scope.clone(), state.data.clone(), state.error.clone())
                })
            })
            .collect();
        Polled {
            exchanges: self.exchanges.clone(),
            snaps,
        }
    }
}

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// An Open Interest Tracker's session state: what its view shows (its
/// watches, candle feeds and samples live in the effects `new` starts).
pub(crate) struct Tracker {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// What to say above the rows.
    pub(super) status: Memo<Status>,
    /// The rows, in the table's order, updated while the widget is visible.
    pub(super) rows: Signal<Shared<Vec<Row>>>,
}

impl Tracker {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<OpenInterestSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let polling = signal(Polling::default());
        // Whether any exchange serves open interest;
        // `None` until the capabilities are known.
        let offered = signal(None::<bool>);
        let watched = computed(move || settings.with(ordered));
        let tag_window = computed(move || settings.with(OpenInterestSettings::tag_window));
        let exchanges = computed(move || {
            let mut exchanges: Vec<String> = watched.with(|watched| {
                watched
                    .iter()
                    .map(|watched| watched.market.exchange.clone())
                    .collect()
            });
            exchanges.sort();
            exchanges.dedup();
            exchanges
        });
        follow_exchanges(scope, ferris.clone(), found, exchanges, polling, offered);

        let status = computed(move || {
            let failed = found.with(|state| match (&state.data, &state.error) {
                (None, None) => Some(Status::Loading),
                (None, Some(error)) => Some(Status::Failed(error.message.clone())),
                _ => None,
            });
            match (failed, offered.get()) {
                (Some(status), _) => status,
                (None, Some(false)) => Status::Unsupported,
                _ => Status::Ready,
            }
        });

        // One candle feed per market, shared with whatever else charts it:
        // a market the settings drop is let go, one they keep keeps its
        // lease. The rows read the feeds on their own tick, so a feed's
        // changes need no telling.
        let candles: Rc<Keyed<MarketKey, CandleFeed>> = Rc::default();
        let leased = signal(0_u64);
        {
            let candles = candles.clone();
            effect(move || {
                watched.with(|watched| {
                    untracked(|| {
                        candles.follow(
                            watched
                                .iter()
                                .map(|watched| (watched.key.clone(), watched.market.clone())),
                            |_, _| true,
                            |market| ferris.candles(market, TIMEFRAME, || {}),
                        );
                    });
                });
                leased.set(leased.get_untracked().wrapping_add(1));
            });
        }

        // The samples: taken whenever statistics arrive, hidden or not, so
        // the windows warm up while the widget is anywhere in the
        // workspace. A market no longer watched loses its samples.
        let history: Rc<RefCell<HashMap<MarketKey, Samples>>> = Rc::default();
        {
            let history = history.clone();
            effect(move || {
                let polled = polling.with(Polling::polled);
                let now = unix_ms();
                watched.with(|watched| {
                    let mut history = history.borrow_mut();
                    history.retain(|key, _| watched.iter().any(|watched| watched.key == *key));
                    for watched in watched {
                        if let Some((basis, sample)) =
                            reading(&watched.market, &polled, now).sample(now)
                        {
                            history
                                .entry(watched.key.clone())
                                .or_default()
                                .record(basis, sample);
                        }
                    }
                });
            });
        }

        let rows = signal(Shared::new(Vec::new()));
        scope.while_visible(move || {
            // Bumped every tick while there are rows to make again.
            let tick = signal(0_u64);
            let (candles, history) = (candles.clone(), history.clone());
            effect(move || {
                tick.get();
                leased.get();
                let now = unix_ms();
                let polled = polling.with(Polling::polled);
                let window = tag_window.get();
                let next: Vec<Row> = watched.with(|watched| {
                    let history = history.borrow();
                    candles.with(|held| {
                        watched
                            .iter()
                            .map(|watched| {
                                let samples = history.get(&watched.key);
                                let feed = held
                                    .iter()
                                    .find_map(|(key, feed)| (*key == watched.key).then_some(feed));
                                match feed {
                                    Some(feed) if feed.loading() => {
                                        row(watched, &polled, samples, Bars::Loading, window, now)
                                    }
                                    Some(feed) => feed.with_candles(|bars| {
                                        row(
                                            watched,
                                            &polled,
                                            samples,
                                            Bars::Known(bars),
                                            window,
                                            now,
                                        )
                                    }),
                                    None => {
                                        row(watched, &polled, samples, Bars::Missing, window, now)
                                    }
                                }
                            })
                            .collect()
                    })
                });
                // Only what changed: a tick with nothing new sets nothing.
                if rows.with_untracked(|rows| *rows.0 != next) {
                    rows.set(Shared::new(next));
                }
            });
            spawn(async move {
                let mut ticks = 0_u64;
                loop {
                    timer(TICK).await;
                    if watched.with_untracked(Vec::is_empty) {
                        continue;
                    }
                    ticks = ticks.wrapping_add(1);
                    tick.try_set(ticks);
                }
            });
        });

        Self {
            _discovery: discovery,
            status,
            rows,
        }
    }
}

/// Keeps one statistics watch per open interest scope of the exchanges
/// whose markets are watched, and `polling` listing them, as the Funding
/// Rates follows its funding scopes: an exchange with no watched market is
/// not polled, a scope no longer needed is let go (the shared query keeps
/// its value for a while, so watching it again soon is instant), and a kept
/// scope keeps its watch and its data. An exchange that publishes no open
/// interest keeps its scopes for their prices
/// ([`stats_scopes`] leaves the field out of what they ask for). `offered`
/// says whether the capabilities offer open interest in any scope at all.
/// Runs under the session, so the watches live as long as it does.
fn follow_exchanges(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    exchanges: Memo<Vec<String>>,
    polling: Signal<Polling>,
    offered: Signal<Option<bool>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Vec<String>)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = exchanges.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same exchanges change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, exchanges)| {
                Rc::ptr_eq(document, &capabilities) && *exchanges == wanted
            });
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), wanted.clone()));
        untracked(|| {
            let scopes = stats_scopes(&capabilities, &PRODUCTS, &FIELDS);
            let any = Some(
                scopes
                    .iter()
                    .any(|scope| scope.fields.contains(&StatsFieldName::OpenInterest)),
            );
            let polled = scopes
                .into_iter()
                .filter(|scope| wanted.contains(&scope.exchange));
            // A kept scope keeps its watch unless its cadence changed (the
            // new watch is made before the old one goes, so the value stays
            // cached between them).
            watches.follow(
                polled.map(|scope| (scope.key.clone(), Rc::new(scope))),
                |(held, _), scope| {
                    let same = held.capability.poll_interval == scope.capability.poll_interval;
                    if same {
                        *held = scope.clone();
                    }
                    same
                },
                |scope| {
                    let watch =
                        session.run(|| ferris.queries().watch(ferris.market_stats_query(scope)));
                    (scope.clone(), watch)
                },
            );
            let feeds = watches.with(|held| {
                held.iter()
                    .map(|(_, (scope, watch))| Feed {
                        scope: scope.clone(),
                        state: watch.state(),
                    })
                    .collect()
            });
            batch(|| {
                if offered.get_untracked() != any {
                    offered.set(any);
                }
                polling.set(Polling {
                    exchanges: wanted,
                    feeds,
                });
            });
        });
    });
}
