//! What the Market Data reads, worked out from what its session holds:
//!
//! - the price ([`live_of`]): the exchange's own stream where the app has
//!   one, else the close of the market's newest candle, else the last price
//!   of its statistics;
//! - the last 24 hours ([`day_of`]), from the market's hourly candles: what
//!   it traded at 24 hours ago (to the hour), and the highest and lowest it
//!   traded at since. Ferris's statistics carry none of the three;
//! - the price block ([`Quote`]): the price, how far it is from where it was
//!   24 hours ago, and where it sits between that low and high;
//! - the statistics ([`stats_of`]): 24h volume, and for derivatives the
//!   funding rate, open interest, mark and index price, each as its
//!   exchange's statistics have it ([`Stat`]).
//!
//! A figure there is none of reads [`NONE`] and says why in its hint: an
//! exchange that does not publish a statistic is never shown as zero.

use crate::{
    data::ferris::{
        Candle, MarketSelection, MarketType, Product, SettlementVolume, StatsFieldName, Venue,
        market_stats::{FieldState, Funding, StatsMarket, bulk_unsupported},
        universe::FeedSnap,
    },
    exchanges, format,
};

/// What a figure with nothing to show reads.
pub(super) const NONE: &str = "—";
/// An hourly candle's length, and the window's, in seconds.
const HOUR: f64 = 3_600.0;
const DAY: f64 = 24.0 * HOUR;

/// Which way a figure reads: what colors it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Up,
    Down,
}

impl Tone {
    /// The tone of a signed figure as it is written: one that rounds to
    /// zero has none.
    fn of(written: &str) -> Self {
        if written.starts_with('+') {
            Self::Up
        } else if written.starts_with('-') {
            Self::Down
        } else {
            Self::Plain
        }
    }
}

/// A number that can be a price: finite and above zero.
fn priced(value: f64) -> Option<f64> {
    (value.is_finite() && value > 0.0).then_some(value)
}

/// A price with its thousands grouped, in the decimals of its size.
pub(super) fn price_text(price: f64) -> String {
    format::grouped(price, format::price_places(price))
}

/// A difference between two prices, in the decimals of `price`'s size, a
/// rise saying so (`+756.2`).
fn signed(change: f64, price: f64) -> String {
    let figure = format::grouped(change, format::price_places(price));
    if change > 0.0
        && figure
            .bytes()
            .any(|digit| digit.is_ascii_digit() && digit != b'0')
    {
        format!("+{figure}")
    } else {
        figure
    }
}

/// An amount in a short form: four figures of it from a thousand up
/// (`1.250B`, `52.14K`), and as much as its size is worth reading below.
fn compact(amount: f64) -> String {
    if amount.abs() >= 1_000.0 {
        format::compact_usd(amount).replacen('$', "", 1)
    } else {
        format::quantity(amount)
    }
}

/// Where the price shown comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// The exchange's own stream ([`crate::data::Prices`]): the middle of
    /// its best bid and offer.
    Stream,
    /// The close of the market's newest candle, which Ferris streams.
    Candles,
    /// The last price of the exchange's statistics, which are polled.
    Statistics,
}

/// The price shown, and where it comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Live {
    pub price: f64,
    pub source: Source,
}

/// The price to show: what the exchange's own stream said last (`heard`),
/// else the newest candle's close (`bar`), else the statistics' last price
/// (`polled`); none of them when it is no price.
pub(super) fn live_of(heard: Option<f64>, bar: Option<f64>, polled: Option<f64>) -> Option<Live> {
    [
        (heard, Source::Stream),
        (bar, Source::Candles),
        (polled, Source::Statistics),
    ]
    .into_iter()
    .find_map(|(price, source)| {
        let price = price.and_then(priced)?;
        Some(Live { price, source })
    })
}

/// A market's last 24 hours, from its hourly candles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Day {
    /// What it traded at 24 hours ago, to the hour.
    pub open: f64,
    pub high: f64,
    pub low: f64,
    /// Whether the candles reach back the whole 24 hours. Short of that
    /// they are either still loading or all the market has traded.
    pub whole: bool,
}

