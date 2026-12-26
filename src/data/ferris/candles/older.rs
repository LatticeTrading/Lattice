//! The bars older than a feed's oldest: asked for in pieces, several at
//! once, as far back as its leases want them ([`Older`], [`pursue`]).
//!
//! A lease says how many more slots it has room for
//! ([`CandleFeed::want_older`](super::CandleFeed::want_older)), again at each
//! change; the feed goes back to the furthest any of them wants, never past
//! what it can keep, and drops the pieces nobody wants any more. A piece is
//! as many bars as one reply of the venue holds
//! ([`Venue::candles_per_reply`], less where a reply showed so), and at
//! least [`PIECE`] of them.
//!
//! The pieces follow each other without a gap, the newest first, and land in
//! any order; one shows once every newer one does ([`Older::landed`]), so
//! what shows never has a hole, and a view looking at a bar stays on it. A
//! piece that failed is asked for again, backing off, and at once when the
//! stream comes back.
//!
//! The venue has no more once a piece came empty and so did every one asked
//! for before it: one of them alone may have been a quiet time.
//!
//! How many go out at once is their exchange's lane's to say
//! ([`Lanes`](crate::data::net::Lanes)), over all charts. They wait for the
//! newest bars of any chart of the exchange, and for a feed's own first
//! history and the rest of its lookback.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{Bars, Candle, Feed, MAX_CANDLES, Missing, RETRY_CUT, RETRY_STREAMING, State, fetch};
use crate::data::{
    ferris::Venue,
    net::{Lanes, TaskHandle, backoff},
};

/// The fewest bars a piece asks for, however few are wanted (the old
/// `HISTORICAL_PAGE_SIZE`): enough that a quiet hour is not taken for the
/// venue's first bar, nor a slow drag asks bar by bar.
pub(super) const PIECE: usize = 500;
/// The pieces of one feed on their way at once.
const AT_ONCE: usize = 4;

/// What asking for old bars learned, over all feeds, and what they go out by.
#[derive(Default)]
pub(in crate::data::ferris) struct History {
    pub(super) lanes: Lanes,
    /// The bars a reply of an exchange holds, where one held fewer than its
    /// venue's record says.
    holds: RefCell<HashMap<String, usize>>,
}

impl History {
    fn per_reply(&self, exchange: &str) -> usize {
        let known = Venue::of(exchange).candles_per_reply as usize;
        let seen = self.holds.borrow().get(exchange).copied();
        seen.map_or(known, |seen| seen.min(known)).max(1)
    }

    /// A reply stopped after `bars` with more to come.
    pub(super) fn held(&self, exchange: &str, bars: usize) {
        let mut holds = self.holds.borrow_mut();
        let most = holds.entry(exchange.to_owned()).or_default();
        *most = bars.max(*most);
    }
}

/// One piece: the bars from `since` to `until` (Unix seconds).
struct Piece {
    number: u64,
    since: f64,
    until: f64,
    /// Its bars, once it landed; it shows when every newer piece does.
    bars: Option<Vec<Candle>>,
    /// It failed, and waits to be asked for again.
    waiting: bool,
    task: Option<TaskHandle>,
}

/// The pieces a feed asks for before its oldest bar.
#[derive(Default)]
pub(super) struct Older {
    /// Newest first, each ending where the one before it begins.
    pieces: VecDeque<Piece>,
    /// Where the pieces that came empty reached back to, while an older one
    /// may still bring something.
    reached: Option<f64>,
    exhausted: bool,
    /// How many pieces there were so far.
    numbered: u64,
}

impl Older {
    /// A piece is on its way (not waiting after a failure).
    pub(super) fn asking(&self) -> bool {
        self.pieces
            .iter()
            .any(|piece| piece.bars.is_none() && !piece.waiting)
    }

