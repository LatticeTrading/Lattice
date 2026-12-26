//! How many requests that can wait are out at once ([`Line`]), by what the
//! line to their API carries.
//!
//! A page of widgets polls dozens of things. On a line that carries a few of
//! their replies in the time each may take, all of them asked for at once
//! share it until none is whole in time, and all are asked for again: nothing
//! ever comes. So a request that can wait ([`Request::can_wait`]) goes out
//! only while fewer are out than the line's window:
//!
//! - it grows by one with each reply in good time that came while the window
//!   was in use;
//! - it halves, from what was out, when a request runs out of time, and
//!   shrinks when a reply nearly does. Once for all that were out together,
//!   and not when one asked for later was answered in good time: then it is
//!   what was asked that is slow, not the line;
//! - it is [`WIDEST`] at once, where nothing of ours waits, when a reply is
//!   [`QUICK`] or the API's socket opened as quickly ([`Line::opened`]).
//!
//! Before any of that is known it is [`FIRST`] wide, or [`FIRST_AGAIN`] on a
//! page that asks for nothing else if the last run's line was quick. With a
//! chart there is a socket, which tells soon enough; and who took the machine
//! to a slow line meanwhile has its candles come first.
//!
//! What cannot wait goes at once and is never held; it only leaves less of
//! the window to the others, of which one may always be out. Those that wait
//! go in the order they were asked for, the lesser ones as if they had been
//! asked for later ([`Request::can_wait`]): behind, but not for ever.
//!
//! `fetch` hands over a reply only whole, so a request that runs out of time
//! while its reply is arriving cannot be told from one that got nothing.
//!
//! [`Request::can_wait`]: super::Request::can_wait

use std::{
    cell::RefCell,
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
    time::Duration,
};

use nsh_core::time::{Instant, now};

/// The window before anything is known of the line.
const FIRST: f64 = 8.0;
/// The same where the last run's line was quick ([`Line::was_quick`]) and
/// nothing that cannot wait is out but the first request: more than a page
/// asks for before its first answer.
const FIRST_AGAIN: f64 = 32.0;
/// The widest window: more than any page polls.
const WIDEST: f64 = 64.0;
/// A socket that opens within this, or a reply that comes within it, has a
/// line that holds nothing back.
const QUICK: Duration = Duration::from_millis(500);

/// A request that waits for its turn.
struct Waiting {
    ticket: u64,
    /// When it was asked for, or as if.
    since: Instant,
    waker: Option<Waker>,
}

struct State {
    window: f64,
    /// The last run's line was quick, and nothing is known of this one's.
    again: bool,
    /// The requests out, and how many of them could wait.
    out: usize,
    polls: usize,
    /// In the order they go.
    waiting: Vec<Waiting>,
    tickets: u64,
    /// When the first request went out, until the socket opened.
    first: Option<Instant>,
    /// When the window last shrank: what was out then has been counted.
    shrunk: Option<Instant>,
    /// When the latest request that was answered in good time went out.
    well: Option<Instant>,
}

impl State {
    /// The request that may go now.
    fn next(&self) -> Option<u64> {
        let urgent = self.out - self.polls;
        let window = if self.again && urgent <= 1 {
            self.window.max(FIRST_AGAIN)
        } else {
            self.window
        };
        let left = (window as usize).saturating_sub(urgent);
        let next = self.waiting.first()?;
        (self.polls < left.max(1)).then_some(next.ticket)
    }

    fn wake_next(&mut self) -> Option<Waker> {
        self.next()?;
        self.waiting.first_mut()?.waker.take()
    }

    /// The window shrinks to `share` of what was out, for all that were out
    /// together with a request sent at `sent`.
    fn shrink(&mut self, sent: Instant, share: f64) {
        if self.shrunk.is_some_and(|at| sent < at) {
            return;
        }
        self.shrunk = Some(now());
        self.again = false;
        self.window = (self.window.min(self.out as f64) * share).max(1.0);
    }
}

/// The line to one API. Cloning is cheap: every clone is the same one.
#[derive(Clone)]
pub struct Line(Rc<RefCell<State>>);

impl Default for Line {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(State {
            window: FIRST,
            again: false,
            out: 0,
            polls: 0,
            waiting: Vec::new(),
            tickets: 0,
            first: None,
            shrunk: None,
            well: None,
        })))
    }
}

impl Line {
    /// Sends a request that cannot wait. It is out until the pass drops.
    pub(super) fn go(&self) -> Pass {
        self.send(false)
    }