/// The 24 hours before `now` (Unix seconds) in the hourly `bars` (oldest
/// first); `None` without a bar.
///
/// The window starts with the bar that holds the moment 24 hours ago, so it
/// is 24 to 25 hours long and its first price is that bar's open. An hour
/// nothing traded in has no bar: the price then stood at the close before
/// it, which is where a window that starts in one opens.
pub(super) fn day_of(bars: &[Candle], now: f64) -> Option<Day> {
    let start = now - DAY;
    let first = bars.partition_point(|bar| bar.time + HOUR <= start);
    let window = &bars[first..];
    let before = first.checked_sub(1).map(|at| bars[at].close);
    let (open, whole) = match (window.first(), before) {
        (Some(bar), _) if bar.time <= start => (bar.open, true),
        (_, Some(close)) => (close, true),
        (Some(bar), None) => (bar.open, false),
        (None, None) => return None,
    };
    let open = priced(open)?;
    let high = window.iter().map(|bar| bar.high).fold(open, f64::max);
    let low = window.iter().map(|bar| bar.low).fold(open, f64::min);
    Some(Day {
        open,
        high: priced(high)?,
        low: priced(low)?,
        whole,
    })
}

/// What the session holds of a market's hourly candles.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Held {
    /// The last 24 hours in them.
    pub day: Option<Day>,
    /// The newest one's close.
    pub last: Option<f64>,
    /// Their first history has not answered yet.
    pub loading: bool,
    /// It could not be fetched.
    pub history_failed: bool,
    /// The exchange does not stream them for this market.
    pub failed: bool,
}

/// Something the widget says in a strip above its figures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Notice {
    pub text: String,
    /// Whether it is something wrong, not something to wait for.
    pub warns: bool,
}

/// The price block as it reads.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Quote {
    /// `61,234.5`.
    pub price: String,
    /// Where the price comes from.
    pub price_hint: String,
    /// How far the price is from where it was 24 hours ago: `+1.25%`.
    pub change: String,
    /// The same in the quote asset: `+756.2`; empty while there is none.
    pub moved: String,
    pub tone: Tone,
    /// The lowest and the highest of the last 24 hours.
    pub low: String,
    pub high: String,
    /// How far up from the low to the high the price is, from 0 to 1.
    pub position: Option<f64>,
    /// What the 24 hours are, or why there are none.
    pub day_hint: String,
    pub notice: Option<Notice>,
}

impl Default for Quote {
    fn default() -> Self {
        Self {
            price: NONE.to_owned(),
            price_hint: String::new(),
            change: NONE.to_owned(),
            moved: String::new(),
            tone: Tone::Plain,
            low: NONE.to_owned(),
            high: NONE.to_owned(),
            position: None,
            day_hint: String::new(),
            notice: None,
        }
    }
}