    /// Lets the pieces go that hold nothing from `goal` on, but those a
    /// landed one waits for. Given back to be dropped outside the state.
    fn unwanted(&mut self, goal: f64) -> Vec<Piece> {
        let kept = self.pieces.iter().rposition(|piece| {
            piece.until >= goal || piece.bars.as_ref().is_some_and(|bars| !bars.is_empty())
        });
        self.pieces
            .drain(kept.map_or(0, |kept| kept + 1)..)
            .collect()
    }

    /// The feed holds all it can, or its oldest bars went: nothing joins on.
    pub(super) fn abandon(&mut self) {
        self.pieces.clear();
        self.reached = None;
    }

    /// The range of the next piece to ask for, to have the bars from `goal`
    /// on: `oldest` is the oldest bar kept, `room` how many more can be, a
    /// reply holds `per_reply`.
    fn next(
        &self,
        goal: f64,
        oldest: f64,
        room: usize,
        per_reply: usize,
        step: f64,
    ) -> Option<(f64, f64)> {
        let out = self.pieces.iter().filter(|piece| piece.bars.is_none());
        let empty = |piece: &Piece| piece.bars.as_ref().is_some_and(Vec::is_empty);
        // An empty piece may be the venue's end: those already asked for say.
        if self.exhausted
            || self.reached.is_some()
            || self.pieces.iter().any(empty)
            || out.count() >= AT_ONCE
        {
            return None;
        }
        let from = self.pieces.back().map_or(oldest, |piece| piece.since);
        // What the pieces on their way will take of the room.
        let taken = ((oldest - from) / step).round().max(0.0) as usize;
        let left = room.saturating_sub(taken);
        if goal >= from || left == 0 {
            return None;
        }
        let wanted = ((from - goal) / step).ceil() as usize;
        let most = per_reply.min(left);
        let bars = wanted.max(PIECE).min(most);
        let since = from - bars as f64 * step;
        Some((since, from - 1.0))
    }

    fn add(&mut self, since: f64, until: f64) -> u64 {
        self.numbered += 1;
        self.pieces.push_back(Piece {
            number: self.numbered,
            since,
            until,
            bars: None,
            waiting: false,
            task: None,
        });
        self.numbered
    }

    fn piece(&mut self, number: u64) -> Option<&mut Piece> {
        self.pieces.iter_mut().find(|piece| piece.number == number)
    }

    /// Piece `number` brought `bars`: those that now show, oldest first,
    /// every newer piece having landed.
    fn landed(&mut self, number: u64, bars: Vec<Candle>) -> Vec<Candle> {
        if let Some(piece) = self.piece(number) {
            piece.bars = Some(bars);
        }
        let mut shown: Vec<Vec<Candle>> = Vec::new();
        while let Some(front) = self.pieces.pop_front() {
            let Some(bars) = front.bars else {
                self.pieces.push_front(front);
                break;
            };
            self.reached = bars.is_empty().then_some(front.since);
            shown.push(bars);
        }
        if self.pieces.is_empty() && self.reached.take().is_some() {
            self.exhausted = true;
        }
        shown.into_iter().rev().flatten().collect()
    }
}

impl Bars {
    /// The oldest bar any lease wants (Unix seconds), infinity for none.
    fn goal(&self) -> f64 {
        let mut wants = self.wants.borrow_mut();
        wants.retain(|want| want.strong_count() > 0);
        let wants = wants.iter().filter_map(std::rc::Weak::upgrade);
        wants.map(|want| want.get()).fold(f64::INFINITY, f64::min)
    }
}

impl State {
    /// Whether what is newer than its oldest bar is there, so that older
    /// ones may join on.
    fn takes_older(&self) -> bool {
        self.wanted && !self.denied && !self.loading && self.recent.is_none() && self.rest.is_none()
    }
}

