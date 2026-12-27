//! The chart's session ([`ChartSession`]): the feed its settings chart
//! (candles, candles whose newest is made from trades in fast mode,
//! [`FastBars`], or ticks, of one market or of two made into one:
//! [`super::pair`]) and its plot, whose viewport and scene its view
//! shows (the widget's data, described in the parent module) in the style
//! its settings draw candles in ([`Style`], [`Redrawn`]), its
//! indicators over that feed's bars ([`Computed`]) with the panes of the
//! ones drawn under the bars (how tall each is, and with every scene what
//! each shows), what those show beside the bars ([`Histories`]), and when
//! its series'
//! slots are, which its drawings are placed by
//! ([`ChartSession::with_times`]).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    ChartSettings,
    compare::{self, Compare, Compared},
    events::ChartEvents,
    fast::FastBars,
    histories::Histories,
    implied::Follows,
    indicators::{self, Computed, Outside, Over},
    key_levels::KeyLevels,
    oi_profile::{Traded, stretch},
    pair::{Legs, Quotes},
    settings::{Charted, Interval},
    style::{Redrawn, Style},
};
use crate::{
    data::{
        Markets, SessionScope,
        ferris::{Candle, CandleFeed, Ferris, MarketSelection, Timeframe, TradeFeed, Unit},
    },
    exchanges,
    widgets::common::{
        Shared,
        plot::{DEFAULT_CANDLES, DEFAULT_TICKS, Mode, Plot, Timeline, Viewport},
    },
};

/// The ticks a tick chart keeps (the old chart's bound).
const MAX_TICKS: usize = 25_000;
/// How far left of the plot's left edge the series should reach, as a share
/// of the slots across it: what is not there is asked for.
const ROOM: f64 = 0.5;
/// The share of the plot right of the newest bar that something drawn ahead
/// of the bars has when it is turned on.
const AHEAD: f64 = 0.2;

/// What the plot says about its data: in its middle while it has no bar,
/// above its bars otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Ready,
    LoadingHistory,
    NoHistory,
    HistoryUnavailable,
    RetryingHistory,
    LiveOnly,
    LiveMeanwhile,
    CatchingUp,
    Building,
    LastRun,
    LastRunOnly,
    LastRunUnavailable,
    WaitingForTicks,
    Unavailable,
    /// Made of live prices since it began: two markets' ticks and seconds.
    BuildingOfPrices,
    WaitingForPrices,
    PricesUnavailable,
    /// Two markets with candles and none at the same times.
    NothingInCommon,
    /// Two markets that are one.
    Same,
}

/// What a chart says about its data, and of which of its markets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Standing {
    pub status: Status,
    /// The market it is about, by its place among the two charted, where it is
    /// not both.
    pub leg: Option<usize>,
}

impl From<Status> for Standing {
    fn from(status: Status) -> Self {
        Self { status, leg: None }
    }
}

impl Standing {
    /// What the plot says ([`Status::text`]) of `charted`, behind the name of
    /// the market it is about.
    pub fn text(self, charted: &Charted) -> String {
        let said = self.status.text();
        let market = match (self.leg, &charted.second) {
            (Some(0), Some(_)) => &charted.first,
            (Some(_), Some((second, _))) => second,
            _ => return said.to_owned(),
        };
        if said.is_empty() {
            return String::new();
        }
        let exchange = exchanges::display_name(&market.exchange);
        format!("{} {exchange}: {said}", market.symbol)
    }
}

