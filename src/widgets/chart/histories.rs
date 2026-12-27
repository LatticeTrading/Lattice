//! What the chart's indicators show beside its bars: the past of what the
//! exchange says of the market charted ([`Histories`]).
//!
//! A chart leases the past of each metric an indicator that is not hidden
//! shows ([`Indicator::metric`]), once however many show it, in the step
//! that goes with its bars. What there is to ask for is the capabilities' to
//! say, and under what name the market directory's, for a market that
//! carries no catalog id (the default one): both are held from the first
//! such indicator on, and by no chart without one. Where there is no past to
//! ask for, the indicator's row says why and nothing is asked
//! ([`Past::Refused`]).

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{
    indicators::{Indicator, Outside},
    settings::Interval,
};
use crate::data::{
    Markets,
    ferris::{
        Candle, Capabilities, Ferris, HistoryFeed, HistoryInterval, MarketSelection, Metric, Past,
    },
    markets::{MarketId, MarketsLease},
    net::{QueryState, Watch},
};

/// What a chart does for one metric.
#[derive(Clone, PartialEq)]
enum Plan {
    /// Nothing is asked for: it waits for what says what to ask, or there is
    /// none.
    Says(Past),
    /// The past of the market with this catalog id, in this step.
    Ask(String, Option<HistoryInterval>),
}

/// The plan for `metric` of `market` beside bars `step` seconds long
/// (none: ticks), by what is known of the `capabilities` and, once those say
/// there is a past, of the market's catalog `id`. `settled`: the
/// capabilities are this run's, whose word that there is none counts.
fn plan(
    metric: Metric,
    market: &MarketSelection,
    step: Option<f64>,
    capabilities: &QueryState<Capabilities>,
    settled: bool,
    id: impl FnOnce() -> MarketId,
) -> Plan {
    let Some(document) = &capabilities.data else {
        return Plan::Says(match capabilities.error {
            Some(_) => Past::Failed,
            None => Past::Loading,
        });
    };
    let interval = match document.history(&market.exchange, metric, market.kind.product(), step) {
        Ok(interval) => interval,
        Err(_) if !settled => return Plan::Says(Past::Loading),
        Err(why) => return Plan::Says(Past::Refused(why.into())),
    };
    match id() {
        MarketId::Known(id) => Plan::Ask(id, interval),
        MarketId::Awaited => Plan::Says(Past::Loading),
        MarketId::Failed => Plan::Says(Past::Failed),
        MarketId::Unlisted => Plan::Says(Past::Refused(
            "Its exchange no longer lists this market".into(),
        )),
    }
}

/// One metric's part of a chart.
struct Held {
    metric: Metric,
    exchange: String,
    plan: Plan,
    has: Has,
}

/// What a [`Plan`] made.
enum Has {
    Says(Past),
    Feed(HistoryFeed),
}

impl Held {
    fn feed(&self) -> Option<&HistoryFeed> {
        match &self.has {
            Has::Feed(feed) => Some(feed),
            Has::Says(_) => None,
        }
    }
}

/// What a chart's indicators show beside its bars.
pub(super) struct Histories {
    held: RefCell<Vec<Held>>,
    /// The chart shows: the newest points are kept up to date.
    shown: Cell<bool>,
}

