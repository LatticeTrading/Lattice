//! The Account Performance's session ([`AccountPerformanceSession`]): the
//! histories of the accounts its settings name, as one
//! ([`Performance::combined`]), the series it plots of it, BTC's candles
//! while that is its return against BTC's ([`Bitcoin`]), and its plot
//! (the widget's data, described in the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{
    returns::{Against, Returned, candles_of, is_valued, prices_at},
    settings::{AccountPerformanceSettings, Metric},
};
use crate::{
    data::{
        Keyed, Portfolio, SessionScope, Shared,
        ferris::{Candle, CandleFeed, Ferris, MarketSelection, Timeframe},
        portfolio::{Performance, Period, Scope, Window},
    },
    format,
    widgets::common::{
        accounts::{AccountSettings, NONE, Reports, Standing, Tone, follow_all, shown},
        correlation::{Comovement, figure},
        plot::{self, Mode, Room, Series, SeriesPlot, Style, extent},
    },
};

/// What the plot says in its middle while it has no point.
pub(super) const LOADING: &str = "Loading account history...";
pub(super) const UNAVAILABLE: &str = "Account history is unavailable.";
pub(super) const EMPTY: &str = "No history for this period.";
/// The same of a return, where there is a history but none of a return.
pub(super) const UNVALUED: &str =
    "A return needs the account's value, which its exchange does not publish.";
pub(super) const UNFUNDED: &str = "Under $100 in the account for this whole period.";

/// What `metric` plots of `window`: a bar of one value a sample, oldest
/// first, a second apart at least (two samples of one second are the
/// later one).
pub(super) fn bars_of(window: &Window, metric: Metric) -> Rc<Vec<Candle>> {
    let points = match metric {
        Metric::Value => &window.value,
        Metric::Pnl => &window.pnl,
        Metric::Return => return Returned::of(window).bars,
    };
    Rc::new(plot::bars_of(
        points.iter().map(|point| (point.time_ms, point.value)),
    ))
}

/// What `metric`'s line of `window` is green above and red below: no
/// profit for its profit and loss and its return, and for its value what it
/// was worth as the window began (a value is never below nothing).
pub(super) fn baseline_of(window: Option<&Window>, metric: Metric) -> f64 {
    match metric {
        Metric::Pnl | Metric::Return => 0.0,
        Metric::Value => window
            .and_then(|window| window.value.first())
            .map_or(0.0, |first| first.value),
    }
}

/// What the widget says of the window plotted, beside its controls.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Readout {
    /// What the account made over the window (`+$2,450.00`): its profit
    /// and loss at the window's end less that at its start.
    pub pnl: String,
    /// What colors [`Self::pnl`]; `None` with nothing to say.
    pub tone: Option<Tone>,
    /// What it traded in the window.
    pub volume: String,
    /// What it says instead of a return plotted against BTC's.
    pub compared: Option<Compared>,
}

impl Readout {
    /// The readout of `window`; dashes without one, or with no sample.
    pub fn of(window: Option<&Window>) -> Self {
        let made = window.and_then(|window| {
            let (first, last) = (window.pnl.first()?, window.pnl.last()?);
            Some(last.value - first.value)
        });
        Self {
            pnl: shown(made, format::signed_usd),
            tone: made.map(Tone::of),
            volume: window
                .and_then(|window| window.volume)
                .map_or_else(|| NONE.to_owned(), format::usd),
            compared: None,
        }
    }
}

/// What the widget says of a return plotted against BTC's, and BTC's line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Compared {
    /// The account's return over the window (`+4.20%`), and what colors it.
    pub made: String,
    pub tone: Option<Tone>,
    /// BTC's over the same.
    pub btc: String,
    /// Each a figure, or a dash and why there is none.
    pub beta: String,
    pub correlation: String,
    /// BTC's return at each bar plotted; nothing while it is not known.
    pub line: Rc<Vec<Option<f64>>>,
}

impl Compared {
    /// What is said of `returned` (none before there is a history) with BTC
    /// as `btc` stands.
    pub fn of(returned: Option<&Returned>, btc: &Btc) -> Self {
        let made = returned.and_then(Returned::total);
        let against = returned.and_then(|returned| match btc {
            Btc::At(prices) => Against::of(returned, prices),
            Btc::Waiting | Btc::Missing => None,
        });
        let of = |read: fn(&Against) -> Comovement| {
            against
                .as_ref()
                .map_or_else(|| NONE.to_owned(), |against| comovement(read(against)))
        };
        Self {
            made: shown(made, format::signed_percent),
            tone: made.map(|made| Tone::of(made * 100.0)),
            btc: match btc {
                Btc::Missing => format!("{NONE} No candles for this period"),
                Btc::Waiting | Btc::At(_) => shown(
                    against.as_ref().and_then(Against::total),
                    format::signed_percent,
                ),
            },
            beta: of(|against| against.beta),
            correlation: of(|against| against.correlation),
            line: against.map(|against| against.line).unwrap_or_default(),
        }
    }
}

