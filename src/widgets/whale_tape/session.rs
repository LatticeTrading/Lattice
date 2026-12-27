//! The Whale Tape's session ([`Whales`]): one trade feed lease per market
//! its settings watch and whose exchange streams trades, the large prints
//! those feeds brought ([`Tape`]), and what its view shows of them (the
//! widget's data, described in the parent module).

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{
    settings::{Watched, WhaleTapeSettings, level_label},
    traders::{Followed, Traders},
};
use crate::{
    data::{
        Portfolio, SessionScope,
        ferris::{
            Availability, Capabilities, Channel, Ferris, MarketKey, MarketSelection, OrderId,
            Party, Requirement, Side, Trade, TradeFeed, TradeRow,
        },
        net::Watch,
    },
    format,
    notify::{Level, Notice, Notifications},
    widgets::common::{Keyed, Shared, market_name},
};

/// The prints the tape keeps and its list shows, at most: the oldest go
/// first.
pub(super) const MAX_SHOWN: usize = 200;
/// How much earlier than the newest print already read a live print can
/// have printed: prints do not always arrive in the order they printed.
const LATE_MS: f64 = 2_000.0;
/// Who a notification says it is from.
const ORIGIN: &str = "Whale Tape";

/// What a print is worth: its price times its amount, in its market's
/// quote currency (zero when either is no number). A forced print with no
/// price is worth what its venue says it was (`cost`), or nothing here.
pub(super) fn notional(trade: &Trade) -> f64 {
    let worth = match trade.price {
        Some(price) => (price * trade.amount).abs(),
        None => trade.cost.unwrap_or(0.0),
    };
    if worth.is_finite() { worth } else { 0.0 }
}

/// A print's price as its column and its notification say it: a forced
/// print its venue gave no price reads as none, never as zero.
pub(super) fn print_price_text(price: Option<f64>) -> String {
    price.map_or_else(|| "—".to_owned(), price_text)
}

/// `54 fills`, for a print of more than one.
pub(super) fn fills_text(fills: u32) -> Option<String> {
    (fills > 1).then(|| format!("{} fills", format::grouped(f64::from(fills), 0)))
}

/// What a print, or a level, is worth, in four figures: `7.151B`,
/// `72.84M`, `728.4K`, `950`. No currency is named: it is each market's
/// quote currency.
pub(super) fn value_text(value: f64) -> String {
    let text = format::compact_usd(value);
    match text.strip_prefix('$') {
        Some(figure) => figure.to_owned(),
        None => text,
    }
}

/// A price with its thousands apart, fewer decimals the larger it is.
pub(super) fn price_text(price: f64) -> String {
    format::grouped(price, format::price_places(price))
}

/// How long after an order's last fill, in milliseconds, another of its
/// fills still joins it.
const ORDER_SPAN_MS: f64 = 2_000.0;
/// The orders a market's reader remembers: those a fill may still join, and
/// those a lower minimum brings back.
const REMEMBERED: usize = 200;

/// One large print, and its market: every fill of one order added up, where
/// the venue says which order a fill is of ([`Trade::order`]); one fill
/// where it does not, and one slice of a TWAP.
#[derive(Clone, Debug)]
pub(super) struct Print {
    /// The market's slot in the session (what keys the row with the
    /// print's sequence: two markets' prints never share a key).
    slot: u64,
    /// The feed's number of its first fill.
    sequence: u64,
    /// Its number among the prints the tape kept, in the order it kept
    /// them: what tells the ones a paused list has not shown yet.
    arrival: u64,
    pub market: Rc<MarketSelection>,
    /// Which side took liquidity.
    pub side: Side,
    /// When its first fill printed, in Unix milliseconds.
    pub at: f64,
    /// What it printed at: its fills' average, by their size. `None` when its
    /// venue gave none of them a price.
    pub price: Option<f64>,
    /// How much traded, in the market's base currency.
    pub amount: f64,
    /// What it is worth ([`notional`]).
    pub notional: f64,
    /// How many fills it is.
    pub fills: u32,
    /// Who took liquidity, where the venue says.
    pub taker: Option<Party>,
    /// Whether it is a slice of a TWAP.
    pub twap: bool,
}

