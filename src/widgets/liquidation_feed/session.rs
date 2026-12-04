//! The Liquidation Feed's session ([`Liquidations`]): one trade feed lease
//! per market its settings watch, the liquidations those feeds brought
//! ([`Kept`]), and what its view shows of them (the widget's data,
//! described in the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::{LiquidationFeedSettings, Window};
use crate::{
    data::{
        SessionScope,
        ferris::{Ferris, MarketKey, MarketSelection, Side, TradeFeed, TradeRow},
    },
    widgets::common::{Keyed, Shared},
};

/// The liquidations the list shows, at most.
pub(super) const MAX_SHOWN: usize = 200;
/// The liquidations a session keeps, at most: the oldest go first, and the
/// totals of a window that reaches further back than the oldest kept count
/// short.
pub(super) const MAX_KEPT: usize = 5_000;
/// How often the totals are made again while shown with nothing new: what
/// leaves the window leaves them.
const TICK: Duration = Duration::from_secs(1);

/// The position a liquidation closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closed {
    /// A long, sold by force.
    Long,
    /// A short, bought back by force.
    Short,
}

impl Closed {
    /// What a forced trade on `side` closed: a sell closes a long, a buy a
    /// short.
    pub const fn of(side: Side) -> Self {
        match side {
            Side::Sell => Self::Long,
            Side::Buy => Self::Short,
        }
    }
}

/// One liquidation, and its market.
#[derive(Clone, Debug)]
pub(super) struct Event {
    /// The market's slot in the session (what keys the row with the
    /// print's sequence: two markets' prints never share a key).
    slot: u64,
    pub market: Rc<MarketSelection>,
    pub trade: Rc<TradeRow>,
}

impl Event {
    pub fn key(&self) -> (u64, u64) {
        (self.slot, self.trade.sequence)
    }

    pub fn closed(&self) -> Closed {
        Closed::of(self.trade.trade.side)
    }

    /// When it printed, in Unix milliseconds.
    pub fn at(&self) -> f64 {
        self.trade.trade.timestamp
    }

    /// What it is worth: its price times its amount, in its market's quote
    /// currency (zero when either is no number).
    pub fn value(&self) -> f64 {
        let value = (self.trade.trade.price * self.trade.trade.amount).abs();
        if value.is_finite() { value } else { 0.0 }
    }
}

impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        self.slot == other.slot && Rc::ptr_eq(&self.trade, &other.trade)
    }
}

/// How many liquidations, and what they are worth together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sum {
    pub value: f64,
    pub count: u32,
}

impl Sum {
    fn add(&mut self, value: f64) {
        self.value += value;
        self.count += 1;
    }
}

/// One market's totals over the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MarketTotal {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
    pub longs: Sum,
    pub shorts: Sum,
}

/// The totals over the window: each market's, in the settings' order, and
/// every market's together.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Totals {
    pub markets: Vec<MarketTotal>,
    pub longs: Sum,
    pub shorts: Sum,
}

impl Totals {
    /// Every market's total of the positions `closed` names.
    pub fn of(&self, closed: Closed) -> Sum {
        match closed {
            Closed::Long => self.longs,
            Closed::Short => self.shorts,
        }
    }
}

/// How the feeds stand.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Status {
    /// Some market has had no snapshot and no print yet.
    pub loading: bool,
    /// The markets whose topic the server refused.
    pub failed: Vec<Rc<MarketSelection>>,
    /// The liquidations kept, of whatever size.
    pub kept: usize,
}

/// The liquidations a session keeps, oldest first: every one its feeds
/// brought in the longest window, of whatever size (so a change of the
/// minimum size or of the window needs nothing fetched again).
#[derive(Default)]
pub(super) struct Kept {
    events: Vec<Event>,
}