/// A beta or a correlation as the widget says it: the figure, or a dash and
/// why there is none.
fn comovement(of: Comovement) -> String {
    match of {
        Comovement::Value { value, .. } => figure(value),
        Comovement::TooFew { samples } => format!("{NONE} Too few samples ({samples})"),
        Comovement::Flat { samples } => format!("{NONE} No change in {samples} samples"),
    }
}

/// What BTC cost at the samples plotted.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Btc {
    /// Its candles are on their way.
    Waiting,
    /// There are none for the time plotted.
    Missing,
    /// Its price at each sample, where there is one.
    At(Vec<Option<f64>>),
}

/// The candles of the app's default BTC market, which an account's return is
/// held against: a lease on them only while one is plotted.
struct Bitcoin {
    ferris: Ferris,
    feed: Keyed<Timeframe, CandleFeed>,
    /// What the plot was last made of.
    drawn: RefCell<Btc>,
}

impl Bitcoin {
    /// Leases the candles at `timeframe`, or lets them go; `heard` is told of
    /// each change, from the socket's callback.
    fn follow(&self, timeframe: Option<Timeframe>, heard: &Rc<dyn Fn()>) {
        self.feed.follow(
            timeframe.map(|timeframe| (timeframe, timeframe)),
            |_, _| true,
            |timeframe| {
                let heard = heard.clone();
                self.ferris
                    .candles(&MarketSelection::bybit_btc_usdt(), *timeframe, move || {
                        heard();
                    })
            },
        );
    }

    /// What BTC cost at each of `samples`, by its candles at `timeframe`;
    /// older ones are asked for where they do not reach the first.
    fn at(&self, samples: &[Candle], timeframe: Timeframe) -> Btc {
        let Some(first) = samples.first().map(|sample| sample.time) else {
            return Btc::Waiting;
        };
        let step = timeframe.seconds();
        self.feed.with(|held| {
            let held = held.iter().find(|(held, _)| *held == timeframe);
            let Some((_, feed)) = held.filter(|(_, feed)| !feed.loading()) else {
                return Btc::Waiting;
            };
            let oldest = feed.with_candles(|bars| bars.first().map(|bar| bar.time));
            // The last bar to close by the first sample, and the one before
            // it should that be missing.
            let short = oldest.map_or(0.0, |oldest| (oldest - first) / step + 3.0);
            feed.want_older(short.ceil().max(0.0) as usize);
            let prices = feed.with_candles(|bars| {
                prices_at(bars, step, samples.iter().map(|sample| sample.time))
            });
            match prices.first() {
                Some(Some(_)) => Btc::At(prices),
                _ if feed.whole() => Btc::Missing,
                _ => Btc::Waiting,
            }
        })
    }
}

/// What the plot says in its middle of a report standing as `standing`
/// with no point to plot; nothing once it has one.
pub(super) fn said(standing: &Standing, plotted: bool) -> &'static str {
    match standing {
        _ if plotted => "",
        Standing::Unset => "",
        Standing::Loading | Standing::Arriving { .. } => LOADING,
        Standing::Unavailable(_) | Standing::Failed(_) => UNAVAILABLE,
        Standing::Ready | Standing::Stale(_) | Standing::Partial(_) => EMPTY,
    }
}

/// An Account Performance's session state: its accounts' histories, its
/// plot, and what its view says of the window plotted (its watches live in
/// the effect `follow_all` starts, its lease on BTC's candles in
/// [`Bitcoin`]).
pub(crate) struct AccountPerformanceSession {
    /// The exchanges that report accounts, which its account's rows list.
    pub(super) portfolio: Portfolio,
    /// The history of each account the settings name, and where they
    /// stand as one.
    pub(super) reports: Reports<Performance>,
    /// Its plot of the window, with what the window made and traded.
    pub(super) plotted: SeriesPlot<Readout>,
}

