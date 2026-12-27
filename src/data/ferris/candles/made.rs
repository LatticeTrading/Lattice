//! What a consumer of candles leases ([`CandleFeed`]): any market's bars at
//! any [`Timeframe`], however its exchange has them.
//!
//! What the exchange lists (`timeframes` in the capabilities) says how they
//! are made ([`Recipe`]):
//!
//! - One it lists is its own.
//! - Another is folded of the largest it lists that divides it ([`fold`]).
//!   So is every bar longer than a day, whether listed or not, of days: the
//!   weeks of Hyperliquid, KuCoin's spot markets, Bitfinex and Nado open on
//!   Thursdays (checked 2026-12-27) and bars of three days wherever each
//!   exchange likes, and two exchanges' bars are only the same ones on one
//!   grid.
//! - Seconds that no listed one divides are made of its trades, from the last
//!   ones on: they have no history.
//! - An exchange that publishes candles and does not stream them, but does
//!   stream trades, has its forming bar made of those
//!   ([`prints`](super::prints)).
//!
//! An exchange that lists nothing (an older server, or capabilities not
//! there yet) is taken to have the seven of [`Timeframe::ALL`].
//!
//! The feed behind a lease ([`Made`]) leases the bars it needs ([`BarFeed`])
//! and folds them when somebody reads them, once a change at most. It begins
//! with what the capabilities of the app's last run say, if there are any,
//! and looks again when this run's are there.
//!
//! A first bar whose beginning is not there is left out while older ones may
//! still come, for its open would be another bar's.

use std::{
    cell::{Cell, Ref, RefCell},
    rc::{Rc, Weak},
};

use nsh_core::prelude::*;

use super::{BarFeed, Candle, Live, RETRY_LONG, Timeframe, now_secs, timeframe::Unit};
use crate::data::{
    ferris::{
        Availability, Capabilities, Channel, Feature, Ferris, MarketKey, MarketSelection,
        Operation, capabilities::CAPABILITIES,
    },
    net::{FeedLease, FeedNode, TaskHandle, backoff},
};

/// The most smaller bars a folded timeframe's first history asks for: the
/// rest comes as a view has room for it.
const FIRST: f64 = 6_000.0;

/// How a market's bars at a timeframe are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Recipe {
    /// The bars leased: folded where they are not the timeframe's own.
    base: Timeframe,
    /// What tells of the bar forming.
    live: Live,
}

impl Recipe {
    /// How `market`'s bars at `timeframe` are made, as `document` says.
    fn of(document: &Capabilities, market: &MarketSelection, timeframe: Timeframe) -> Self {
        let (exchange, product) = (market.exchange.as_str(), market.kind.product());
        let streams = |channel| document.realtime(exchange, channel, Some(product));
        let live = if streams(Channel::Ohlcv) == Availability::Unsupported
            && streams(Channel::Trades) == Availability::Supported
        {
            Live::Trades
        } else {
            Live::Candles
        };
        let features = document.exchange(exchange).map(|known| &known.features);
        let listed = |feature: Option<&Feature>| {
            feature
                .and_then(|feature| feature.timeframes(product))
                .unwrap_or_else(|| Timeframe::ALL.to_vec())
        };
        let mut has = listed(features.and_then(|features| {
            let history = Operation::FetchOhlcv.feature();
            features.snapshot.get(history)
        }));
        if live == Live::Candles {
            let streamed = listed(features.and_then(|features| {
                let channel = Channel::Ohlcv.as_str();
                features.realtime.get(channel)
            }));
            has.retain(|timeframe| streamed.contains(timeframe));
        }
        let own = has.contains(&timeframe) && timeframe.seconds() <= Timeframe::D1.seconds();
        let largest = has
            .into_iter()
            .filter(|base| timeframe.made_of(*base))
            .max_by(|a, b| a.seconds().total_cmp(&b.seconds()));
        match largest.filter(|_| !own) {
            Some(base) => Self { base, live },
            None if !own && timeframe.unit() == Unit::Second => Self {
                base: timeframe,
                live: Live::TradesAlone,
            },
            // Its own, or one it cannot have: the server says so.
            None => Self {
                base: timeframe,
                live,
            },
        }
    }
}

