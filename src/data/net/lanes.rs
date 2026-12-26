//! How many requests for the same kind of thing go out side by side
//! ([`Lanes`]), so that what can wait never keeps an API from what cannot.
//!
//! An API may answer the requests of one lane (an exchange, behind an API
//! that serves many) one after another. Several at once then come no sooner,
//! and whatever else is asked of the lane waits behind them all. So a lane
//! learns from its replies whether they come side by side: one that was
//! asked for behind another and took as long as both waited for it
//! ([`Lane::waits`]). A lane whose requests wait gets one at a time, one
//! whose do not [`WIDEST`], and one not known yet two, which is what tells.
//! A lane that got narrow is tried again now and then.
//!
//! Over all lanes no more than [`MOST`] are out. Those that wait go in order
//! of their place (the first piece of every consumer before the second of
//! any), and none while something urgent is asked of their lane
//! ([`Lanes::urgent`]).

use std::{
    cell::RefCell,
    collections::HashMap,
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
    time::Duration,
};

use nsh_core::time::{Instant, now};

/// The most requests one lane has out at once.
pub(crate) const WIDEST: usize = 4;
/// The most requests out at once over all lanes.
const MOST: usize = 8;
/// How much of the newest reply is in what is known of a lane.
const NEWEST: f64 = 0.3;
/// How much less a narrow lane's requests are thought to wait after each
/// reply that had nothing to wait for: some seven, and it is tried again.
const FORGET: f64 = 0.93;

/// One lane: what is out on it, and what its replies told.
#[derive(Default)]
struct Lane {
    out: usize,
    urgent: usize,
    /// How long a reply takes that nothing of ours is ahead of, in seconds.
    alone: Option<f64>,
    /// How much of the time of each one ahead of it a request waits: 0, side
    /// by side; 1, one after another.
    waits: Option<f64>,
}

impl Lane {
    fn width(&self) -> usize {
        match self.waits {
            Some(waits) if waits < 0.3 => WIDEST,
            None => 2,
            Some(waits) if waits < 0.6 => 2,
            Some(_) => 1,
        }
    }

    /// Takes in a reply that took `took`, `ahead` others having been out when
    /// it was asked for.
    fn answered(&mut self, ahead: usize, took: Duration) {
        let took = took.as_secs_f64();
        let mix = |known: Option<f64>, new: f64| {
            known.map_or(new, |known| known + (new - known) * NEWEST)
        };
        if ahead == 0 {
            self.alone = Some(mix(self.alone, took));
            self.waits = self.waits.map(|waits| waits * FORGET);
        } else if let Some(alone) = self.alone {
            // A reply from a cache may take no time at all.
            let each = (took / alone.max(0.001) - 1.0) / ahead as f64;
            self.waits = Some(mix(self.waits, each.clamp(0.0, 1.0)));
        }
    }
}

/// A request that waits for its turn.
struct Waiting {
    ticket: u64,
    lane: String,
    place: usize,
    waker: Option<Waker>,
}

#[derive(Default)]
struct State {
    lanes: HashMap<String, Lane>,
    /// In the order they go.
    waiting: Vec<Waiting>,
    out: usize,
    tickets: u64,
}

impl State {
    /// The first request waiting that may go now.
    fn next(&self) -> Option<u64> {
        if self.out >= MOST {
            return None;
        }
        let free = |waiting: &&Waiting| {
            self.lanes
                .get(&waiting.lane)
                .is_none_or(|lane| lane.urgent == 0 && lane.out < lane.width())
        };
        self.waiting.iter().find(free).map(|next| next.ticket)
    }

    /// What wakes the request that may go now.
    fn wake_next(&mut self) -> Option<Waker> {
        let next = self.next()?;
        let waiting = self.waiting.iter_mut();
        waiting
            .filter(|waiting| waiting.ticket == next)
            .find_map(|waiting| waiting.waker.take())
    }
}

/// The lanes of one API. Cloning is cheap: every clone is the same ones.
#[derive(Clone, Default)]
pub(crate) struct Lanes(Rc<RefCell<State>>);

impl Lanes {
    /// Waits until a request may go out on `lane`, before those waiting with
    /// a later `place`. It is out until the pass drops.
    pub(crate) async fn enter(&self, lane: &str, place: usize) -> Pass {
        let ticket = {
            let mut state = self.0.borrow_mut();
            state.tickets += 1;
            let ticket = state.tickets;
            let at = state.waiting.partition_point(|held| held.place <= place);
            state.waiting.insert(
                at,
                Waiting {
                    ticket,
                    lane: lane.to_owned(),
                    place,
                    waker: None,
                },
            );
            ticket
        };
        // Given up while it waits, it leaves the queue.
        let mut turn = Turn {
            lanes: self.clone(),
            ticket: Some(ticket),
        };
        poll_fn(|cx| {
            {
                let mut state = self.0.borrow_mut();
                if state.next() == Some(ticket) {
                    return Poll::Ready(());
                }
                let mut waiting = state.waiting.iter_mut();
                if let Some(waiting) = waiting.find(|waiting| waiting.ticket == ticket) {
                    waiting.waker = Some(cx.waker().clone());
                }
            }
            // The turn it was woken for may be another's by now.
            self.wake();
            Poll::Pending
        })
        .await;
        turn.ticket = None;
        let ahead = {
            let mut state = self.0.borrow_mut();
            state.waiting.retain(|waiting| waiting.ticket != ticket);
            state.out += 1;
            let lane = state.lanes.entry(lane.to_owned()).or_default();
            lane.out += 1;
            lane.out - 1
        };
        // There may be room for one more.
        self.wake();
        Pass {
            lanes: self.clone(),
            lane: lane.to_owned(),
            ahead,
            since: now(),
        }
    }