impl Kept {
    /// Adds the liquidations among `rows` (a feed's prints) numbered `from`
    /// or later, as the market in `slot`'s, unless they printed before the
    /// longest window. Returns the number to read from next time.
    pub fn add<'a>(
        &mut self,
        slot: u64,
        market: &Rc<MarketSelection>,
        rows: impl IntoIterator<Item = &'a Rc<TradeRow>>,
        from: u64,
        now: f64,
    ) -> u64 {
        let oldest = now - Window::LONGEST.millis();
        let mut next = from;
        for row in rows {
            if row.sequence < from {
                continue;
            }
            next = next.max(row.sequence + 1);
            if !row.trade.liquidation || row.trade.timestamp < oldest {
                continue;
            }
            // In time order; a live print almost always goes at the end.
            let at = self
                .events
                .iter()
                .rposition(|kept| kept.at() <= row.trade.timestamp)
                .map_or(0, |before| before + 1);
            self.events.insert(
                at,
                Event {
                    slot,
                    market: market.clone(),
                    trade: row.clone(),
                },
            );
        }
        self.cap();
        next
    }

    /// Lets go of what printed before the longest window.
    pub fn prune(&mut self, now: f64) {
        let oldest = now - Window::LONGEST.millis();
        let stale = self.events.partition_point(|event| event.at() < oldest);
        self.events.drain(..stale);
    }

    /// Lets go of the liquidations of markets no longer watched: those
    /// whose slot is not in `watched`.
    pub fn keep_slots(&mut self, watched: &[u64]) {
        self.events.retain(|event| watched.contains(&event.slot));
    }

    /// How many are kept.
    pub fn count(&self) -> usize {
        self.events.len()
    }

    /// The newest [`MAX_SHOWN`] worth `min` or more, newest first.
    pub fn shown(&self, min: f64) -> Vec<Event> {
        self.events
            .iter()
            .rev()
            .filter(|event| event.value() >= min)
            .take(MAX_SHOWN)
            .cloned()
            .collect()
    }

    /// The totals of `watched` (each market's slot, identity and
    /// selection, in the settings' order): the liquidations worth `min` or
    /// more that printed at `since` or later.
    pub fn totals(
        &self,
        watched: impl IntoIterator<Item = (u64, MarketKey, Rc<MarketSelection>)>,
        min: f64,
        since: f64,
    ) -> Totals {
        let (slots, markets): (Vec<u64>, Vec<MarketTotal>) = watched
            .into_iter()
            .map(|(slot, key, market)| {
                let total = MarketTotal {
                    key,
                    market,
                    longs: Sum::default(),
                    shorts: Sum::default(),
                };
                (slot, total)
            })
            .unzip();
        let mut totals = Totals {
            markets,
            ..Totals::default()
        };
        let first = self.events.partition_point(|event| event.at() < since);
        for event in &self.events[first..] {
            let value = event.value();
            if value < min {
                continue;
            }
            let Some(at) = slots.iter().position(|slot| *slot == event.slot) else {
                continue;
            };
            let market = &mut totals.markets[at];
            match event.closed() {
                Closed::Long => {
                    market.longs.add(value);
                    totals.longs.add(value);
                }
                Closed::Short => {
                    market.shorts.add(value);
                    totals.shorts.add(value);
                }
            }
        }
        totals
    }

    /// Lets go of the oldest beyond [`MAX_KEPT`].
    fn cap(&mut self) {
        let over = self.events.len().saturating_sub(MAX_KEPT);
        self.events.drain(..over);
    }
}

/// One market the session watches (held by its identity).
struct Source {
    slot: u64,
    market: Rc<MarketSelection>,
    /// Its lease, held from just after it is made: the lease's `on_change`
    /// reads this source, which is made first.
    feed: RefCell<Option<TradeFeed>>,
    /// The number of the first of its feed's prints not read yet.
    next: Cell<u64>,
}

impl Source {
    /// Keeps the liquidations among the prints its feed brought since the
    /// last read.
    fn read(&self, kept: &RefCell<Kept>) {
        let feed = self.feed.borrow();
        let Some(feed) = feed.as_ref() else {
            return;
        };
        let next = feed.with_rows(|rows| {
            kept.borrow_mut()
                .add(self.slot, &self.market, rows, self.next.get(), unix_ms())
        });
        self.next.set(next);
    }

    fn loading(&self) -> bool {
        self.feed.borrow().as_ref().is_some_and(TradeFeed::loading)
    }

    fn failed(&self) -> bool {
        self.feed.borrow().as_ref().is_some_and(TradeFeed::failed)
    }
}

/// A feed's session state: what its view shows (its leases, the
/// liquidations kept and its settings live in the effects `new` starts).
pub(crate) struct Liquidations {
    /// The liquidations the list shows, newest first, updated while the
    /// widget is visible.
    pub(super) rows: Signal<Shared<Vec<Event>>>,
    /// The totals over the window, updated while the widget is visible.
    pub(super) totals: Signal<Totals>,
    /// How the feeds stand, updated while the widget is visible.
    pub(super) status: Signal<Status>,
}