impl AccountPerformanceSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        portfolio: Portfolio,
        ferris: Ferris,
        settings: Signal<AccountPerformanceSettings>,
    ) -> Self {
        let accounts = computed(move || settings.with(|settings| settings.accounts().to_vec()));
        let reports = {
            let portfolio = portfolio.clone();
            follow_all(scope, accounts, move |account| {
                portfolio.watch_performance(account)
            })
        };
        // What is plotted: the one account's history, or as one those of
        // the several accounts that have arrived so far.
        let history = computed(move || {
            let arrived = reports.arrived()?;
            Some(match &arrived[..] {
                [(_, only)] => only.clone(),
                several => Rc::new(Performance::combined(
                    several.iter().map(|(_, history)| &**history),
                )),
            })
        });
        // The window and the measure plotted, and how.
        let picked = computed(move || {
            settings.with(|settings| {
                (
                    settings.period(),
                    settings.scope(),
                    settings.metric(),
                    settings.style(),
                )
            })
        });
        // What the accounts returned, while that is plotted; nothing where
        // one of them does not say what it was worth.
        let returned = computed(move || {
            let (period, part, metric, _) = picked.get();
            if metric != Metric::Return {
                return None;
            }
            let valued = reports
                .arrived()?
                .iter()
                .all(|(_, history)| history.window(period, part).is_none_or(is_valued));
            let history = history.get()?;
            let window = history.window(period, part)?;
            Some(Shared::new(if valued {
                Returned::of(window)
            } else {
                Returned::default()
            }))
        });
        let btc = Rc::new(Bitcoin {
            ferris,
            feed: Keyed::default(),
            drawn: RefCell::new(Btc::Waiting),
        });
        let heard = follow_bitcoin(scope, &btc, returned, picked);

        // A new report, another account, another window or another style:
        // the series is made again.
        let compares = picked.with_untracked(|(_, _, metric, _)| *metric == Metric::Return);
        let blank = Readout {
            compared: compares.then(|| Compared::of(None, &Btc::Waiting)),
            ..Readout::of(None)
        };
        let plotted = SeriesPlot::new(scope, Mode::Signed, blank, LOADING, move || {
            let (period, part, metric, style) = picked.get();
            let history = history.get();
            let window = history
                .as_ref()
                .and_then(|history| history.window(period, part));
            let mut readout = Readout::of(window);
            let (mut room, mut unsaid) = (None, EMPTY);
            let bars = if metric == Metric::Return {
                heard.get();
                let returned = returned.get();
                let returned = returned.as_ref().map(|returned| &*returned.0);
                let bars = returned.map(|returned| returned.bars.clone());
                let bars = bars.unwrap_or_default();
                let prices = btc.at(&bars, candles_of(period));
                let compared = Compared::of(returned, &prices);
                btc.drawn.replace(prices);
                let line = compared.line.clone();
                room = Some(Rc::new(move |slots, fitted| extent(&line, slots, fitted)) as Room);
                readout.compared = Some(compared);
                if bars.is_empty() {
                    unsaid = why_no_return(window);
                }
                bars
            } else {
                window.map_or_else(Rc::default, |window| bars_of(window, metric))
            };
            let status = reports
                .standing
                .with(|standing| said(standing, !bars.is_empty()));
            Some(Series {
                key: (accounts.get(), period, part, metric),
                mode: style.mode(),
                baseline: Some(baseline_of(window, metric)),
                room,
                readout,
                status: if status == EMPTY { unsaid } else { status },
                bars,
            })
        });

        Self {
            portfolio,
            reports,
            plotted,
        }
    }
}

/// Why a report with `window` has no return to plot.
fn why_no_return(window: Option<&Window>) -> &'static str {
    match window {
        Some(window) if window.pnl.is_empty() => EMPTY,
        // Several accounts' values add up to one where only some say it.
        Some(window) if Returned::of(window).bars.is_empty() && is_valued(window) => UNFUNDED,
        Some(_) => UNVALUED,
        None => EMPTY,
    }
}

/// Keeps `btc`'s candles as the period `picked` needs them while a return is
/// plotted, and gives a count that changes when they say something else of
/// the samples of `returned` than was drawn: when older ones come or one
/// closes, never with a print. A hidden widget keeps its lease and works
/// nothing out.
fn follow_bitcoin(
    scope: SessionScope,
    btc: &Rc<Bitcoin>,
    returned: Memo<Option<Shared<Returned>>>,
    picked: Memo<(Period, Scope, Metric, Style)>,
) -> Signal<u64> {
    let heard = signal(0_u64);
    // The candles changed since they were last read; `wake` is bumped when
    // it is set, so a visible widget schedules a frame.
    let dirty = Rc::new(Cell::new(true));
    let wake = signal(0_u64);
    let mark: Rc<dyn Fn()> = {
        let (dirty, wakes) = (dirty.clone(), Cell::new(0_u64));
        Rc::new(move || {
            if !dirty.replace(true) {
                wakes.set(wakes.get().wrapping_add(1));
                wake.try_set(wakes.get());
            }
        })
    };
    let wanted = computed(move || {
        picked
            .with(|(period, _, metric, _)| (*metric == Metric::Return).then(|| candles_of(*period)))
    });
    {
        let btc = btc.clone();
        effect(move || {
            let wanted = wanted.get();
            untracked(|| btc.follow(wanted, &mark));
            mark();
        });
    }
    let btc = btc.clone();
    scope.while_visible(move || {
        let (btc, dirty) = (btc.clone(), dirty.clone());
        effect(move || {
            wake.get();
            if !dirty.get() {
                return;
            }
            let (btc, dirty) = (btc.clone(), dirty.clone());
            spawn(async move {
                next_frame().await;
                if !dirty.replace(false) {
                    return;
                }
                let (Some(timeframe), Some(returned)) =
                    (wanted.get_untracked(), returned.get_untracked())
                else {
                    return;
                };
                if *btc.drawn.borrow() != btc.at(&returned.0.bars, timeframe) {
                    heard.try_set(heard.get_untracked().wrapping_add(1));
                }
            });
        });
    });
    heard
}