/// Asks for the older bars `feed`'s leases want, as many pieces as may be on
/// their way, and lets those go that none wants any more.
pub(super) fn pursue(feed: &Rc<Feed>) {
    let bars = feed.state();
    let goal = bars.goal();
    let step = bars.timeframe.seconds();
    let per_reply = bars.ferris.history.per_reply(&bars.market.exchange);
    let unwanted = bars.state.borrow_mut().older.unwanted(goal);
    drop(unwanted);
    loop {
        let (number, since, until) = {
            let mut state = bars.state.borrow_mut();
            let Some(oldest) = state.candles.first().map(|bar| bar.time) else {
                return;
            };
            if !state.takes_older() {
                return;
            }
            let room = MAX_CANDLES.saturating_sub(state.candles.len());
            let next = state.older.next(goal, oldest, room, per_reply, step);
            let Some((since, until)) = next else {
                return;
            };
            (state.older.add(since, until), since, until)
        };
        ask(feed, number, since, until);
    }
}

/// The stream is back: the pieces that wait to be asked for again are now.
pub(super) fn resume(feed: &Rc<Feed>) {
    let waiting: Vec<_> = {
        let mut state = feed.state().state.borrow_mut();
        let waiting = state.older.pieces.iter_mut().filter(|piece| piece.waiting);
        waiting
            .map(|piece| {
                piece.waiting = false;
                (piece.number, piece.since, piece.until)
            })
            .collect()
    };
    for (number, since, until) in waiting {
        ask(feed, number, since, until);
    }
    pursue(feed);
}

/// Asks for piece `number` until it has every bar the venue gives from
/// `since` to `until`.
fn ask(feed: &Rc<Feed>, number: u64, since: f64, until: f64) {
    let bars = feed.state();
    let weak = Rc::downgrade(feed);
    let (ferris, market) = (bars.ferris.clone(), bars.market.clone());
    let (timeframe, label) = (bars.timeframe, bars.label());
    let place = {
        let state = bars.state.borrow();
        let pieces = state.older.pieces.iter();
        pieces.take_while(|piece| piece.number != number).count()
    };
    let task = TaskHandle::spawn(async move {
        let step = timeframe.seconds();
        let (mut from, mut got, mut failures) = (since, Vec::new(), 0);
        // The bars of the last reply, which stopped short of the end.
        let mut short = None;
        loop {
            let pass = ferris.history.lanes.enter(&market.exchange, place).await;
            let reply = fetch(&ferris, &market, timeframe, from, until, &label).await;
            let missing = match reply {
                Ok(reply) => {
                    pass.answered();
                    failures = 0;
                    // More came after it: it was all a reply holds.
                    if let Some(held) = short.filter(|_| !reply.is_empty()) {
                        ferris.history.held(&market.exchange, held);
                    }
                    short = Some(reply.len());
                    let newest = reply.last().map(|bar: &Candle| bar.time);
                    got.extend(reply);
                    match newest.filter(|newest| *newest < until - 3.0 * step) {
                        Some(newest) => {
                            from = newest + step;
                            continue;
                        }
                        None => break,
                    }
                }
                Err(missing) => {
                    drop(pass);
                    missing
                }
            };
            failures += 1;
            let wait = {
                let Some(feed) = weak.upgrade() else {
                    return;
                };
                let mut state = feed.state().state.borrow_mut();
                let blip = matches!(missing, Missing::Failed { outage: true });
                let cap = if blip && state.streaming {
                    RETRY_STREAMING
                } else {
                    RETRY_CUT
                };
                if let Some(piece) = state.older.piece(number) {
                    piece.waiting = true;
                }
                drop(state);
                feed.notify();
                backoff(failures, cap)
            };
            timer(wait).await;
            let Some(feed) = weak.upgrade() else {
                return;
            };
            if let Some(piece) = feed.state().state.borrow_mut().older.piece(number) {
                piece.waiting = false;
            }
            feed.notify();
        }
        let Some(feed) = weak.upgrade() else {
            return;
        };
        {
            let mut state = feed.state().state.borrow_mut();
            let shown = state.older.landed(number, got);
            state.fill(shown, false);
        }
        pursue(&feed);
        feed.notify();
    });
    let ended = {
        let mut state = bars.state.borrow_mut();
        match state.older.piece(number) {
            Some(piece) => piece.task.replace(task),
            None => Some(task),
        }
    };
    drop(ended);
}

