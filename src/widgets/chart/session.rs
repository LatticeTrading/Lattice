//! The chart's session ([`ChartSession`]): the feed its settings chart
//! (candles, candles whose newest is made from trades in fast mode,
//! [`FastBars`], or ticks) and its plot, whose viewport and scene its view
//! shows (the widget's data, described in the parent module) in the style
//! its settings draw candles in ([`Style`], [`Redrawn`]), its
//! indicators over that feed's bars ([`Computed`]) with the panes of the
//! ones drawn under the bars (how tall each is, and with every scene what
//! each shows), and when its series'
//! slots are, which its drawings are placed by
//! ([`ChartSession::with_times`]).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{
    ChartSettings,
    compare::{self, Compare, Compared},
    fast::FastBars,
    indicators::{self, Computed, Outside, Over},
    key_levels::KeyLevels,
    settings::Interval,
    style::{Redrawn, Style},
};
use crate::{
    data::{
        SessionScope,
        ferris::{Candle, CandleFeed, Ferris, MarketSelection, Timeframe, TradeFeed},
    },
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
    pub fn building(self) -> bool {
        self == Self::Building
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
            Self::LastRun | Self::LastRunOnly | Self::LastRunUnavailable | Self::Building => "",
            Self::WaitingForTicks => "Waiting for live ticks...",
            Self::Unavailable => "Live data is unavailable for this market.",
        }
    }
}

/// A tick chart's points: every print of its market's shared trade feed,
/// each a bar of one price, in time order.
///
/// The trade feed keeps only its newest prints, so the ticks are taken in
/// as they arrive (in the feed's callback), whether or not the chart shows.
struct Ticks {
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
/// newest made from its trades (fast mode), or its ticks.
enum Source {
    Candles(CandleFeed, Timeframe),
    Fast(Rc<FastBars>, Timeframe),
    Ticks(Rc<Ticks>),
}

impl Source {
    /// A lease on `market`'s feed for `interval`, in fast mode if `fast`
    /// (a candle chart's); `on_change` hears each change of its bars or
    /// status.
    fn open(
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
            Self::Candles(..) | Self::Fast(..) => style.mode(),
            Self::Ticks(_) => Mode::Line,
        }
    }

    /// Its candle feed (its history, its status and its older pages); none
    /// for ticks.
    fn candles(&self) -> Option<&CandleFeed> {
        match self {
            Self::Candles(feed, _) => Some(feed),
            Self::Fast(fast, _) => Some(fast.candles()),
            Self::Ticks(_) => None,
        }
    }

    /// Its bars are the app's last run's: none of them is the market now.
    fn of_last_run(&self) -> bool {
        self.candles().is_some_and(CandleFeed::of_last_run)
    }