impl Quote {
    /// `market`'s price block: `live` is its price, `held` what its candles
    /// hold, and `trouble` what is wrong with its statistics, if anything.
    pub fn of(
        market: &MarketSelection,
        live: Option<Live>,
        held: &Held,
        trouble: Option<&str>,
    ) -> Self {
        let exchange = exchanges::display_name(&market.exchange);
        // Candles that stop short of 24 hours are the whole of a market
        // listed since; while they load, or failed to, they are not.
        let day = held
            .day
            .filter(|day| day.whole || !(held.loading || held.history_failed));
        let mut quote = Self {
            price_hint: match live.map(|live| live.source) {
                Some(Source::Stream) => {
                    format!("The middle of {exchange}'s best bid and offer, live.")
                }
                Some(Source::Candles) => format!("The last price traded on {exchange}, live."),
                Some(Source::Statistics) => {
                    format!("The last price in {exchange}'s statistics, which are polled.")
                }
                None => format!("No price from {exchange} yet."),
            },
            day_hint: if held.loading {
                "Loading the last 24 hours…".to_owned()
            } else if held.history_failed {
                format!("{exchange}'s price history could not be loaded.")
            } else {
                format!("{exchange} has no price history for this market.")
            },
            ..Self::default()
        };
        if let Some(Live { price, .. }) = live {
            quote.price = price_text(price);
        }
        if let (Some(Live { price, .. }), Some(day)) = (live, day) {
            let (low, high) = (day.low.min(price), day.high.max(price));
            let change = price - day.open;
            quote.change = format::signed_percent(change / day.open);
            quote.moved = signed(change, price);
            quote.tone = Tone::of(&quote.change);
            quote.low = price_text(low);
            quote.high = price_text(high);
            let position = if high > low {
                (price - low) / (high - low)
            } else {
                0.5
            };
            quote.position = Some(position.clamp(0.0, 1.0));
            quote.day_hint = format!(
                "{:.0}% of the way from the low to the high of {}, by {exchange}'s hourly candles.",
                position.clamp(0.0, 1.0) * 100.0,
                if day.whole {
                    "the last 24 hours"
                } else {
                    "this market's first hours (it has traded for less than 24)"
                }
            );
        }
        quote.notice = if held.failed && live.is_none_or(|live| live.source == Source::Statistics) {
            Some(Notice {
                text: format!("{exchange} does not stream this market's price."),
                warns: true,
            })
        } else if held.history_failed {
            Some(Notice {
                text: format!(
                    "{exchange}'s price history could not be loaded: the 24h change, high and \
                     low are not shown."
                ),
                warns: true,
            })
        } else if let Some(trouble) = trouble {
            Some(Notice {
                text: trouble.to_owned(),
                warns: true,
            })
        } else if live.is_none() && held.loading {
            Some(Notice {
                text: "Loading market data…".to_owned(),
                warns: false,
            })
        } else {
            None
        };
        quote
    }
}

/// A statistic the widget shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Figure {
    Volume,
    Funding,
    OpenInterest,
    Mark,
    Index,
}

impl Figure {
    /// The statistics a market of `kind` has, in the order shown: its
    /// volume, and for a derivative what only a derivative has (funding is
    /// a perpetual's alone).
    pub fn of(kind: MarketType) -> &'static [Self] {
        match kind {
            MarketType::Spot => &[Self::Volume],
            MarketType::Perp => &[
                Self::Volume,
                Self::Funding,
                Self::OpenInterest,
                Self::Mark,
                Self::Index,
            ],
            MarketType::Future | MarketType::Option => {
                &[Self::Volume, Self::OpenInterest, Self::Mark, Self::Index]
            }
        }
    }

    /// What its test id ends with.
    pub fn id(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Funding => "funding",
            Self::OpenInterest => "open-interest",
            Self::Mark => "mark",
            Self::Index => "index",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Volume => "24h Volume",
            Self::Funding => "Funding",
            Self::OpenInterest => "Open Interest",
            Self::Mark => "Mark",
            Self::Index => "Index",
        }
    }

    /// The statistics field it reads.
    fn field(self) -> StatsFieldName {
        match self {
            Self::Volume => StatsFieldName::Volume24h,
            Self::Funding => StatsFieldName::Funding,
            Self::OpenInterest => StatsFieldName::OpenInterest,
            Self::Mark => StatsFieldName::MarkPrice,
            Self::Index => StatsFieldName::IndexPrice,
        }
    }
}

/// How a statistic stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    Fresh,
    /// Past its exchange's freshness window, or kept through a refresh
    /// that failed.
    Stale,
    /// There is none: not published, not sent, or not arrived yet.
    Absent,
}

/// A statistic as its cell reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stat {
    /// The figure, or [`NONE`].
    pub text: String,
    /// What the figure is in or for (`USDT`, `per 8h`); empty for nothing.
    pub note: String,
    pub standing: Standing,
    pub tone: Tone,
    /// What it is and where it comes from, or why there is none.
    pub hint: String,
}

impl Stat {
    /// No figure, and why.
    fn absent(why: impl Into<String>) -> Self {
        Self {
            text: NONE.to_owned(),
            note: String::new(),
            standing: Standing::Absent,
            tone: Tone::Plain,
            hint: why.into(),
        }
    }
}

/// What is known of what the exchanges publish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Discovery {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    Known,
}

/// A market's statistics as the widget shows them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stats {
    /// One per [`Figure::of`] its kind, in that order.
    pub figures: Vec<(Figure, Stat)>,
    /// The statistics' last price, which is the price shown while nothing
    /// streams one.
    pub last: Option<f64>,
    /// What is wrong with them, to be said above the figures.
    pub trouble: Option<String>,
}