impl Histories {
    /// Those of a chart of `market` at `interval` with `indicators`, all
    /// followed, under the current owner. `changed` is told of each change.
    pub fn follow(
        ferris: &Ferris,
        markets: &Markets,
        market: Memo<MarketSelection>,
        interval: Memo<Interval>,
        indicators: Memo<Vec<Indicator>>,
        changed: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        let histories = Rc::new(Self {
            held: RefCell::default(),
            shown: Cell::new(false),
        });
        let metrics = computed(move || {
            let mut metrics: Vec<Metric> = Vec::new();
            indicators.with(|indicators| {
                let shown = indicators.iter().filter(|indicator| !indicator.hidden());
                for metric in shown.filter_map(Indicator::metric) {
                    if !metrics.contains(&metric) {
                        metrics.push(metric);
                    }
                }
            });
            metrics
        });
        // What says what to ask for, from when there is something to.
        let known: OnceCell<(Watch<Capabilities>, MarketsLease)> = OnceCell::new();
        // This run's capabilities have come: until then they may be the last
        // run's, of a server that had less.
        let settled = Cell::new(false);
        let (ferris, markets, owner) = (ferris.clone(), markets.clone(), Owner::current());
        let following = histories.clone();
        effect(move || {
            let metrics = metrics.get();
            if metrics.is_empty() {
                following.hold(Vec::new(), &ferris, &changed);
                return;
            }
            let (market, interval) = (market.get(), interval.get());
            let step = match interval {
                Interval::Tick => None,
                Interval::Candles(timeframe) => Some(timeframe.seconds()),
            };
            // The session's, not this run of the effect's.
            let (capabilities, lease) = known
                .get_or_init(|| owner.run(|| (ferris.watch_capabilities(), markets.lease_later())));
            let capabilities = capabilities.state().get();
            settled.set(settled.get() || !capabilities.fetching);
            let directory = lease.directory();
            let plans = metrics.into_iter().map(|metric| {
                let id = || directory.with(|directory| directory.0.market_id(&market));
                let plan = plan(metric, &market, step, &capabilities, settled.get(), id);
                (metric, market.exchange.clone(), plan)
            });
            let plans = plans.collect();
            untracked(|| following.hold(plans, &ferris, &changed));
        });
        histories
    }

    /// Does as `plans` say, each metric's with its exchange: what is as it
    /// was is kept, and `changed` is told if anything is not.
    fn hold(&self, plans: Vec<(Metric, String, Plan)>, ferris: &Ferris, changed: &Rc<dyn Fn()>) {
        let mut before = self.held.take();
        let mut same = before.len() == plans.len();
        let held = plans.into_iter().map(|(metric, exchange, plan)| {
            let kept = before.iter().position(|held| {
                (held.metric, &held.exchange, &held.plan) == (metric, &exchange, &plan)
            });
            if let Some(kept) = kept {
                return before.swap_remove(kept);
            }
            same = false;
            let has = match &plan {
                Plan::Says(past) => Has::Says(past.clone()),
                Plan::Ask(id, interval) => {
                    let changed = changed.clone();
                    let feed = ferris.market_history(&exchange, id, metric, *interval, move || {
                        changed();
                    });
                    feed.follow(self.shown.get());
                    Has::Feed(feed)
                }
            };
            Held {
                metric,
                exchange,
                plan,
                has,
            }
        });
        let held = held.collect();
        *self.held.borrow_mut() = held;
        // After the new ones are leased: what they share goes on.
        drop(before);
        if !same {
            changed();
        }
    }

    /// Whether the chart shows.
    pub fn show(&self, shown: bool) {
        self.shown.set(shown);
        for feed in self.held.borrow().iter().filter_map(Held::feed) {
            feed.follow(shown);
        }
    }

    /// Asks for the pasts as far back as slot `left` of `bars` (under zero:
    /// the oldest).
    pub fn reach(&self, bars: &[Candle], left: f64) {
        let at = (left.max(0.0) as usize).min(bars.len().saturating_sub(1));
        let Some(bar) = bars.get(at) else {
            return;
        };
        for held in self.held.borrow().iter() {
            if let Some(feed) = held.feed() {
                // Its first bar may have a point from before it.
                let back = match held.plan {
                    Plan::Ask(_, Some(interval)) => 2.0 * interval.seconds(),
                    _ => FUNDING_BACK,
                };
                feed.want_older(bar.time - back);
            }
        }
    }

    /// The pasts as they are, for the indicators.
    pub fn outside(&self) -> Outside {
        let held = self.held.borrow();
        let pasts = held.iter().map(|held| {
            let past = match &held.has {
                Has::Says(past) => past.clone(),
                Has::Feed(feed) => feed.past(),
            };
            (held.metric, past)
        });
        Outside {
            pasts: pasts.collect(),
            ..Outside::default()
        }
    }
}

/// How long before a bar the funding it has may have been settled, in
/// seconds: two of the usual longest times between two.
const FUNDING_BACK: f64 = 57_600.0;