/// `bars` (oldest first) put together into `timeframe`'s, in place of what
/// `into` held: the first one's open, the highest high, the lowest low, the
/// last one's close, and what traded in all of them where each says. What
/// opens when no smaller bar did opens at its time on the grid all the same,
/// and one with no bar in it does not exist. Unless they are the `whole` of
/// what there is, a first one that lacks its beginning is left out.
fn fold(bars: &[Candle], timeframe: Timeframe, whole: bool, into: &mut Vec<Candle>) {
    into.clear();
    let begins = bars
        .first()
        .filter(|first| !whole && timeframe.opens(first.time) < first.time)
        .map_or(f64::NEG_INFINITY, |first| timeframe.closes(first.time));
    let mut closes = f64::NEG_INFINITY;
    for bar in &bars[bars.partition_point(|bar| bar.time < begins)..] {
        match into.last_mut() {
            Some(open) if bar.time < closes => {
                open.high = open.high.max(bar.high);
                open.low = open.low.min(bar.low);
                open.close = bar.close;
                open.volume = open.volume.zip(bar.volume).map(|(sum, more)| sum + more);
            }
            _ => {
                closes = timeframe.closes(bar.time);
                let time = timeframe.opens(bar.time);
                into.push(Candle { time, ..*bar });
            }
        }
    }
}

/// How many bars the series that was `before` got after its newest or among
/// its bars, now that it is `now` (both oldest first): what a view looking at
/// older ones moves by to stay on them. Older ones in front move none.
pub fn added_after(before: &[Candle], now: &[Candle]) -> u64 {
    let (Some(old), Some(new)) = (before.first(), now.first()) else {
        return 0;
    };
    let both = old.time.max(new.time);
    let since = |bars: &[Candle]| (bars.len() - bars.partition_point(|bar| bar.time < both)) as u64;
    since(now).saturating_sub(since(before))
}

/// The bars made, and what they were before.
#[derive(Default)]
struct Folded {
    /// The bars they are made of changed since.
    stale: bool,
    candles: Vec<Candle>,
    /// Those of the app's last run, while they are all there is.
    last_run: Vec<Candle>,
    /// The bars made before, whose room is used again.
    before: Vec<Candle>,
    /// How many were added after the newest one so far.
    appended: u64,
}

impl Folded {
    /// Makes them again of what `base` has.
    fn refresh(&mut self, base: &BarFeed, timeframe: Timeframe) {
        self.stale = false;
        std::mem::swap(&mut self.candles, &mut self.before);
        base.with_candles(|bars| fold(bars, timeframe, base.whole(), &mut self.candles));
        if base.of_last_run() {
            base.with_shown(|bars| fold(bars, timeframe, false, &mut self.last_run));
        } else if let Some(last) = self.last_run.last().map(|bar| bar.time) {
            // A view was looking at the last run's.
            let newer = self.candles.iter().rev();
            self.appended = newer.take_while(|bar| bar.time > last).count() as u64;
            self.last_run = Vec::new();
        } else {
            self.appended += added_after(&self.before, &self.candles);
        }
    }
}

type Node = FeedNode<(MarketKey, Timeframe), Made>;

/// What the leases of one market and timeframe share.
struct Made {
    ferris: Ferris,
    market: MarketSelection,
    timeframe: Timeframe,
    recipe: Cell<Option<Recipe>>,
    /// The bars leased, once the recipe is known.
    base: RefCell<Option<BarFeed>>,
    folded: RefCell<Folded>,
    /// A lease reads the history (not only the bar forming).
    wanted: Cell<bool>,
    /// The oldest smaller bar a first history of folded ones asks for.
    first: Cell<f64>,
    /// How far back each lease wants its bars.
    wants: RefCell<Vec<Weak<Cell<f64>>>>,
    /// The task that waits for the capabilities.
    deciding: RefCell<Option<TaskHandle>>,
}

impl Made {
    /// Whether its bars are put together of smaller ones.
    fn folds(&self) -> bool {
        self.recipe
            .get()
            .is_some_and(|recipe| recipe.base != self.timeframe)
    }

    fn base(&self) -> Option<Ref<'_, BarFeed>> {
        Ref::filter_map(self.base.borrow(), Option::as_ref).ok()
    }

    /// The bars folded as `base` has them now.
    fn folded(&self, base: &BarFeed) -> Ref<'_, Folded> {
        // Not while somebody reads them, who then finds nothing changed.
        if self.folded.borrow().stale {
            self.folded.borrow_mut().refresh(base, self.timeframe);
        }
        self.folded.borrow()
    }

    /// Asks for bars as old as the furthest any lease wants.
    fn aim(&self) {
        let mut wants = self.wants.borrow_mut();
        wants.retain(|want| want.strong_count() > 0);
        let wanted = wants.iter().filter_map(Weak::upgrade);
        let goal = wanted
            .map(|want| want.get())
            .fold(self.first.get(), f64::min);
        drop(wants);
        if let Some(base) = self.base() {
            base.want_since(goal);
        }
    }

    /// The first history is wanted of the bars leased, by now.
    fn begin(&self) {
        let (Some(recipe), true) = (self.recipe.get(), self.wanted.get()) else {
            return;
        };
        let back = f64::from(self.timeframe.lookback()) * self.timeframe.seconds();
        self.first.set(if self.folds() {
            now_secs() - back.min(FIRST * recipe.base.seconds())
        } else {
            f64::INFINITY
        });
        if let Some(base) = self.base() {
            base.want_history();
        }
        self.aim();
    }
}