impl Status {
    /// What the chart says over its bars while none of them is the market
    /// now; nothing otherwise.
    pub fn not_live(self) -> Option<&'static str> {
        match self {
            Self::LastRun => Some("NOT LIVE · candles from last time, loading new ones..."),
            Self::LastRunOnly => {
                Some("NOT LIVE · candles from last time, trying to load new ones...")
            }
            Self::LastRunUnavailable => {
                Some("NOT LIVE · candles from last time, this market is unavailable")
            }
            _ => None,
        }
    }

    /// Its bars are made of the trades since it began: it says so for as long
    /// as it shows them, for there is no history to come.
    pub fn building(self) -> Option<&'static str> {
        match self {
            Self::Building => Some("Building from live trades"),
            Self::BuildingOfPrices => Some("Building from live prices"),
            _ => None,
        }
    }

    /// How much of the bars it leaves out: of two markets', the higher one is
    /// what the chart says.
    pub fn severity(self) -> u8 {
        match self {
            Self::Ready | Self::Building | Self::BuildingOfPrices => 0,
            Self::CatchingUp => 1,
            Self::LiveOnly => 2,
            Self::LiveMeanwhile => 3,
            Self::LastRun => 4,
            Self::LastRunOnly => 5,
            Self::LastRunUnavailable => 6,
            Self::LoadingHistory | Self::WaitingForTicks | Self::WaitingForPrices => 7,
            Self::NoHistory => 8,
            Self::RetryingHistory => 9,
            Self::HistoryUnavailable => 10,
            Self::NothingInCommon | Self::Unavailable | Self::PricesUnavailable | Self::Same => 11,
        }
    }

    /// What it says (the old chart's messages), nothing while all is well.
    pub fn text(self) -> &'static str {
        match self {
            Self::Ready => "",
            Self::LoadingHistory => "Loading historical candles...",
            Self::NoHistory => "No historical candles available; waiting for live data...",
            Self::HistoryUnavailable => "Historical fetch unavailable; waiting for candles...",
            Self::RetryingHistory => "Historical candles did not load; trying again...",
            Self::LiveOnly => "Showing live candles; historical candles unavailable",
            Self::LiveMeanwhile => "Showing live candles; trying for historical candles again...",
            Self::CatchingUp => "Loading the candles missed while disconnected...",
            // The view says these in a place of their own ([`Self::not_live`],
            // [`Self::building`]).
            Self::LastRun
            | Self::LastRunOnly
            | Self::LastRunUnavailable
            | Self::Building
            | Self::BuildingOfPrices => "",
            Self::WaitingForTicks => "Waiting for live ticks...",
            Self::Unavailable => "Live data is unavailable for this market.",
            Self::WaitingForPrices => "Waiting for both live prices...",
            Self::PricesUnavailable => "Live prices are unavailable for one of these markets.",
            Self::NothingInCommon => "The two markets have no candles at the same times yet.",
            Self::Same => "Both sides are the same market",
        }
    }
}

/// A tick chart's points: every print of its market's shared trade feed,
/// each a bar of one price, in time order.
///
/// The trade feed keeps only its newest prints, so the ticks are taken in
/// as they arrive (in the feed's callback), whether or not the chart shows.
pub(super) struct Ticks {
    feed: RefCell<Option<TradeFeed>>,
    bars: RefCell<Vec<Candle>>,
    /// The newest print taken in, by the feed's arrival number.
    taken: Cell<Option<u64>>,
    /// How many ticks were added after the newest one so far.
    appended: Cell<u64>,
}

impl Ticks {
    /// The ticks of `market`, from the prints its feed already has;
    /// `on_change` hears each change after its prints are taken in.
    fn open(ferris: &Ferris, market: &MarketSelection, on_change: Rc<dyn Fn()>) -> Rc<Self> {
        let ticks = Rc::new(Self {
            feed: RefCell::new(None),
            bars: RefCell::new(Vec::new()),
            taken: Cell::new(None),
            appended: Cell::new(0),
        });
        let weak = Rc::downgrade(&ticks);
        let feed = ferris.trades(market, move || {
            if let Some(ticks) = weak.upgrade() {
                ticks.take();
            }
            on_change();
        });
        *ticks.feed.borrow_mut() = Some(feed);
        ticks.take();
        ticks
    }