impl Print {
    /// What tells its row from the others. A print grows with the fills of
    /// its order, and its row is made again for each number of them.
    pub fn key(&self) -> (u64, u64, u32) {
        (self.slot, self.sequence, self.fills)
    }

    /// Whether `other` is the same print, with whatever fills.
    fn is(&self, other: &Self) -> bool {
        (self.slot, self.sequence) == (other.slot, other.sequence)
    }
}

/// The same print, with the same fills.
impl PartialEq for Print {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

/// An order as its fills are added up.
#[derive(Debug)]
struct Order {
    print: Print,
    /// What tells its fills; `None` for a print that is never added to.
    id: Option<OrderId>,
    /// When its newest fill printed.
    last: f64,
    /// How much of its amount came with a price, which its average is of.
    priced: f64,
    /// Whether it was worth the alert already: it is told of once.
    told: bool,
}

impl Order {
    /// The order `row` is the first fill of.
    fn of(slot: u64, market: &Rc<MarketSelection>, row: &TradeRow) -> Self {
        let trade = &row.trade;
        Self {
            print: Print {
                slot,
                sequence: row.sequence,
                arrival: 0,
                market: market.clone(),
                side: trade.side,
                at: trade.timestamp,
                price: trade.price,
                amount: trade.amount,
                notional: notional(trade),
                fills: 1,
                taker: trade.taker(),
                twap: trade.twap,
            },
            id: trade.order,
            last: trade.timestamp,
            priced: trade.price.map_or(0.0, |_| trade.amount),
            told: false,
        }
    }

    /// Whether `trade` is another fill of it: of the same order, by the same
    /// trader on the same side (one transaction can bring several orders),
    /// not long after the last.
    fn takes(&self, trade: &Trade) -> bool {
        self.id.is_some()
            && self.id == trade.order
            && self.print.side == trade.side
            && self.print.taker == trade.taker()
            && (trade.timestamp - self.last).abs() <= ORDER_SPAN_MS
    }

    fn add(&mut self, trade: &Trade) {
        let print = &mut self.print;
        if let Some(price) = trade.price {
            let priced = self.priced + trade.amount;
            print.price = Some(match print.price {
                Some(average) if priced > 0.0 => {
                    (average * self.priced + price * trade.amount) / priced
                }
                Some(average) => average,
                None => price,
            });
            self.priced = priced;
        }
        print.amount += trade.amount;
        print.notional += notional(trade);
        print.fills += 1;
        self.last = self.last.max(trade.timestamp);
    }
}

/// How one market's prints are read: what they are worth to be kept, and
/// to be told of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rule {
    /// The least a print is worth to be kept.
    pub min: u32,
    /// What a print is worth to be told of through the notifications, never
    /// under `min`; `None` while there is no alert.
    pub alert: Option<u32>,
}

/// Where the reading of one market's feed stands.
#[derive(Debug)]
pub(super) struct Reader {
    /// The market's slot in the session.
    slot: u64,
    /// The number of the first of its feed's prints not read yet.
    next: u64,
    /// When the newest print read so far printed; `None` until the feed
    /// brought one. It is what tells a live print from the ones a feed
    /// starts with: see [`Tape::read`].
    newest: Option<f64>,
    /// The newest orders read, whatever they are worth, oldest first.
    orders: VecDeque<Order>,
}

impl Reader {
    pub fn new(slot: u64) -> Self {
        Self {
            slot,
            next: 0,
            newest: None,
            orders: VecDeque::new(),
        }
    }

    /// Adds `row` to its order, or as a new one; the order as it stands then.
    fn add(&mut self, market: &Rc<MarketSelection>, row: &TradeRow) -> &mut Order {
        let at = match self
            .orders
            .iter()
            .rposition(|order| order.takes(&row.trade))
        {
            Some(at) => {
                self.orders[at].add(&row.trade);
                at
            }
            None => {
                if self.orders.len() >= REMEMBERED {
                    self.orders.pop_front();
                }
                self.orders.push_back(Order::of(self.slot, market, row));
                self.orders.len() - 1
            }
        };
        &mut self.orders[at]
    }
}