/// Has `node`'s bars made as `recipe` says, unless they are.
fn follow(node: &Rc<Node>, recipe: Recipe) {
    let made = node.state();
    if made.recipe.get() == Some(recipe) {
        return;
    }
    let weak = Rc::downgrade(node);
    let heard = move || {
        if let Some(node) = weak.upgrade() {
            node.state().folded.borrow_mut().stale = true;
            node.notify();
        }
    };
    let base =
        node.scope(|| BarFeed::lease(&made.ferris, &made.market, recipe.base, recipe.live, heard));
    made.recipe.set(Some(recipe));
    made.folded.borrow_mut().stale = true;
    let replaced = made.base.borrow_mut().replace(base);
    drop(replaced);
    made.begin();
}

/// Starts a new feed: with what is known of its exchange, and again with what
/// this run's capabilities say.
fn start(node: &Rc<Node>) {
    let made = node.state();
    let recipe =
        |document: &Capabilities, made: &Made| Recipe::of(document, &made.market, made.timeframe);
    let known = made.ferris.queries().cached::<Capabilities>(CAPABILITIES);
    if let Some(document) = known {
        follow(node, recipe(&document, made));
    }
    let (weak, ferris) = (Rc::downgrade(node), made.ferris.clone());
    let deciding = TaskHandle::spawn(async move {
        let decide = |document: &Capabilities| {
            let Some(node) = weak.upgrade() else {
                return;
            };
            follow(&node, recipe(document, node.state()));
            node.notify();
        };
        let undecided = || {
            let node = weak.upgrade();
            node.is_some_and(|node| node.state().recipe.get().is_none())
        };
        if undecided() {
            let query = ferris.capabilities_query();
            if let Some(document) = ferris.queries().recalled(query).await {
                decide(&document);
            } else if weak.upgrade().is_some_and(|node| {
                let assumed = recipe(&Capabilities::default(), node.state());
                assumed.base == node.state().timeframe && assumed.live == Live::Candles
            }) {
                // One that every exchange is taken to have waits for nothing.
                decide(&Capabilities::default());
            }
        }
        let mut failures = 0;
        while weak.strong_count() > 0 {
            match ferris.capabilities().await {
                Ok(document) => return decide(&document),
                Err(_) if undecided() => decide(&Capabilities::default()),
                Err(_) => {}
            }
            failures += 1;
            timer(backoff(failures, RETRY_LONG)).await;
        }
    });
    *made.deciding.borrow_mut() = Some(deciding);
}

impl Ferris {
    /// A lease on `market`'s candles at `timeframe`: its shared feed (by
    /// [`MarketSelection::identity`] and timeframe), started if no lease
    /// holds it, and its history, asked for if no lease before did.
    /// `on_change` is told each time the feed's bars or status change,
    /// until the lease drops.
    pub fn candles(
        &self,
        market: &MarketSelection,
        timeframe: Timeframe,
        on_change: impl Fn() + 'static,
    ) -> CandleFeed {
        let feed = self.live_candles(market, timeframe, on_change);
        // After the lease: the feed has subscribed, and this lease hears
        // the history arrive. Nobody is told that it started (a lease's
        // `on_change` is not run from inside the call that makes it): the
        // caller reads `loading` when it has its lease, and the leases
        // before it read no history.
        let made = feed.lease.state();
        if !made.wanted.replace(true) {
            made.begin();
        }
        feed
    }

    /// A lease on the same feed for a consumer that reads only the bar
    /// forming (its close is the market's last traded price, streamed): no
    /// history is asked for on this lease's account. Bars before the first
    /// live one are there only if another lease asked for them
    /// ([`CandleFeed::loading`] is false until one does).
    pub fn live_candles(
        &self,
        market: &MarketSelection,
        timeframe: Timeframe,
        on_change: impl Fn() + 'static,
    ) -> CandleFeed {
        let lease = self.feeds.hub::<(MarketKey, Timeframe), Made>().lease(
            (market.identity(), timeframe),
            || Made {
                ferris: self.clone(),
                market: market.clone(),
                timeframe,
                recipe: Cell::new(None),
                base: RefCell::new(None),
                folded: RefCell::default(),
                wanted: Cell::new(false),
                first: Cell::new(f64::INFINITY),
                wants: RefCell::default(),
                deciding: RefCell::new(None),
            },
            start,
            on_change,
        );
        let want = Rc::new(Cell::new(f64::INFINITY));
        lease.state().wants.borrow_mut().push(Rc::downgrade(&want));
        CandleFeed { lease, want }
    }
}