impl Liquidations {
    /// A feed following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<LiquidationFeedSettings>,
    ) -> Self {
        let rows = signal(Shared::new(Vec::new()));
        let totals = signal(Totals::default());
        let status = signal(Status {
            loading: true,
            ..Status::default()
        });
        let watched: Rc<Keyed<MarketKey, Rc<Source>>> = Rc::default();
        let kept: Rc<RefCell<Kept>> = Rc::default();
        // Prints arrived (or the settings changed) since the view's rows
        // and totals were made.
        let dirty = Rc::new(Cell::new(true));
        // Bumped when `dirty` is set, so the visible view schedules a frame.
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

        // The feeds follow the markets the settings watch.
        let markets = computed(move || settings.with(LiquidationFeedSettings::markets));
        let filter =
            computed(move || settings.with(|settings| (settings.min_size(), settings.window())));
        {
            let (watched, kept, mark) = (watched.clone(), kept.clone(), mark.clone());
            let next_slot = Cell::new(0_u64);
            effect(move || {
                let markets = markets.get();
                untracked(|| follow_markets(&ferris, &watched, &markets, &kept, &mark, &next_slot));
                mark();
            });
        }
        {
            let mark = mark.clone();
            effect(move || {
                filter.get();
                mark();
            });
        }

        scope.while_visible(move || {
            let refresh: Rc<dyn Fn()> = {
                let (watched, kept, dirty) = (watched.clone(), kept.clone(), dirty.clone());
                Rc::new(move || {
                    dirty.set(false);
                    let now = unix_ms();
                    let (min, window) = filter.get_untracked();
                    let min = f64::from(min);
                    let (next_rows, next_totals, next_status) = watched.with(|held| {
                        let mut kept = kept.borrow_mut();
                        kept.prune(now);
                        let sources = held.iter().map(|(_, source)| source);
                        let next_status = Status {
                            loading: sources.clone().any(|source| source.loading()),
                            failed: sources
                                .filter(|source| source.failed())
                                .map(|source| source.market.clone())
                                .collect(),
                            kept: kept.count(),
                        };
                        let slots = held
                            .iter()
                            .map(|(key, source)| (source.slot, key.clone(), source.market.clone()));
                        let next_totals = kept.totals(slots, min, now - window.millis());
                        (kept.shown(min), next_totals, next_status)
                    });
                    // Only what changed: a second with no liquidation sets
                    // nothing.
                    batch(|| {
                        if rows.with_untracked(|rows| *rows.0 != next_rows) {
                            rows.try_set(Shared::new(next_rows));
                        }
                        if totals.with_untracked(|totals| *totals != next_totals) {
                            totals.try_set(next_totals);
                        }
                        if status.with_untracked(|status| *status != next_status) {
                            status.try_set(next_status);
                        }
                    });
                })
            };
            refresh();
            {
                let (dirty, refresh) = (dirty.clone(), refresh.clone());
                effect(move || {
                    wake.get();
                    if dirty.get() {
                        let refresh = refresh.clone();
                        spawn(async move {
                            next_frame().await;
                            refresh();
                        });
                    }
                });
            }
            spawn(async move {
                loop {
                    timer(TICK).await;
                    refresh();
                }
            });
        });

        Self {
            rows,
            totals,
            status,
        }
    }
}

/// Keeps one feed lease per market in `markets`, in their order: a market
/// already watched keeps its lease (and its slot, and its liquidations), a
/// new one gets a lease that reads its prints on each change, and the rest
/// are let go with what they brought.
///
/// A feed's `on_change` runs in the socket's callback. It keeps the
/// liquidations among the new prints there, hidden or not: a feed holds
/// its newest prints only, so what is not read as it arrives is gone on a
/// busy market. What the view shows is made of them once a frame.
fn follow_markets(
    ferris: &Ferris,
    watched: &Keyed<MarketKey, Rc<Source>>,
    markets: &[MarketSelection],
    kept: &Rc<RefCell<Kept>>,
    mark: &Rc<dyn Fn()>,
    next_slot: &Cell<u64>,
) {
    watched.follow(
        markets.iter().map(|market| (market.identity(), market)),
        |_, _| true,
        |market| {
            let slot = next_slot.get();
            next_slot.set(slot + 1);
            let source = Rc::new(Source {
                slot,
                market: Rc::new(MarketSelection::clone(market)),
                feed: RefCell::new(None),
                next: Cell::new(0),
            });
            let feed = ferris.trades(market, {
                let (source, kept, mark) = (Rc::downgrade(&source), kept.clone(), mark.clone());
                move || {
                    if let Some(source) = source.upgrade() {
                        source.read(&kept);
                    }
                    mark();
                }
            });
            *source.feed.borrow_mut() = Some(feed);
            // What a feed another widget started already holds.
            source.read(kept);
            source
        },
    );
    let slots: Vec<u64> = watched.with(|held| held.iter().map(|(_, source)| source.slot).collect());
    kept.borrow_mut().keep_slots(&slots);
}