/// What a refresh makes of the tape.
#[derive(Debug, PartialEq)]
pub(super) struct Frame {
    /// The list, newest first; `None` while it is paused: it stays as it
    /// is.
    pub rows: Option<Vec<Print>>,
    /// The prints kept that a paused list has not shown yet.
    pub waiting: usize,
}

/// The large prints a session keeps, oldest first: the newest
/// [`MAX_SHOWN`] that were worth their market's minimum.
#[derive(Default)]
pub(super) struct Tape {
    prints: Vec<Print>,
    /// How many prints it has kept so far.
    arrivals: u64,
    /// The arrival of the last print a list was made with.
    shown_to: u64,
    /// The wallets whose prints alone are kept; `None` keeps everybody's.
    followed: Option<Rc<Followed>>,
}

impl Tape {
    /// Keeps the prints of `followed` alone from now on (`None`:
    /// everybody's). [`Self::refilter`] and [`Self::rescan`] bring what is
    /// kept in line with it.
    pub fn follow(&mut self, followed: Option<Rc<Followed>>) {
        self.followed = followed;
    }

    /// Whether `print` is kept, in a market whose minimum is `min`.
    fn wants(&self, print: &Print, min: u32) -> bool {
        print.notional >= f64::from(min)
            && self
                .followed
                .as_ref()
                .is_none_or(|followed| print.taker.is_some_and(|taker| followed.has(taker)))
    }

    /// Reads the prints of `rows` (a feed's) that `reader` has not read, the
    /// fills of one order added up: keeps the orders worth `rule.min` or
    /// more as `market`'s, and answers with those a live fill made worth
    /// `rule.alert` or more, each once however it grows afterwards.
    ///
    /// A feed starts with prints that are no news: what another widget's
    /// lease already held, and its snapshot of the market's recent prints,
    /// which can arrive after the first live ones and only adds the prints
    /// older than those. So nothing of the first read that brings prints
    /// is live, and after it a print is live when it printed no earlier
    /// than [`LATE_MS`] before the newest read until then. Nor is one the
    /// feed fetched to fill a cut in its stream, however long ago it
    /// printed. No clock is asked: an exchange's and this machine's need not agree.
    pub fn read<'a>(
        &mut self,
        reader: &mut Reader,
        market: &Rc<MarketSelection>,
        rows: impl IntoIterator<Item = &'a Rc<TradeRow>>,
        rule: Rule,
    ) -> Vec<Print> {
        let (from, floor) = (reader.next, reader.newest);
        let mut loud = Vec::new();
        for row in rows {
            if row.sequence < from {
                continue;
            }
            reader.next = reader.next.max(row.sequence + 1);
            let at = row.trade.timestamp;
            reader.newest = Some(reader.newest.map_or(at, |newest| newest.max(at)));
            let order = reader.add(market, row);
            if !self.wants(&order.print, rule.min) {
                continue;
            }
            let worth = order.print.notional;
            if !order.told && rule.alert.is_some_and(|level| worth >= f64::from(level)) {
                order.told = true;
                if row.live && floor.is_some_and(|floor| at >= floor - LATE_MS) {
                    loud.push(order.print.clone());
                }
            }
            self.put(&order.print);
        }
        self.cap();
        // As they stand once everything there is was read: an order is told
        // of whole when its fills came together.
        for print in &mut loud {
            if let Some(order) = reader.orders.iter().find(|order| order.print.is(print)) {
                print.clone_from(&order.print);
            }
        }
        loud
    }

    /// Keeps the orders `reader` remembers that are worth `min` or more now,
    /// unless they are kept: what a lower minimum, or another wallet
    /// followed, lets in. None of them is news.
    pub fn rescan(&mut self, reader: &Reader, min: u32) {
        for order in &reader.orders {
            if self.wants(&order.print, min) {
                self.put(&order.print);
            }
        }
        self.cap();
    }

    /// Lets go of the prints that are not kept any more: those worth less
    /// than their market's minimum now, those of wallets not followed, and
    /// those of markets no longer watched. `min_of` answers a slot with its
    /// market's minimum, or `None` when it is not watched.
    pub fn refilter(&mut self, min_of: impl Fn(u64) -> Option<u32>) {
        let mut prints = std::mem::take(&mut self.prints);
        prints.retain(|print| min_of(print.slot).is_some_and(|min| self.wants(print, min)));
        self.prints = prints;
    }

    /// What a refresh shows. A list that is not `paused` is made of every
    /// print kept, newest first; a paused one stays, and the prints kept
    /// since it was made wait for it.
    pub fn frame(&mut self, paused: bool) -> Frame {
        if paused {
            let seen = self.shown_to;
            return Frame {
                rows: None,
                waiting: self
                    .prints
                    .iter()
                    .filter(|print| print.arrival > seen)
                    .count(),
            };
        }
        self.shown_to = self.arrivals;
        Frame {
            rows: Some(self.prints.iter().rev().cloned().collect()),
            waiting: 0,
        }
    }

    /// Keeps `print` where it printed, or in place of itself with fewer
    /// fills, which stays where it is and is no new arrival.
    fn put(&mut self, print: &Print) {
        if let Some(kept) = self.prints.iter_mut().rfind(|kept| kept.is(print)) {
            let arrival = kept.arrival;
            kept.clone_from(print);
            kept.arrival = arrival;
            return;
        }
        self.arrivals += 1;
        let mut print = print.clone();
        print.arrival = self.arrivals;
        // In time order; a live print almost always goes at the end.
        let at = self
            .prints
            .iter()
            .rposition(|kept| kept.at <= print.at)
            .map_or(0, |before| before + 1);
        self.prints.insert(at, print);
    }

    /// Lets go of the oldest beyond [`MAX_SHOWN`].
    fn cap(&mut self) {
        let over = self.prints.len().saturating_sub(MAX_SHOWN);
        self.prints.drain(..over);
    }
}