/// One consumer's lease on a market's candles (see [`Ferris::candles`]).
/// Dropping it stops its `on_change`, and the last lease ends the feed.
#[must_use = "dropping a candle feed releases it"]
pub struct CandleFeed {
    lease: FeedLease<(MarketKey, Timeframe), Made>,
    want: Rc<Cell<f64>>,
}

impl CandleFeed {
    /// What `f` reads of the bars leased; `otherwise` before the first.
    fn read<R>(&self, otherwise: R, f: impl FnOnce(&BarFeed) -> R) -> R {
        match self.lease.state().base() {
            Some(base) => f(&base),
            None => otherwise,
        }
    }

    /// The bars kept, oldest first.
    pub fn with_candles<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        let made = self.lease.state();
        match made.base() {
            Some(base) if made.folds() => f(&made.folded(&base).candles),
            Some(base) => base.with_candles(f),
            None => f(&[]),
        }
    }

    /// The bars to draw, oldest first: [`Self::with_candles`]'s, or the app's
    /// last run's while they are all there is ([`Self::of_last_run`]).
    pub fn with_shown<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        let made = self.lease.state();
        match made.base() {
            Some(base) if made.folds() && base.of_last_run() => f(&made.folded(&base).last_run),
            Some(base) if made.folds() => f(&made.folded(&base).candles),
            Some(base) => base.with_shown(f),
            None => f(&[]),
        }
    }

    /// The bars to draw are the app's last run's, which closed before it
    /// ended: nothing of them is the market now, and whoever draws them says
    /// so.
    pub fn of_last_run(&self) -> bool {
        self.read(false, BarFeed::of_last_run)
    }

    /// How many bars were ever added after the newest: what a view looking
    /// at older bars moves by to stay on them.
    pub fn appended(&self) -> u64 {
        let made = self.lease.state();
        match made.base() {
            Some(base) if made.folds() && base.of_last_run() => 0,
            Some(base) if made.folds() => made.folded(&base).appended,
            Some(base) => base.appended(),
            None => 0,
        }
    }

    /// Waiting for its first history.
    pub fn loading(&self) -> bool {
        self.read(self.lease.state().wanted.get(), BarFeed::loading)
    }

    /// Its first history could not be fetched; live bars still arrive.
    /// Unless [`Self::history_denied`], it is asked for again until it comes.
    pub fn history_failed(&self) -> bool {
        self.read(false, BarFeed::history_failed)
    }

    /// Its exchange publishes no history of the market.
    pub fn history_denied(&self) -> bool {
        self.read(false, BarFeed::history_denied)
    }

    /// Its bars are made of the market's trades alone, from the last ones
    /// there were when it began: they have no history.
    pub fn of_trades(&self) -> bool {
        let recipe = self.lease.state().recipe.get();
        recipe.is_some_and(|recipe| recipe.live == Live::TradesAlone)
    }

    /// It streams again after a cut, and the bars it missed are still being
    /// fetched: there may be a hole among those kept.
    pub fn catching_up(&self) -> bool {
        self.read(false, BarFeed::catching_up)
    }

    /// The server refused its topic, or it could not be asked for.
    pub fn failed(&self) -> bool {
        self.read(false, BarFeed::failed)
    }

    /// Older bars are on their way.
    pub fn loading_older(&self) -> bool {
        self.read(false, BarFeed::loading_older)
    }

    /// No bar older than its oldest will come: the venue has none, or its
    /// history could not be fetched.
    pub fn whole(&self) -> bool {
        self.read(false, BarFeed::whole)
    }

    /// Wants `slots` more bars before the oldest kept, instead of what it
    /// wanted before: they are asked for until they are there, the venue has
    /// no more or the feed is full ([`older`](super::older)), and `on_change`
    /// hears as they come. What no lease wants any more is not asked for any
    /// further. Before the first bar nothing is wanted: say it again once
    /// there are some.
    pub fn want_older(&self, slots: usize) {
        let step = self.lease.state().timeframe.seconds();
        let oldest = self.with_candles(|bars| bars.first().map(|bar| bar.time));
        let goal = oldest
            .filter(|_| slots > 0)
            .map_or(f64::INFINITY, |oldest| oldest - slots as f64 * step);
        self.want.set(goal);
        self.lease.state().aim();
    }

    /// Wants its bars from `since` (Unix seconds) on, as [`Self::want_older`]
    /// wants slots; `None` for none before its oldest.
    pub fn want_since(&self, since: Option<f64>) {
        self.want.set(since.unwrap_or(f64::INFINITY));
        self.lease.state().aim();
    }
}

impl Drop for CandleFeed {
    /// What it alone wanted is not asked for any further.
    fn drop(&mut self) {
        self.want.set(f64::INFINITY);
        self.lease.state().aim();
    }
}

#[cfg(test)]
mod tests;