    /// Takes in the prints that arrived since the last call.
    fn take(&self) {
        let feed = self.feed.borrow();
        let Some(feed) = feed.as_ref() else {
            return;
        };
        let taken = self.taken.get();
        feed.with_rows(|rows| {
            let fresh: Vec<_> = rows
                .iter()
                .filter(|row| taken.is_none_or(|taken| row.sequence > taken))
                .collect();
            let Some(newest) = fresh.iter().map(|row| row.sequence).max() else {
                return;
            };
            self.taken.set(Some(newest));
            // The feed keeps its prints in time order, so these are too.
            let mut bars = self.bars.borrow_mut();
            // What a cut left out comes late, among the ticks kept.
            let oldest = bars.first().map(|kept| kept.time);
            for row in fresh {
                // A forced print may have no price: it is no tick.
                let Some(price) = row
                    .trade
                    .price
                    .filter(|price| price.is_finite() && *price > 0.0)
                else {
                    continue;
                };
                let time = row.trade.timestamp / 1_000.0;
                let at = bars.partition_point(|kept| kept.time <= time);
                if at == bars.len() || oldest.is_some_and(|oldest| time > oldest) {
                    self.appended.set(self.appended.get() + 1);
                }
                bars.insert(
                    at,
                    Candle {
                        time,
                        open: price,
                        high: price,
                        low: price,
                        close: price,
                        volume: Some(row.trade.amount),
                    },
                );
            }
            let extra = bars.len().saturating_sub(MAX_TICKS);
            bars.drain(..extra);
        });
    }

    fn failed(&self) -> bool {
        self.feed.borrow().as_ref().is_some_and(TradeFeed::failed)
    }
}

/// What a chart charts: a market's candles at a timeframe, those with the
/// newest made from its trades (fast mode), or its ticks; or two markets made
/// into one series, of their candles or their live prices.
pub(super) enum Source {
    Candles(CandleFeed, Timeframe),
    Fast(Rc<FastBars>, Timeframe),
    Ticks(Rc<Ticks>),
    Pair(Rc<Legs>, Timeframe),
    Quotes(Rc<Quotes>),
    /// Two markets that are one: there is nothing to make of them.
    Same,
}

impl Source {
    /// Leases on the feeds of what is `charted` at `interval`, in fast mode if
    /// `fast` (a candle chart's); `on_change` hears each change of its bars or
    /// status.
    pub fn open(
        ferris: &Ferris,
        charted: &Charted,
        interval: Interval,
        fast: bool,
        on_change: Rc<dyn Fn()>,
    ) -> Self {
        let Some((second, how)) = &charted.second else {
            return Self::single(ferris, &charted.first, interval, fast, on_change);
        };
        let (markets, how) = ([&charted.first, second], *how);
        if charted.first.identity() == second.identity() {
            return Self::Same;
        }
        match interval {
            Interval::Candles(timeframe) if timeframe.unit() != Unit::Second => Self::Pair(
                Legs::open(ferris, markets, how, timeframe, fast, on_change),
                timeframe,
            ),
            Interval::Candles(timeframe) => Self::Quotes(Quotes::open(
                ferris,
                markets,
                how,
                Some(timeframe),
                on_change,
            )),
            Interval::Tick => Self::Quotes(Quotes::open(ferris, markets, how, None, on_change)),
        }
    }

    /// A lease on `market`'s feed for `interval`, as [`Self::open`] says.
    pub fn single(
        ferris: &Ferris,
        market: &MarketSelection,
        interval: Interval,
        fast: bool,
        on_change: Rc<dyn Fn()>,
    ) -> Self {
        match interval {
            Interval::Tick => Self::Ticks(Ticks::open(ferris, market, on_change)),
            Interval::Candles(timeframe) if fast => Self::Fast(
                FastBars::open(ferris, market, timeframe, on_change),
                timeframe,
            ),
            Interval::Candles(timeframe) => Self::Candles(
                ferris.candles(market, timeframe, move || on_change()),
                timeframe,
            ),
        }
    }

    /// How the plot draws it: candles in `style`, ticks as a line.
    fn mode(&self, style: Style) -> Mode {
        match self {
            Self::Ticks(_) => Mode::Line,
            Self::Quotes(quotes) if quotes.timeframe().is_none() => Mode::Line,
            _ => style.mode(),
        }
    }

    /// One market's candle feed (its history, its status and its older
    /// pages); none for ticks, and for two markets ([`Self::any`]).
    pub fn candles(&self) -> Option<&CandleFeed> {
        match self {
            Self::Candles(feed, _) => Some(feed),
            Self::Fast(fast, _) => Some(fast.candles()),
            _ => None,
        }
    }