impl Stats {
    /// `figure`'s cell.
    pub fn stat(&self, figure: Figure) -> Option<&Stat> {
        self.figures
            .iter()
            .find_map(|(kept, stat)| (*kept == figure).then_some(stat))
    }

    /// Every figure of `market`'s kind absent for the one reason `why`.
    fn none(market: &MarketSelection, why: &str, trouble: Option<String>) -> Self {
        Self {
            figures: Figure::of(market.kind)
                .iter()
                .map(|figure| (*figure, Stat::absent(why)))
                .collect(),
            last: None,
            trouble,
        }
    }
}

/// The settlement asset a selection names: its own member, or what follows
/// the colon of its request symbol (`BTC/USDT:USDT`, `BTC/USD:BTC-261225`).
fn settlement(market: &MarketSelection) -> Option<&str> {
    market.settle.as_deref().or_else(|| {
        let (_, settled) = market.request_symbol.split_once(':')?;
        settled.split('-').next().filter(|asset| !asset.is_empty())
    })
}

/// `market`'s statistics and the feed they came in.
///
/// A selection the catalog issued is found by its catalog id, which the
/// statistics share. One without (the default market, a selection saved by
/// an old build) is found by its product, base and quote, and its
/// settlement where both say one; a dated future is not looked for that
/// way, since nothing but its id tells its expiries apart.
fn statistics<'a>(
    snaps: &'a [FeedSnap],
    market: &MarketSelection,
) -> Option<(&'a FeedSnap, &'a StatsMarket)> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let listed = |stats: &StatsMarket| match market.market_id.as_deref() {
        Some(id) => stats.market_id == id,
        None => {
            matches!(market.kind, MarketType::Spot | MarketType::Perp)
                && stats.product == market.kind.product()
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
        .filter(|snap| same(&snap.scope.exchange, &market.exchange))
        .filter_map(|snap| {
            let markets = &snap.snapshot.as_ref()?.markets;
            let stats = markets.iter().rev().find(|stats| listed(stats))?;
            Some((snap, stats))
        })
        .next_back()
}

/// `market`'s statistics as of `now` (Unix milliseconds), from the feeds of
/// its exchange's scopes of its product (`snaps`) and what is known of what
/// the exchanges publish.
pub(super) fn stats_of(
    market: &MarketSelection,
    discovery: &Discovery,
    snaps: &[FeedSnap],
    now: f64,
) -> Stats {
    let exchange = exchanges::display_name(&market.exchange);
    match discovery {
        Discovery::Loading => {
            return Stats::none(market, &format!("Loading {exchange}'s statistics…"), None);
        }
        Discovery::Failed(why) => {
            let said = format!("Market statistics could not be loaded: {why}");
            return Stats::none(market, &said, Some(said.clone()));
        }
        Discovery::Known => {}
    }
    // A scope its exchange turned out not to have is no scope.
    let own: Vec<&FeedSnap> = snaps.iter().filter(|snap| !snap.absent()).collect();
    if own.is_empty() {
        let why = format!(
            "{exchange} publishes no statistics for its {} markets.",
            market.kind.as_str()
        );
        return Stats::none(market, &why, None);
    }
    let Some((snap, stats)) = statistics(snaps, market) else {
        let failed = own
            .iter()
            .filter(|snap| snap.snapshot.is_none())
            .find_map(|snap| snap.error.as_ref());
        let waiting = own
            .iter()
            .any(|snap| snap.snapshot.is_none() && snap.error.is_none());
        return match failed {
            _ if waiting => Stats::none(market, &format!("Loading {exchange}'s statistics…"), None),
            Some(error) => {
                let said = format!(
                    "{exchange}'s statistics could not be loaded: {}",
                    error.message
                );
                Stats::none(market, &said, Some(said.clone()))
            }
            None => Stats::none(
                market,
                &format!("{exchange}'s statistics do not list this market."),
                None,
            ),
        };
    };
    let last = stats
        .fields
        .last_price
        .as_ref()
        .filter(|field| {
            matches!(
                snap.effective(Some(field.meta()), now),
                FieldState::Available | FieldState::Stale
            )
        })
        .and_then(|field| field.value.as_ref())
        .and_then(|price| price.amount.as_str().trim().parse().ok())
        .and_then(priced);
    Stats {
        figures: Figure::of(market.kind)
            .iter()
            .map(|figure| (*figure, stat(*figure, snap, stats, exchange, now)))
            .collect(),
        last,
        trouble: None,
    }
}

/// `figure` of the market `stats` are of, which came in `snap`.
fn stat(figure: Figure, snap: &FeedSnap, stats: &StatsMarket, exchange: &str, now: f64) -> Stat {
    let field = figure.field();
    let label = field.label();
    if !snap.scope.fields.contains(&field) {
        return Stat::absent(if bulk_unsupported(&snap.scope.exchange, field) {
            format!("{exchange} does not publish {label} for all its markets at once.")
        } else {
            format!("{exchange} does not publish {label}.")
        });
    }
    let Some(meta) = stats.fields.meta(field) else {
        return Stat::absent(format!(
            "{exchange}'s statistics have no {label} for this market."
        ));
    };
    let state = snap.effective(Some(meta), now);
    if !matches!(state, FieldState::Available | FieldState::Stale) {
        let said = meta.reason.map(str::trim).filter(|why| !why.is_empty());
        return Stat::absent(match (said, state) {
            (Some(why), _) => format!("No {label} from {exchange}: {why}"),
            (None, FieldState::NotApplicable) => {
                format!("This market has no {label}.")
            }
            (None, FieldState::Unsupported) => format!("{exchange} does not publish {label}."),
            (None, _) => format!("{exchange} has no {label} for this market right now."),
        });
    }
    let read = match figure {
        Figure::Volume => volume(stats, exchange),
        Figure::Funding => stats
            .fields
            .funding
            .as_ref()
            .and_then(|field| field.value.as_ref())
            .and_then(funding),
        Figure::OpenInterest => open_interest(stats, exchange),
        Figure::Mark | Figure::Index => stats
            .fields
            .price(field)
            .and_then(|field| field.value.as_ref())
            .map(|price| {
                let amount = price.amount.as_str().trim();
                let text = amount
                    .parse()
                    .ok()
                    .and_then(priced)
                    .map_or_else(|| amount.to_owned(), price_text);
                let hint = match figure {
                    Figure::Mark => format!(
                        "What {exchange} values a position at, margins it by and liquidates it on."
                    ),
                    _ => format!("The price of the asset that {exchange} follows across markets."),
                };
                (text, String::new(), Tone::Plain, hint)
            }),
    };
    let Some((text, note, tone, hint)) = read else {
        return Stat::absent(format!(
            "{exchange}'s statistics name no {label} for this market."
        ));
    };
    let stale = state == FieldState::Stale;
    Stat {
        text,
        note,
        standing: if stale {
            Standing::Stale
        } else {
            Standing::Fresh
        },
        tone,
        hint: if stale {
            format!(
                "{hint} Not refreshed since {}.",
                format::iso_time(meta.received_timestamp)
            )
        } else {
            hint
        },
    }
}

/// A statistic's figure, what it is in, its tone and its hint.
type Read = (String, String, Tone, String);

/// Whether a derivative is settled in its base asset: its amounts are then
/// contracts, and what it reports in the quote slot is in what it settles.
fn inverse(stats: &StatsMarket) -> bool {
    stats.product != Product::Spot && stats.settle.as_deref() == Some(stats.base.as_str())
}

/// Whether the units of `stats`' amounts are known: a spot market's or an
/// option's are its assets, a derivative's follow from what it settles in.
fn known_units(stats: &StatsMarket) -> bool {
    matches!(stats.product, Product::Spot | Product::Option)
        || stats
            .settle
            .as_deref()
            .is_some_and(|settle| settle == stats.base || settle == stats.quote)
}

/// An amount no smaller than zero.
fn counted(amount: Option<f64>) -> Option<f64> {
    amount.filter(|amount| amount.is_finite() && *amount >= 0.0)
}

/// The 24h volume: in the quote asset where the exchange says it, else in
/// the base asset. Neither is converted into the other.
fn volume(stats: &StatsMarket, exchange: &str) -> Option<Read> {
    let volume = stats.fields.volume24h.as_ref()?.value.as_ref()?;
    let (inverse, known) = (inverse(stats), known_units(stats));
    // Some exchanges report what was settled where the quote volume goes.
    let settled = match Venue::of(&stats.exchange).settlement_volume {
        SettlementVolume::Never => false,
        SettlementVolume::Always => true,
        SettlementVolume::CoinMargined => inverse,
    };
    let quote_unit = if inverse || settled {
        stats.settle.as_deref()
    } else {
        Some(stats.quote.as_str())
    };
    let base_unit = if inverse {
        "contracts"
    } else {
        stats.base.as_str()
    };
    let unit = |unit: Option<&str>| unit.filter(|_| known).unwrap_or_default().to_owned();
    let (amount, unit) = match (counted(volume.quote_volume), counted(volume.base_volume)) {
        (Some(quote), _) => (quote, unit(quote_unit)),
        (None, Some(base)) => (base, unit(Some(base_unit))),
        (None, None) => return None,
    };
    let hint = if unit.is_empty() {
        format!("Traded in the last 24 hours, as {exchange} reports it; it does not say in what.")
    } else {
        format!("Traded in the last 24 hours, in {unit}, as {exchange} reports it.")
    };
    Some((compact(amount), unit, Tone::Plain, hint))
}

/// The funding rate for the period it is paid over, where the API restates
/// it for that period (an hour, eight, a day), else for the first of those
/// it restates.
fn funding(funding: &Funding) -> Option<Read> {
    const HOUR_MS: f64 = 3_600_000.0;
    let restated = funding.equivalents.as_ref()?;
    let periods = [
        (1.0, "1h", &restated.one_hour_percent),
        (8.0, "8h", &restated.eight_hour_percent),
        (24.0, "24h", &restated.one_day_percent),
    ];
    let paid = funding.payment_interval_ms.map(|ms| ms / HOUR_MS);
    let (_, period, percent) = periods
        .iter()
        .find(|(hours, _, percent)| paid == Some(*hours) && percent.is_some())
        .or_else(|| periods.iter().find(|(_, _, percent)| percent.is_some()))?;
    let percent = percent.as_ref()?;
    let rate = format::funding_rate(percent.as_str());
    let text = if rate.starts_with('-') || rate == "0" {
        format!("{rate}%")
    } else {
        format!("+{rate}%")
    };
    let mut hint = format!("What longs pay shorts per {period} while it is above zero");
    if let Some(hours) = paid.filter(|hours| hours.is_finite() && *hours > 0.0) {
        hint.push_str(&format!(", paid every {}h", format::quantity(hours)));
    }
    if let Some(year) = &restated.annualized_percent {
        hint.push_str(&format!(
            "; {}% a year",
            format::funding_rate(year.as_str())
        ));
    }
    hint.push('.');
    let tone = Tone::of(&text);
    Some((text, format!("per {period}"), tone, hint))
}

/// The open interest: its value in the quote asset where the exchange says
/// it, else its amount in the base asset (in contracts for a market
/// settled in its base, and for an option). Neither is converted into the
/// other.
fn open_interest(stats: &StatsMarket, exchange: &str) -> Option<Read> {
    let interest = stats.fields.open_interest.as_ref()?.value.as_ref()?;
    let known = known_units(stats);
    let contracts = inverse(stats) || stats.product == Product::Option;
    let unit = |unit: &str| if known { unit } else { "" }.to_owned();
    let (amount, unit) = match (
        counted(interest.open_interest_value),
        counted(interest.open_interest_amount),
    ) {
        (Some(value), _) => (value, unit(&stats.quote)),
        (None, Some(amount)) if contracts => (amount, unit("contracts")),
        (None, Some(amount)) => (amount, unit(&stats.base)),
        (None, None) => return None,
    };
    let hint = if unit.is_empty() {
        format!("Positions open now, as {exchange} reports them; it does not say in what.")
    } else {
        format!("Positions open now, in {unit}, as {exchange} reports them.")
    };
    Some((compact(amount), unit, Tone::Plain, hint))
}