/// What the prints of one read that are worth the alert tell the user:
/// the largest of them, whose it was where that is known (`called` says who
/// a trader is), and how many came with it. One notification a
/// read, however many prints a busy moment brings.
pub(super) fn notice(
    loud: &[Print],
    rule: Rule,
    called: impl FnOnce(Party) -> String,
) -> Option<Notice> {
    let largest = loud
        .iter()
        .max_by(|a, b| a.notional.total_cmp(&b.notional))?;
    let (side, verb) = match largest.side {
        Side::Buy => ("buy", "bought"),
        Side::Sell => ("sell", "sold"),
    };
    let worth = value_text(largest.notional);
    let by = largest
        .taker
        .map_or_else(String::new, |taker| format!(" by {}", called(taker)));
    let fills = fills_text(largest.fills).map_or_else(String::new, |fills| format!(" in {fills}"));
    let mut body = format!(
        "{}: {} {verb}{by} at {}{fills}, worth {worth}.",
        market_name(&largest.market),
        format::quantity(largest.amount),
        print_price_text(largest.price),
    );
    let more = loud.len() - 1;
    if more > 0 {
        let level = rule.alert.map(level_label).unwrap_or_default();
        let prints = if more == 1 { "print" } else { "prints" };
        body.push_str(&format!(
            " {more} more {prints} of {level} or more came with it."
        ));
    }
    Some(
        Notice::new(
            Level::Warning,
            format!("{} {side} of {worth}", largest.market.symbol),
        )
        .body(body)
        .origin(ORIGIN),
    )
}

/// Whether `market`'s exchange streams the trades of its product, as far
/// as `capabilities` say: only an explicit denial says it does not.
pub(super) fn streams(capabilities: &Capabilities, market: &MarketSelection) -> bool {
    Requirement::realtime(Channel::Trades).availability(
        capabilities,
        &market.exchange,
        market.kind.product(),
    ) != Availability::Unsupported
}