    /// Whether `is` holds of the candles of its market, or of either of two.
    fn any(&self, is: fn(&CandleFeed) -> bool) -> bool {
        match self {
            Self::Pair(pair, _) => pair.legs().iter().any(|leg| leg.any(is)),
            one => one.candles().is_some_and(is),
        }
    }

    /// Its bars are the app's last run's: none of them is the market now.
    pub fn of_last_run(&self) -> bool {
        self.any(CandleFeed::of_last_run)
    }

    /// Waiting for a first history.
    pub fn loading(&self) -> bool {
        self.any(CandleFeed::loading)
    }

    /// A history it needs is not to be had, or could not be fetched yet.
    pub fn lacks_history(&self) -> bool {
        self.any(|feed| feed.failed() || feed.history_denied() || feed.history_failed())
    }

    /// Wants `slots` more bars before its oldest, instead of what it wanted
    /// before ([`CandleFeed::want_older`]).
    fn want_older(&self, slots: usize) {
        match self {
            Self::Pair(pair, _) => pair.want_older(slots),
            one => {
                if let Some(feed) = one.candles() {
                    feed.want_older(slots);
                }
            }
        }
    }

    /// Its bars, oldest first.
    pub fn with_bars<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        match self {
            Self::Fast(fast, _) if !self.of_last_run() => fast.with_bars(f),
            Self::Candles(feed, _) => feed.with_shown(f),
            Self::Fast(fast, _) => fast.candles().with_shown(f),
            Self::Ticks(ticks) => f(&ticks.bars.borrow()),
            Self::Pair(pair, _) => pair.with_bars(f),
            Self::Quotes(quotes) => quotes.with_bars(f),
            Self::Same => f(&[]),
        }
    }

    /// How long one of its bars lasts, in seconds; none for ticks, which
    /// come when they come.
    fn step(&self) -> Option<f64> {
        match self {
            Self::Candles(_, timeframe) | Self::Fast(_, timeframe) | Self::Pair(_, timeframe) => {
                Some(timeframe.seconds())
            }
            Self::Quotes(quotes) => quotes.timeframe().map(Timeframe::seconds),
            Self::Ticks(_) | Self::Same => None,
        }
    }

    /// How many bars were ever added after its newest.
    fn appended(&self) -> u64 {
        match self {
            Self::Candles(feed, _) => feed.appended(),
            Self::Fast(fast, _) => fast.appended(),
            Self::Ticks(ticks) => ticks.appended.get(),
            Self::Pair(pair, _) => pair.appended(),
            Self::Quotes(quotes) => quotes.appended(),
            Self::Same => 0,
        }
    }

    /// What the plot says, with (`empty`) or without bars.
    pub fn status(&self, empty: bool) -> Standing {
        let feed = match self {
            Self::Candles(feed, _) => feed,
            Self::Fast(fast, _) => fast.candles(),
            Self::Pair(pair, _) => return pair.status(empty),
            Self::Same => return Status::Same.into(),
            Self::Ticks(ticks) => {
                return match empty {
                    true if ticks.failed() => Status::Unavailable,
                    true => Status::WaitingForTicks,
                    false => Status::Ready,
                }
                .into();
            }
            Self::Quotes(quotes) => {
                return match empty {
                    true if quotes.failed() => Status::PricesUnavailable,
                    true => Status::WaitingForPrices,
                    false if quotes.timeframe().is_some() => Status::BuildingOfPrices,
                    false => Status::Ready,
                }
                .into();
            }
        };
        candles_status(feed, empty).into()
    }
}