    /// Waits until a request that can wait may go, as if it had been asked
    /// for `behind` later.
    pub(super) async fn enter(&self, behind: Duration) -> Pass {
        let ticket = {
            let mut state = self.0.borrow_mut();
            state.tickets += 1;
            let (ticket, since) = (state.tickets, now() + behind);
            let at = state.waiting.partition_point(|other| other.since <= since);
            let waker = None;
            state.waiting.insert(
                at,
                Waiting {
                    ticket,
                    since,
                    waker,
                },
            );
            ticket
        };
        // Given up while it waits, it leaves the queue.
        let turn = Turn {
            line: self.clone(),
            ticket,
        };
        poll_fn(|cx| {
            let mut state = self.0.borrow_mut();
            if state.next() == Some(ticket) {
                return Poll::Ready(());
            }
            let mut waiting = state.waiting.iter_mut();
            if let Some(waiting) = waiting.find(|waiting| waiting.ticket == ticket) {
                waiting.waker = Some(cx.waker().clone());
            }
            Poll::Pending
        })
        .await;
        let pass = self.send(true);
        // Out before it leaves the queue, which wakes the next.
        drop(turn);
        pass
    }

    fn send(&self, poll: bool) -> Pass {
        let sent = now();
        let mut state = self.0.borrow_mut();
        state.out += 1;
        state.polls += usize::from(poll);
        if state.well.is_none() && state.first.is_none() {
            state.first = Some(sent);
        }
        let used = state.out as f64 * 2.0 >= state.window;
        drop(state);
        Pass {
            line: self.clone(),
            poll,
            sent,
            used,
        }
    }

    /// The API's socket is open: how long after the first request went out
    /// tells how quick the line is, before any reply does.
    pub fn opened(&self) {
        {
            let mut state = self.0.borrow_mut();
            let Some(first) = state.first.take() else {
                return;
            };
            if state.shrunk.is_none() && now().saturating_duration_since(first) < QUICK {
                state.window = WIDEST;
            }
        }
        self.wake();
    }

    /// The last run's line was quick, which this one's is taken for until it
    /// shows what it is.
    pub fn was_quick(&self) {
        {
            let mut state = self.0.borrow_mut();
            state.again = state.well.is_none() && state.shrunk.is_none();
        }
        self.wake();
    }

    /// Whether it is quick, as far as is known.
    pub fn is_quick(&self) -> bool {
        self.0.borrow().window >= FIRST_AGAIN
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
    line: Line,
    ticket: u64,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = self.line.0.borrow_mut();
        state
            .waiting
            .retain(|waiting| waiting.ticket != self.ticket);
        drop(state);
        self.line.wake();
    }
}

/// A request that is out.
#[must_use = "a request is out for as long as its pass lives"]
pub(super) struct Pass {
    line: Line,
    poll: bool,
    sent: Instant,
    /// Half the window or more was in use with it.
    used: bool,
}

impl Pass {
    /// It was answered, whatever the answer, having had `limit` for it.
    pub(super) fn answered(self, limit: Duration) {
        let took = now().saturating_duration_since(self.sent);
        let mut state = self.line.0.borrow_mut();
        state.again = false;
        if took < limit / 4 {
            state.well = state.well.max(Some(self.sent));
            if took < QUICK {
                state.window = WIDEST;
            } else if self.used {
                state.window = (state.window + 1.0).min(WIDEST);
            }
        } else if took > limit / 2 {
            state.shrink(self.sent, 0.75);
        }
    }