/// One market the settings watch, as the session takes it.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    market: MarketSelection,
    rule: Rule,
    /// Its exchange does not stream its trades: it gets no feed.
    denied: bool,
}

/// How `watched`'s prints are read under `settings`: worth its own
/// minimum, or the tape's, to be kept, and the alert to be told of, which
/// is never under what keeps them.
pub(super) fn rule_of(settings: &WhaleTapeSettings, watched: &Watched) -> Rule {
    let min = watched.minimum().unwrap_or(settings.minimum());
    Rule {
        min,
        alert: settings.alert().map(|alert| alert.max(min)),
    }
}

/// What the settings and the capabilities ask of the session.
#[derive(Clone, Debug, PartialEq)]
struct Plan {
    markets: Vec<Wanted>,
    /// The capabilities have not answered yet: no market is read until
    /// they have, so a topic an exchange does not have is never asked for.
    /// (Capabilities that could not be read deny nothing.)
    pending: bool,
}

impl Plan {
    /// `settings`' markets, each with its rule, and whether `capabilities`
    /// (`None` until they are read) deny its trades; `pending` while they
    /// have not answered at all.
    fn of(
        settings: &WhaleTapeSettings,
        capabilities: Option<&Capabilities>,
        pending: bool,
    ) -> Self {
        let markets = settings
            .watched()
            .into_iter()
            .map(|watched| Wanted {
                rule: rule_of(settings, &watched),
                denied: capabilities
                    .is_some_and(|capabilities| !streams(capabilities, watched.market())),
                market: watched.into_market(),
            })
            .collect();
        Self { markets, pending }
    }

    /// The markets to read now.
    fn streaming(&self) -> impl Iterator<Item = &Wanted> {
        self.markets
            .iter()
            .filter(|wanted| !self.pending && !wanted.denied)
    }
}

/// How the feeds stand.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Status {
    /// Some market has had no snapshot and no print yet.
    pub loading: bool,
    /// The markets whose topic the server refused.
    pub failed: Vec<Rc<MarketSelection>>,
}

/// One market the session reads (held by its identity).
struct Source {
    market: Rc<MarketSelection>,
    /// Its lease, held from just after it is made: the lease's `on_change`
    /// reads this source, which is made first.
    feed: RefCell<Option<TradeFeed>>,
    reader: RefCell<Reader>,
    /// How its prints are read now.
    rule: Cell<Rule>,
}

impl Source {
    /// Keeps the large prints among those its feed brought since the last
    /// read, and answers with what there is to tell of them.
    fn read(&self, tape: &RefCell<Tape>, traders: &Traders) -> Option<Notice> {
        let feed = self.feed.borrow();
        let feed = feed.as_ref()?;
        let rule = self.rule.get();
        let loud = feed.with_rows(|rows| {
            tape.borrow_mut()
                .read(&mut self.reader.borrow_mut(), &self.market, rows, rule)
        });
        untracked(|| notice(&loud, rule, |taker| traders.called(taker).text))
    }

    /// Keeps what it remembers of the prints its rule lets in now.
    fn rescan(&self, tape: &RefCell<Tape>) {
        tape.borrow_mut()
            .rescan(&self.reader.borrow(), self.rule.get().min);
    }

    fn loading(&self) -> bool {
        self.feed.borrow().as_ref().is_some_and(TradeFeed::loading)
    }

    fn failed(&self) -> bool {
        self.feed.borrow().as_ref().is_some_and(TradeFeed::failed)
    }
}