/// What `feed` says, with (`empty`) or without bars.
fn candles_status(feed: &CandleFeed, empty: bool) -> Status {
    if feed.of_trades() {
        return match empty {
            true if feed.failed() => Status::Unavailable,
            true => Status::WaitingForTicks,
            false => Status::Building,
        };
    }
    if !empty {
        // Its stream refused and its history failed, as for an exchange
        // Ferris no longer serves.
        return if feed.of_last_run() && feed.history_failed() && feed.failed() {
            Status::LastRunUnavailable
        } else if feed.of_last_run() && feed.history_failed() {
            Status::LastRunOnly
        } else if feed.of_last_run() {
            Status::LastRun
        } else if feed.history_denied() {
            Status::LiveOnly
        } else if feed.history_failed() {
            Status::LiveMeanwhile
        } else if feed.catching_up() {
            Status::CatchingUp
        } else {
            Status::Ready
        };
    }
    if feed.loading() {
        Status::LoadingHistory
    } else if feed.failed() {
        Status::Unavailable
    } else if feed.history_denied() {
        Status::HistoryUnavailable
    } else if feed.history_failed() {
        Status::RetryingHistory
    } else {
        Status::NoHistory
    }
}
/// A chart's session state: its plot, its indicators over its bars, what
/// its view says about its data, and the feed it charts (which the
/// effects `new` starts keep on its settings).
pub(crate) struct ChartSession {
    /// Its plot. Where it looks starts over when the market or the interval
    /// changes.
    pub(super) plot: Rc<Plot>,
    /// Its settings' indicators over the bars its plot's scene shows: made
    /// with the scene, when a bar or an indicator changed since.
    pub(super) indicators: Signal<Shared<Computed>>,
    pub(super) status: Signal<Standing>,
    /// The market's last periods' levels, while the settings mark them.
    pub(super) key_levels: Rc<KeyLevels>,
    /// The events the settings mark.
    pub(super) events: Rc<ChartEvents>,
    /// The market compared to the chart's, while the settings name one.
    pub(super) compare: Rc<Compare>,
    /// Older candles are on their way.
    pub(super) loading_older: Signal<bool>,
    /// What it charts; nothing before its first lease.
    source: Rc<RefCell<Option<Source>>>,
}