/// What a lease wants: the oldest bar (Unix seconds), infinity for none.
pub(super) type Want = Rc<Cell<f64>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(from: i64, to: i64) -> Vec<Candle> {
        let bar = |at: i64| Candle {
            time: at as f64,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: None,
        };
        (from..=to).map(bar).collect()
    }

    /// The pieces for the bars from `goal` on, of a venue that gives
    /// `per_reply`, before a bar at 0 with room for `room`; bars are a
    /// second long.
    fn asked(goal: f64, room: usize, per_reply: usize) -> (Older, Vec<(f64, f64)>) {
        let mut older = Older::default();
        let mut ranges = Vec::new();
        while let Some((since, until)) = older.next(goal, 0.0, room, per_reply, 1.0) {
            older.add(since, until);
            ranges.push((since, until));
        }
        (older, ranges)
    }

    fn times(bars: &[Candle]) -> Vec<f64> {
        bars.iter().map(|bar| bar.time).collect()
    }

    #[test]
    fn what_is_wanted_is_cut_into_pieces_a_reply_holds() {
        let (_, ranges) = asked(-2_400.0, MAX_CANDLES, 1_000);
        // The last one is no smaller than a piece is worth asking for.
        assert_eq!(
            ranges,
            [(-1_000.0, -1.0), (-2_000.0, -1_001.0), (-2_500.0, -2_001.0)]
        );
        // Four at once, of whatever size the venue gives.
        let (_, ranges) = asked(-20_000.0, MAX_CANDLES, 200);
        assert_eq!(ranges.len(), AT_ONCE);
        assert_eq!(ranges[3], (-800.0, -601.0));
        // Never more than can be kept, and nothing for nothing.
        assert_eq!(asked(-9_000.0, 1_200, 1_000).1[1], (-1_200.0, -1_001.0));
        assert!(asked(-9_000.0, 0, 1_000).1.is_empty());
        assert!(asked(f64::INFINITY, MAX_CANDLES, 1_000).1.is_empty());
    }

    #[test]
    fn bars_older_than_a_hole_wait_until_it_is_filled() {
        let (mut older, _) = asked(-3_000.0, MAX_CANDLES, 1_000);
        assert!(older.landed(3, bars(-3_000, -2_001)).is_empty());
        assert_eq!(older.landed(1, bars(-1_000, -1)), bars(-1_000, -1));
        assert!(older.asking());
        let shown = older.landed(2, bars(-2_000, -1_001));
        assert_eq!(times(&shown), times(&bars(-3_000, -1_001)));
        assert!(!older.asking() && !older.exhausted);
    }

    #[test]
    fn the_venue_has_no_more_once_every_piece_asked_for_is_empty() {
        // A quiet time, with older bars before it.
        let (mut older, _) = asked(-3_000.0, MAX_CANDLES, 1_000);
        assert!(older.landed(1, Vec::new()).is_empty());
        // Nothing more is asked for until the others say.
        assert_eq!(older.next(-9_000.0, 0.0, MAX_CANDLES, 1_000, 1.0), None);
        assert_eq!(older.landed(2, bars(-2_000, -1_990)).len(), 11);
        assert!(older.landed(3, Vec::new()).is_empty());
        assert!(older.exhausted);
        assert_eq!(
            older.next(-9_000.0, -2_000.0, MAX_CANDLES, 1_000, 1.0),
            None
        );
    }

    #[test]
    fn pieces_nobody_wants_any_more_go_unless_a_landed_one_waits_for_them() {
        let (mut older, _) = asked(-4_000.0, MAX_CANDLES, 1_000);
        assert_eq!(older.unwanted(-1_500.0).len(), 2);
        assert_eq!(older.pieces.len(), 2);
        // The second landed: the first is what it waits for.
        older.landed(2, bars(-2_000, -1_001));
        assert!(older.unwanted(f64::INFINITY).is_empty());
        let (mut older, _) = asked(-4_000.0, MAX_CANDLES, 1_000);
        assert_eq!(older.unwanted(f64::INFINITY).len(), 4);
    }
}