/// A tape's session state: what its view shows (its leases, the prints
/// kept and its settings live in the effects `new` starts).
pub(crate) struct Whales {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// The prints the list shows, newest first, updated while the widget
    /// is visible and not paused.
    pub(super) rows: Signal<Shared<Vec<Print>>>,
    /// The prints a paused list has not shown yet.
    pub(super) waiting: Signal<usize>,
    /// How the feeds stand, updated while the widget is visible.
    pub(super) status: Signal<Status>,
    /// The markets watched whose exchange does not stream their trades.
    pub(super) unsupported: Memo<Vec<Rc<MarketSelection>>>,
    /// Whether the list is paused: the view sets it while the pointer is
    /// over the prints. A paused list stays as it is, and catches up when
    /// it is paused no more.
    pub(super) paused: Signal<bool>,
    /// Who the prints are of.
    pub(super) traders: Rc<Traders>,
}

impl Whales {
    /// A tape following `settings`, the session's copy of the tab's, which
    /// tells `center` of the prints worth the alert (nobody, where there is
    /// no center: a widget rendered on its own).
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        portfolio: Portfolio,
        center: Option<Notifications>,
        settings: Signal<WhaleTapeSettings>,
    ) -> Self {
        let venues = computed(move || {
            settings.with(|settings| {
                let mut venues: Vec<String> = Vec::new();
                for watched in settings.watched() {
                    let exchange = watched.into_market().exchange;
                    if !venues.contains(&exchange) {
                        venues.push(exchange);
                    }
                }
                venues
            })
        });
        let traders = Rc::new(Traders::new(scope, portfolio, venues));
        let followed = traders.followed;
        // The wallets whose prints alone are wanted, while they are.
        let only = computed(move || {
            settings
                .with(WhaleTapeSettings::followed_only)
                .then(|| followed.get())
        });
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let rows = signal(Shared::new(Vec::new()));
        let waiting = signal(0_usize);
        let status = signal(Status {
            loading: true,
            ..Status::default()
        });
        let paused = signal(false);
        let watched: Rc<Keyed<MarketKey, Rc<Source>>> = Rc::default();
        let tape: Rc<RefCell<Tape>> = Rc::default();
        // Prints arrived (or the settings changed) since the view's rows
        // were made.
        let dirty = Rc::new(Cell::new(true));
        // The settings changed since then: the next rows are made paused or
        // not, since what they ask shows at once.
        let forced = Rc::new(Cell::new(true));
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
        // What a read came to: the user is told of the prints worth the
        // alert, shown or not, and the view has rows to make.
        let heard: Rc<dyn Fn(Option<Notice>)> = {
            let mark = mark.clone();
            Rc::new(move |told| {
                if let (Some(center), Some(told)) = (center, told) {
                    center.post(told);
                }
                mark();
            })
        };

        // The feeds follow the markets the settings watch, as far as the
        // capabilities let them. The capabilities are refetched every few
        // minutes; the same answer changes nothing.
        let plan = computed(move || {
            let (capabilities, pending) = found.with(|state| {
                (
                    state.data.clone(),
                    state.data.is_none() && state.error.is_none(),
                )
            });
            settings.with(|settings| Plan::of(settings, capabilities.as_deref(), pending))
        });
        let pending = computed(move || plan.with(|plan| plan.pending));
        let unsupported = computed(move || {
            plan.with(|plan| {
                plan.markets
                    .iter()
                    .filter(|wanted| wanted.denied)
                    .map(|wanted| Rc::new(wanted.market.clone()))
                    .collect::<Vec<_>>()
            })
        });
        {
            let (watched, tape, forced, mark) =
                (watched.clone(), tape.clone(), forced.clone(), mark.clone());
            let traders = traders.clone();
            let next_slot = Cell::new(0_u64);
            effect(move || {
                let (plan, only) = (plan.get(), only.get());
                tape.borrow_mut().follow(only);
                untracked(|| {
                    follow_markets(
                        &ferris, &watched, &plan, &tape, &traders, &heard, &next_slot,
                    );
                });
                forced.set(true);
                mark();
            });
        }

        scope.while_visible(move || {
            // Nothing points at a tape that was hidden.
            if paused.get_untracked() {
                paused.set(false);
            }
            let refresh: Rc<dyn Fn()> = {
                let (watched, tape, dirty, forced) =
                    (watched.clone(), tape.clone(), dirty.clone(), forced.clone());
                Rc::new(move || {
                    dirty.set(false);
                    let forced = forced.replace(false);
                    let hold = paused.get_untracked() && !forced;
                    let (frame, next_status) = watched.with(|held| {
                        let sources = held.iter().map(|(_, source)| source);
                        let next_status = Status {
                            loading: pending.get_untracked()
                                || sources.clone().any(|source| source.loading()),
                            failed: sources
                                .filter(|source| source.failed())
                                .map(|source| source.market.clone())
                                .collect(),
                        };
                        (tape.borrow_mut().frame(hold), next_status)
                    });
                    // Only what changed: a frame with nothing new sets
                    // nothing.
                    batch(|| {
                        if let Some(next_rows) = frame.rows
                            && rows.with_untracked(|rows| *rows.0 != next_rows)
                        {
                            rows.try_set(Shared::new(next_rows));
                        }
                        if waiting.get_untracked() != frame.waiting {
                            waiting.try_set(frame.waiting);
                        }
                        if status.with_untracked(|status| *status != next_status) {
                            status.try_set(next_status);
                        }
                    });
                })
            };
            refresh();
            {
                let dirty = dirty.clone();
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
            // A list paused no more catches up at once.
            let mark = mark.clone();
            effect(move || {
                if !paused.get() {
                    mark();
                }
            });
        });

        Self {
            _discovery: discovery,
            rows,
            waiting,
            status,
            unsupported,
            paused,
            traders,
        }
    }
}