    /// Something of `lane` cannot wait: until the guard drops, nothing that
    /// can goes out on it.
    pub(crate) fn urgent(&self, lane: &str) -> Urgent {
        let mut state = self.0.borrow_mut();
        state.lanes.entry(lane.to_owned()).or_default().urgent += 1;
        Urgent {
            lanes: self.clone(),
            lane: lane.to_owned(),
        }
    }

    fn wake(&self) {
        let waker = self.0.borrow_mut().wake_next();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// A request's place in the queue, until it goes.
struct Turn {
    lanes: Lanes,
    ticket: Option<u64>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let Some(ticket) = self.ticket else {
            return;
        };
        let mut state = self.lanes.0.borrow_mut();
        state.waiting.retain(|waiting| waiting.ticket != ticket);
        drop(state);
        self.lanes.wake();
    }
}

/// A request that is out ([`Lanes::enter`]).
#[must_use = "a request is out for as long as its pass lives"]
pub(crate) struct Pass {
    lanes: Lanes,
    lane: String,
    /// How many were out on the lane before it.
    ahead: usize,
    since: Instant,
}

impl Pass {
    /// It was answered: how long that took says how the lane is served. (One
    /// that failed, or was given up, says nothing.)
    pub(crate) fn answered(self) {
        let took = now().saturating_duration_since(self.since);
        let mut state = self.lanes.0.borrow_mut();
        if let Some(lane) = state.lanes.get_mut(&self.lane) {
            lane.answered(self.ahead, took);
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        {
            let mut state = self.lanes.0.borrow_mut();
            state.out -= 1;
            if let Some(lane) = state.lanes.get_mut(&self.lane) {
                lane.out -= 1;
            }
        }
        self.lanes.wake();
    }
}

/// See [`Lanes::urgent`].
#[must_use = "it is urgent for as long as the guard lives"]
pub(crate) struct Urgent {
    lanes: Lanes,
    lane: String,
}

impl Drop for Urgent {
    fn drop(&mut self) {
        if let Some(lane) = self.lanes.0.borrow_mut().lanes.get_mut(&self.lane) {
            lane.urgent -= 1;
        }
        self.lanes.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: Duration = Duration::from_millis(600);

    #[test]
    fn a_lane_is_as_wide_as_its_replies_come_side_by_side() {
        let mut lane = Lane::default();
        assert_eq!(lane.width(), 2);
        lane.answered(0, REPLY);
        lane.answered(1, REPLY);
        assert_eq!(lane.width(), WIDEST);
        // One slow reply among them does not narrow it.
        lane.answered(3, REPLY * 2);
        lane.answered(3, REPLY);
        assert_eq!(lane.width(), WIDEST);
        // Answered one after another from now on, it is narrowed to one.
        for ahead in [3, 3, 3, 3, 1, 1] {
            lane.answered(ahead, REPLY * (ahead as u32 + 1));
        }
        assert_eq!(lane.width(), 1);
    }

    /// The lanes the requests waiting go out on, in order, none of them
    /// answered; each waits on a lane at a place.
    fn sent(mut state: State, waiting: &[(&str, usize)]) -> Vec<String> {
        for (at, (lane, place)) in waiting.iter().enumerate() {
            state.waiting.push(Waiting {
                ticket: at as u64,
                lane: (*lane).to_owned(),
                place: *place,
                waker: None,
            });
        }
        state.waiting.sort_by_key(|waiting| waiting.place);
        let mut sent = Vec::new();
        while let Some(next) = state.next() {
            let at = state.waiting.iter().position(|held| held.ticket == next);
            let went = state.waiting.remove(at.expect("it waits"));
            state.out += 1;
            state.lanes.entry(went.lane.clone()).or_default().out += 1;
            sent.push(format!("{}{}", went.lane, went.place));
        }
        sent
    }

    fn wide() -> Lane {
        Lane {
            waits: Some(0.0),
            ..Lane::default()
        }
    }

    #[test]
    fn every_consumers_first_goes_before_any_second_and_never_too_many() {
        let wide = |lanes: [&str; 3]| State {
            lanes: lanes.map(|lane| (lane.to_owned(), wide())).into(),
            ..State::default()
        };
        // Two charts on a, one on b, each with three pieces.
        let charts = ["a", "a", "b"];
        let waiting: Vec<_> = charts
            .iter()
            .flat_map(|lane| (0..3).map(move |place| (*lane, place)))
            .collect();
        assert_eq!(
            sent(wide(["a", "b", "c"]), &waiting),
            ["a0", "a0", "b0", "a1", "a1", "b1", "b2"]
        );
        // Twelve charts on three lanes.
        let many: Vec<_> = (0..12).map(|at| (["a", "b", "c"][at % 3], 0)).collect();
        assert_eq!(sent(wide(["a", "b", "c"]), &many).len(), MOST);
    }

    #[test]
    fn nothing_goes_out_on_a_lane_with_something_urgent() {
        let mut state = State::default();
        state.lanes.entry("a".to_owned()).or_default().urgent = 1;
        assert_eq!(sent(state, &[("a", 0), ("b", 0), ("b", 1)]), ["b0", "b1"]);
    }

    #[test]
    fn a_narrow_lane_is_tried_again_and_stays_narrow_if_nothing_changed() {
        let mut lane = Lane::default();
        lane.answered(0, REPLY);
        lane.answered(1, REPLY * 2);
        assert_eq!(lane.width(), 1);
        let alone = (1..=20).find(|_| {
            lane.answered(0, REPLY);
            lane.width() > 1
        });
        assert_eq!(alone, Some(8));
        assert_eq!(lane.width(), 2);
        lane.answered(1, REPLY * 2);
        assert_eq!(lane.width(), 1);
    }
}