impl ChartSession {
    /// A chart following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<ChartSettings>,
    ) -> Self {
        let plot = Plot::new(Mode::Candles, DEFAULT_CANDLES);
        let indicators = signal(Shared::new(Computed::default()));
        let status = signal(Standing::from(Status::LoadingHistory));
        let loading_older = signal(false);

        let source: Rc<RefCell<Option<Source>>> = Rc::default();
        // The source's `appended` when the scene was last made.
        let appended = Rc::new(Cell::new(0_u64));
        // A bar or an indicator changed since the indicators were computed.
        let stale = Rc::new(Cell::new(true));
        // The bars as the style draws them, where that is not as they are.
        let redrawn = Rc::new(Redrawn::default());
        // What a change of either does: the indicators and the redrawn
        // bars are stale, and the plot is marked.
        let compare = Compare::new(ferris.clone(), settings, plot.marker());
        let changed: Rc<dyn Fn()> = {
            let (stale, mark) = (stale.clone(), plot.marker());
            let (redrawn, compare) = (redrawn.clone(), compare.clone());
            Rc::new(move || {
                stale.set(true);
                compare.mark();
                redrawn.mark();
                mark();
            })
        };

        let key_levels = KeyLevels::new(ferris.clone(), settings, plot.marker());
        let events = ChartEvents::new(scope, ferris.clone(), markets, settings);
        // The feed follows the market and interval the settings chart, and
        // whether its newest candle is made from trades: fast mode is a
        // candle chart's, a tick chart being its market's trades already.
        let charted = computed(move || settings.with(ChartSettings::charted));
        let interval = computed(move || settings.with(ChartSettings::interval));
        let fast =
            computed(move || settings.with(|settings| settings.fast() && settings.takes_fast()));
        // Nothing one market says of itself is a pair's: none of it is asked for.
        let listed = computed(move || settings.with(|settings| settings.indicators().to_vec()));
        let market = computed(move || settings.with(ChartSettings::market));
        let asking = computed(move || {
            if charted.with(|charted| charted.second.is_some()) {
                Vec::new()
            } else {
                listed.get()
            }
        });
        let histories =
            Histories::follow(&ferris, markets, market, interval, asking, changed.clone());
        let options = Follows::new(scope, ferris.clone(), settings, changed.clone());
        let traded = Traded::new(scope, ferris.clone(), markets, settings, changed.clone());
        // Whether something is drawn ahead of the bars.
        let ahead = computed(move || {
            settings.with(|settings| {
                let mut shown = settings.indicators().iter().filter(|one| !one.hidden());
                shown.any(|one| one.options_source().is_some())
                    && settings.charted().second.is_none()
                    && settings.interval() != Interval::Tick
            })
        });
        {
            let (source, appended, plot) = (source.clone(), appended.clone(), plot.clone());
            let changed = changed.clone();
            // What was last charted, which the plot looks at.
            let looks_at: RefCell<Option<(Charted, Interval)>> = RefCell::default();
            effect(move || {
                let (charted, interval, fast) = (charted.get(), interval.get(), fast.get());
                untracked(|| {
                    // Leased before the old one goes, so what they share
                    // (a market's candles or trades) keeps streaming.
                    let next = Source::open(&ferris, &charted, interval, fast, changed.clone());
                    appended.set(next.appended());
                    let previous = source.borrow_mut().replace(next);
                    drop(previous);
                    // Fast mode charts the same bars: the plot stays where
                    // it looks when only it changed.
                    let charting = Some((charted, interval));
                    if *looks_at.borrow() != charting {
                        let showing = Viewport::showing(match interval {
                            Interval::Tick => DEFAULT_TICKS,
                            Interval::Candles(_) => DEFAULT_CANDLES,
                        });
                        plot.viewport.set(if ahead.get() {
                            showing.ahead(AHEAD)
                        } else {
                            showing
                        });
                        *looks_at.borrow_mut() = charting;
                    }
                });
                changed();
            });
        }

        // It has room as soon as it is turned on; the plot is where the user
        // moves it from then on.
        {
            let plot = plot.clone();
            effect(move || {
                if ahead.get() {
                    untracked(|| plot.viewport.set(plot.viewport.get().ahead(AHEAD)));
                    plot.mark();
                }
            });
        }

        // The indicators follow the settings' too.
        {
            let plot = plot.clone();
            effect(move || {
                // A pane each of them that is drawn below.
                let shares = listed.with(|listed| indicators::shares(listed));
                changed();
                untracked(|| plot.set_panes(&shares));
            });
        }

        // The style is drawn at the next frame: the bars and the indicators
        // are as they were.
        {
            let style = computed(move || settings.with(ChartSettings::style));
            let mark = plot.marker();
            effect(move || {
                style.get();
                mark();
            });
        }

        {
            let (plot, source) = (plot.clone(), source.clone());
            let (key_levels, compare) = (key_levels.clone(), compare.clone());
            let events = events.clone();
            scope.while_visible(move || {
                let (source, appended) = (source.clone(), appended.clone());
                let (stale, redrawn) = (stale.clone(), redrawn.clone());
                let (key_levels, compare) = (key_levels.clone(), compare.clone());
                let events = events.clone();
                let drawn = plot.clone();
                let (histories, options) = (histories.clone(), options.clone());
                let traded = traded.clone();
                histories.show(true);
                cleanup({
                    let histories = histories.clone();
                    move || histories.show(false)
                });
                plot.drive(move || {
                    let plot = &drawn;
                    let source = source.borrow();
                    let Some(source) = source.as_ref() else {
                        return;
                    };
                    let now = source.appended();
                    let added = now.saturating_sub(appended.replace(now));
                    let style = settings.with_untracked(ChartSettings::style);
                    let mode = source.mode(style);
                    let figures = settings.with_untracked(|settings| {
                        let second = settings.charted().second;
                        second.map(|(_, how)| how.figures())
                    });
                    let ((held, next), computed, wants, said, compared) =
                        source.with_bars(|bars| {
                            // Computed again only over other bars or for other
                            // indicators: a pan or a zoom draws the same ones.
                            let fresh = stale.replace(false).then(|| {
                                let step = source.step();
                                let over = Over {
                                    bars,
                                    step,
                                    ticks: step.is_none(),
                                    pair: figures.is_some(),
                                    outside: &Outside {
                                        implied: options.implied(),
                                        interest: traded.interest(),
                                        now: (!source.of_last_run()).then(|| unix_ms() / 1_000.0),
                                        ..histories.outside()
                                    },
                                };
                                Shared::new(settings.with_untracked(|settings| {
                                    Computed::of(settings.indicators(), &over)
                                }))
                            });
                            let computed =
                                fresh.clone().unwrap_or_else(|| indicators.get_untracked());
                            // What the style draws instead of the bars, if it
                            // does (a tick chart has no style, and keeps none).
                            let redrawn = redrawn.of(source.step().map(|_| style), bars);
                            // The fitted prices make room for their lines, and
                            // for those displaced ahead in the empty slots the
                            // plot shows right of the newest bar; and for the
                            // market compared, which starts where the plot does.
                            let closes = compare.closes(bars);
                            let bucket = plot.bucket(mode);
                            let mut compared = None;
                            let frame = plot.frame_with(
                                bars,
                                redrawn.as_deref(),
                                added,
                                mode,
                                |from, to, shown| {
                                    compared = closes.map(|closes| {
                                        Compared::over(closes, bars, bucket, from, to)
                                    });
                                    let line = compared
                                        .as_ref()
                                        .and_then(|compared| compared.reach(from, to));
                                    let lines = computed.0.room(bars.len(), from, to, shown);
                                    line.into_iter().chain(lines).reduce(|(low, high), more| {
                                        (low.min(more.0), high.max(more.1))
                                    })
                                },
                            );
                            // Each pane shows what fits its indicator there.
                            let (held, scene) = frame;
                            let scene = match figures {
                                Some(figures) => scene.with_figures(figures),
                                None => scene,
                            };
                            let scene = if source.of_last_run() {
                                scene.without_newest()
                            } else {
                                scene
                            };
                            let scales = indicators::scales(&computed.0, &scene);
                            let frame = (held, plot.paned(scene, scales));
                            let wants = computed.0.wants();
                            let room = (frame.1.right - frame.1.left) * ROOM;
                            histories.reach(bars, frame.1.left - room);
                            (
                                frame,
                                fresh,
                                wants,
                                source.status(bars.is_empty()),
                                compared,
                            )
                        });
                    // A chart without indicators stays without, untold.
                    let computed = computed.filter(|computed| {
                        let had = indicators.with_untracked(|shown| !shown.0.is_empty());
                        had || !computed.0.is_empty()
                    });
                    // The slots it has no bars for, and some beyond them, or
                    // what its indicators need. Told at each frame: those it
                    // does not need any more are not asked for any further.
                    let slots = (next.right - next.left) * ROOM - next.left;
                    source.want_older((slots.ceil().max(0.0) as usize).max(wants));
                    compare.want_since(source.with_bars(|bars| {
                        let room = (next.right - next.left) * ROOM;
                        compare::since(Timeline::new(bars, source.step()), next.left, room)
                    }));
                    let older = source.any(CandleFeed::loading_older);
                    let (newest, view, stretch) = source.with_bars(|bars| {
                        let times = Timeline::new(bars, source.step());
                        let view = times.time_at(next.left).zip(times.time_at(next.right));
                        let stretch = stretch(bars, next.left, next.right);
                        (bars.last().map(|bar| bar.time), view, stretch)
                    });
                    batch(|| {
                        plot.show(held, next);
                        if let Some(computed) = computed {
                            indicators.try_set(computed);
                        }
                        status.try_set(said);
                        loading_older.try_set(older);
                        key_levels.follow(newest);
                        events.look(view);
                        traded.look(stretch);
                        compare.show(compared);
                    });
                });
            });
        }

        Self {
            plot,
            indicators,
            status,
            key_levels,
            events,
            compare,
            loading_older,
            source,
        }
    }

    /// Calls `f` with when the slots of the series it charts are (what
    /// places its drawings); nothing before its first lease. `f` only
    /// reads: the series is borrowed while it runs.
    pub(super) fn with_times<R>(&self, f: impl FnOnce(Timeline<'_>) -> R) -> Option<R> {
        let source = self.source.borrow();
        let source = source.as_ref()?;
        Some(source.with_bars(|bars| f(Timeline::new(bars, source.step()))))
    }
}