/// Keeps one feed lease per market of `plan` whose trades stream, in their
/// order: a market already read keeps its lease (and its slot, and its
/// prints) and takes its rule, a new one gets a lease that reads its prints
/// on each change, and the rest are let go with what they brought. Then the
/// prints kept are brought in line with the rules and the wallets followed:
/// those not wanted now go, and those remembered that are wanted now come.
///
/// A feed's `on_change` runs in the socket's callback. It keeps the large
/// prints among the new ones there, hidden or not: a feed holds its newest
/// prints only, so what is not read as it arrives is gone on a busy
/// market, and an alert is for a tape nobody is looking at. What the view
/// shows is made of them once a frame.
fn follow_markets(
    ferris: &Ferris,
    watched: &Keyed<MarketKey, Rc<Source>>,
    plan: &Plan,
    tape: &Rc<RefCell<Tape>>,
    traders: &Rc<Traders>,
    heard: &Rc<dyn Fn(Option<Notice>)>,
    next_slot: &Cell<u64>,
) {
    watched.follow(
        plan.streaming()
            .map(|wanted| (wanted.market.identity(), wanted)),
        |source, wanted| {
            source.rule.set(wanted.rule);
            true
        },
        |wanted| {
            let slot = next_slot.get();
            next_slot.set(slot + 1);
            let source = Rc::new(Source {
                market: Rc::new(wanted.market.clone()),
                feed: RefCell::new(None),
                reader: RefCell::new(Reader::new(slot)),
                rule: Cell::new(wanted.rule),
            });
            let feed = ferris.trades(&wanted.market, {
                let (source, tape, heard) = (Rc::downgrade(&source), tape.clone(), heard.clone());
                let traders = traders.clone();
                move || {
                    heard(
                        source
                            .upgrade()
                            .and_then(|source| source.read(&tape, &traders)),
                    )
                }
            });
            *source.feed.borrow_mut() = Some(feed);
            // What a feed another widget started already holds: no news.
            source.read(tape, traders);
            source
        },
    );
    let rules: Vec<(u64, u32)> = watched.with(|held| {
        held.iter()
            .map(|(_, source)| (source.reader.borrow().slot, source.rule.get().min))
            .collect()
    });
    tape.borrow_mut().refilter(|slot| {
        rules
            .iter()
            .find(|(watched, _)| *watched == slot)
            .map(|(_, min)| *min)
    });
    watched.with(|held| {
        for (_, source) in held {
            source.rescan(tape);
        }
    });
}