    /// It ran out of time.
    pub(super) fn ran_out(self) {
        let mut state = self.line.0.borrow_mut();
        if state.well.is_none_or(|well| well <= self.sent) {
            state.shrink(self.sent, 0.5);
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let mut state = self.line.0.borrow_mut();
        state.out -= 1;
        state.polls -= usize::from(self.poll);
        drop(state);
        self.line.wake();
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use nsh_core::{element::Root, prelude::*, time::Clock};
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    use super::*;

    const LIMIT: Duration = Duration::from_secs(15);
    const SOON: Duration = Duration::from_secs(1);

    /// The requests of one kind that went out, by the number each has.
    type Out = Rc<RefCell<Vec<(usize, Pass)>>>;

    /// Asks for `count` requests that can wait, `behind` later than now.
    fn ask(line: &Line, count: usize, behind: Duration) -> Out {
        let out = Out::default();
        for number in 0..count {
            let (line, out) = (line.clone(), out.clone());
            spawn(async move {
                let pass = line.enter(behind).await;
                out.borrow_mut().push((number, pass));
            });
        }
        out
    }

    /// The next engine turn: whoever may go has gone.
    async fn turn() {
        timer(Duration::from_millis(1)).await;
    }

    /// Ends all that are out with `end`.
    fn end(out: &Out, end: impl Fn(Pass)) {
        let ended = std::mem::take(&mut *out.borrow_mut());
        ended.into_iter().for_each(|(_, pass)| end(pass));
    }

    /// Runs the scenario `root` plays on a clock of its own, to its end.
    fn play(root: Root) {
        let mut config = EngineConfig::new(root);
        config.clock = Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).unwrap();
        app.run_for(Duration::from_secs(300)).unwrap();
        app.wait_for("played").unwrap();
    }

    /// Shows how `scenario` ended, once it did.
    fn playing(scenario: impl Future<Output = ()> + 'static) -> impl IntoElement {
        let said = signal("playing");
        spawn(async move {
            scenario.await;
            said.set("played");
        });
        text(move || said.get())
    }

    #[test]
    fn a_line_that_carries_little_gets_less_until_replies_are_in_time() {
        #[component]
        fn Scenario() -> impl IntoElement {
            playing(async {
                let line = Line::default();
                let out = ask(&line, 100, Duration::ZERO);
                let mut waves = Vec::new();
                for _ in 0..4 {
                    turn().await;
                    waves.push(out.borrow().len());
                    timer(LIMIT).await;
                    end(&out, Pass::ran_out);
                }
                assert_eq!(waves, [8, 4, 2, 1]);
                // One reply after another in good time: it grows again.
                for wave in 1..=4 {
                    turn().await;
                    assert_eq!(out.borrow().len(), wave);
                    timer(SOON).await;
                    let one = out.borrow_mut().remove(0).1;
                    one.answered(LIMIT);
                    turn().await;
                }
            })
        }
        play(nsh_testing::windowed_root::<Scenario>());
    }

    #[test]
    fn a_quick_line_holds_nothing_back() {
        #[component]
        fn Scenario() -> impl IntoElement {
            playing(async {
                let quick = Duration::from_millis(200);
                // By its first reply, or by its socket before any.
                for reply in [true, false] {
                    let line = Line::default();
                    let first = line.go();
                    let out = ask(&line, 50, Duration::ZERO);
                    turn().await;
                    assert_eq!(out.borrow().len(), 7);
                    timer(quick).await;
                    if reply {
                        first.answered(LIMIT);
                    } else {
                        line.opened();
                    }
                    turn().await;
                    assert_eq!(out.borrow().len(), 50);
                }
                let line = Line::default();
                let _first = line.go();
                let out = ask(&line, 50, Duration::ZERO);
                timer(SOON).await;
                line.opened();
                turn().await;
                assert_eq!(out.borrow().len(), 7);
                // What the last run says does for a page without a chart.
                let candles = line.go();
                line.was_quick();
                turn().await;
                assert_eq!(out.borrow().len(), 7);
                drop(candles);
                turn().await;
                assert_eq!(out.borrow().len(), 31);
                assert!(!line.is_quick());
            })
        }
        play(nsh_testing::windowed_root::<Scenario>());
    }

    #[test]
    fn one_thing_that_never_answers_in_time_narrows_nothing() {
        #[component]
        fn Scenario() -> impl IntoElement {
            playing(async {
                let line = Line::default();
                let hangs = line.go();
                timer(SOON).await;
                let well = line.go();
                timer(SOON).await;
                well.answered(LIMIT);
                timer(LIMIT).await;
                hangs.ran_out();
                let out = ask(&line, 50, Duration::ZERO);
                turn().await;
                assert_eq!(out.borrow().len(), 8);
            })
        }
        play(nsh_testing::windowed_root::<Scenario>());
    }

    #[test]
    fn what_cannot_wait_is_never_held_and_leaves_one_of_the_others_out() {
        #[component]
        fn Scenario() -> impl IntoElement {
            playing(async {
                let line = Line::default();
                let mut urgent: Vec<Pass> = (0..20).map(|_| line.go()).collect();
                let out = ask(&line, 50, Duration::ZERO);
                turn().await;
                assert_eq!(out.borrow().len(), 1);
                urgent.truncate(3);
                turn().await;
                assert_eq!(out.borrow().len(), 5);
            })
        }
        play(nsh_testing::windowed_root::<Scenario>());
    }

    #[test]
    fn the_lesser_go_behind_but_not_for_ever() {
        #[component]
        fn Scenario() -> impl IntoElement {
            playing(async {
                let line = Line::default();
                let held: Vec<Pass> = (0..8).map(|_| line.go()).collect();
                let first = ask(&line, 1, Duration::ZERO);
                turn().await;
                let lesser = ask(&line, 1, SOON * 10);
                let soon = ask(&line, 1, Duration::ZERO);
                timer(SOON * 11).await;
                let late = ask(&line, 1, Duration::ZERO);
                for (out, which) in [(&first, 0), (&soon, 1), (&lesser, 2), (&late, 3)] {
                    turn().await;
                    assert_eq!(out.borrow().len(), 1, "{which}");
                    out.borrow_mut().clear();
                }
                drop(held);
            })
        }
        play(nsh_testing::windowed_root::<Scenario>());
    }
}