    /// Its bars, oldest first.
    fn with_bars<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        match self {
            Self::Fast(fast, _) if !self.of_last_run() => fast.with_bars(f),
            Self::Candles(feed, _) => feed.with_shown(f),
            Self::Fast(fast, _) => fast.candles().with_shown(f),
            Self::Ticks(ticks) => f(&ticks.bars.borrow()),
        }
    }

    /// How long one of its bars lasts, in seconds; none for ticks, which
    /// come when they come.
    fn step(&self) -> Option<f64> {
        match self {
            Self::Candles(_, timeframe) | Self::Fast(_, timeframe) => Some(timeframe.seconds()),
            Self::Ticks(_) => None,
        }
    }

    /// How many bars were ever added after its newest.
    fn appended(&self) -> u64 {
        match self {
            Self::Candles(feed, _) => feed.appended(),
            Self::Fast(fast, _) => fast.appended(),
            Self::Ticks(ticks) => ticks.appended.get(),
        }
    }

    /// What the plot says, with (`empty`) or without bars.
    fn status(&self, empty: bool) -> Status {
        let Some(feed) = self.candles() else {
            return match self {
                Self::Ticks(ticks) if empty && ticks.failed() => Status::Unavailable,
                _ if empty => Status::WaitingForTicks,
                _ => Status::Ready,
            };
        };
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
    pub(super) status: Signal<Status>,
    /// The market's last periods' levels, while the settings mark them.
    pub(super) key_levels: Rc<KeyLevels>,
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
        settings: Signal<ChartSettings>,
    ) -> Self {
        let plot = Plot::new(Mode::Candles, DEFAULT_CANDLES);
        let indicators = signal(Shared::new(Computed::default()));
        let status = signal(Status::LoadingHistory);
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
        // The feed follows the market and interval the settings chart, and
        // whether its newest candle is made from trades: fast mode is a
        // candle chart's, a tick chart being its market's trades already.
        let market = computed(move || settings.with(ChartSettings::market));
        let interval = computed(move || settings.with(ChartSettings::interval));
        let fast = computed(move || {
            settings.with(|settings| settings.fast() && settings.interval() != Interval::Tick)
        });
        {
            let (source, appended, plot) = (source.clone(), appended.clone(), plot.clone());
            let changed = changed.clone();
            // What was last charted, which the plot looks at.
            let charted: RefCell<Option<(MarketSelection, Interval)>> = RefCell::default();
            effect(move || {
                let (market, interval, fast) = (market.get(), interval.get(), fast.get());
                untracked(|| {
                    // Leased before the old one goes, so what they share
                    // (a market's candles or trades) keeps streaming.
                    let next = Source::open(&ferris, &market, interval, fast, changed.clone());
                    appended.set(next.appended());
                    let previous = source.borrow_mut().replace(next);
                    drop(previous);
                    // Fast mode charts the same bars: the plot stays where
                    // it looks when only it changed.
                    let charting = Some((market, interval));
                    if *charted.borrow() != charting {
                        plot.viewport.set(Viewport::showing(match interval {
                            Interval::Tick => DEFAULT_TICKS,
                            Interval::Candles(_) => DEFAULT_CANDLES,
                        }));
                        *charted.borrow_mut() = charting;
                    }
                });
                changed();
            });
        }

        // The indicators follow the settings' too.
        {
            let listed = computed(move || settings.with(|settings| settings.indicators().to_vec()));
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
            scope.while_visible(move || {
                let (source, appended) = (source.clone(), appended.clone());
                let (stale, redrawn) = (stale.clone(), redrawn.clone());
                let (key_levels, compare) = (key_levels.clone(), compare.clone());
                let drawn = plot.clone();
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
                                    pair: false,
                                    outside: &Outside::default(),
                                };
                                Shared::new(settings.with_untracked(|settings| {
                                    Computed::of(settings.indicators(), &over)
                                }))
                            });
                            let computed =
                                fresh.clone().unwrap_or_else(|| indicators.get_untracked());
                            // What the style draws instead of the bars, if it
                            // does (a tick chart has no style, and keeps none).
                            let redrawn = redrawn.of(source.candles().map(|_| style), bars);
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
                            let scene = if source.of_last_run() {
                                scene.without_newest()
                            } else {
                                scene
                            };
                            let scales = indicators::scales(&computed.0, &scene);
                            let frame = (held, plot.paned(scene, scales));
                            let wants = computed.0.wants();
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
                    if let Some(feed) = source.candles() {
                        // The slots it has no bars for, and some beyond
                        // them, or what its indicators need. Told at each
                        // frame: those it does not need any more are not
                        // asked for any further.
                        let slots = (next.right - next.left) * ROOM - next.left;
                        feed.want_older((slots.ceil().max(0.0) as usize).max(wants));
                    }
                    compare.want_since(source.with_bars(|bars| {
                        let room = (next.right - next.left) * ROOM;
                        compare::since(Timeline::new(bars, source.step()), next.left, room)
                    }));
                    let older = source.candles().is_some_and(CandleFeed::loading_older);
                    let newest = source.with_bars(|bars| bars.last().map(|bar| bar.time));
                    batch(|| {
                        plot.show(held, next);
                        if let Some(computed) = computed {
                            indicators.try_set(computed);
                        }
                        status.try_set(said);
                        loading_older.try_set(older);
                        key_levels.follow(newest);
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
