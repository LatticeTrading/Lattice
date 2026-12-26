//! A request budget: what an API lets one client ask of it in a window of
//! time, kept on this side so its limit is not met on the wire.
//!
//! An API the app asks directly (an exchange's own, rather than Lattice's
//! backend) limits each client, usually by IP address and by weight: every
//! request costs some of an allowance that comes back as time passes
//! (Hyperliquid: 1200 a minute, 2 to 60 a request). The limit is the
//! user's own, so it is kept where the user's requests are made:
//!
//! - An integration spends a request's weight before it sends it
//!   ([`RateBudget::spend_at`]). While the window has room that takes no time;
//!   otherwise the request waits until enough of what was spent is a window
//!   old. A poll slows down instead of failing, and the API never has to
//!   refuse one.
//! - What an API charges once it has answered (a weight per item returned)
//!   is held at the most it can be from before the request is sent
//!   ([`RateBudget::hold`]), and settled at what it came to. Requests sent
//!   side by side would otherwise each count as small until all of them
//!   have answered, and together go far over the limit.
//! - When the API refuses a request all the same (something else asks from
//!   the same address), the budget is spent whole
//!   ([`RateBudget::exhaust`]): nothing that can wait is sent for a window.
//!
//! What a request is for says how long it may wait ([`Urgency`]):
//!
//! - a history (what an account did, over weeks) goes after everything that
//!   says how things stand now, and a whole list of thousands of trades
//!   after that. Together they leave a fifth of the capacity to the polls
//!   ([`SPARE`]), so an account opened while histories load shows what it
//!   holds without waiting for them;
//! - a poll waits while the budget's capacity is spent;
//! - what trading shows of the account that trades has a reserve on top of
//!   that ([`RateBudget::reserving`]), which no poll spends: however many
//!   reports are being polled, there is room for it;
//! - what the user does with their hands, and what that cannot be sent
//!   without, never waits. It is counted and sent, spent window or not, so
//!   it is the polls after it that make room. An order sent once a window
//!   has room again is an order for a market that has moved on.
//!
//! Among those that wait the more urgent goes first, whoever came first and
//! however little the other needs. What is as urgent goes as it finds room.
//!
//! The capacity and the reserve together stay well under the API's limit,
//! and what is left is what an order goes out in.
//!
//! A request already waiting may come to be needed sooner than whoever
//! asked for it first needed it (an order needs the listing that a poll is
//! waiting to refetch): its [`Pace`] is raised, and it goes at once.
//!
//! The window slides: a spend counts for one window from when it was made,
//! which never lets more through in any window than a fixed one would.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    future::{Future, poll_fn},
    pin::Pin,
    rc::{Rc, Weak},
    task::{Context, Poll, Waker},
    time::Duration,
};

use nsh_core::{
    prelude::*,
    time::{Instant, now},
};

use super::error::ApiError;

/// The share of the capacity histories leave to the polls: one part in this
/// many. Of Hyperliquid's 600 a minute it is 120, the positions of sixty
/// accounts.
const SPARE: u32 = 5;

/// How long a request may wait for its budget to have room, by what it is
/// for. The more urgent is the greater.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    /// A whole list of what an account did: until histories have room and
    /// nothing else waits.
    Whole,
    /// What an account did (its latest trades, what it was worth): until
    /// histories have room and nothing that says how it stands now waits.
    History,
    /// Kept up to date for whoever watches it: until the capacity has room.
    #[default]
    Poll,
    /// What trading shows of the account that trades, and what an action
    /// changed: until the capacity and the reserve have room.
    Trading,
    /// What the user does, and what that cannot be sent without: not at
    /// all.
    Now,
}

impl Urgency {
    /// What asks for no more than those who want the value do.
    pub const LEAST: Self = Self::Whole;

    fn is_history(self) -> bool {
        self <= Self::History
    }
}

/// Something that waits to be woken: where it is woken by.
type Sleeper = RefCell<Option<Waker>>;

/// Those that wait for one thing. Held weakly: one that stopped waiting is
/// forgotten.
#[derive(Default)]
struct Sleepers(RefCell<Vec<Weak<Sleeper>>>);

impl Sleepers {
    fn join(&self, sleeper: &Rc<Sleeper>) {
        let mut sleepers = self.0.borrow_mut();
        sleepers.retain(|other| other.strong_count() > 0);
        sleepers.push(Rc::downgrade(sleeper));
    }

    fn wake(&self) {
        let wakers: Vec<Waker> = self
            .0
            .borrow()
            .iter()
            .filter_map(|sleeper| sleeper.upgrade()?.borrow_mut().take())
            .collect();
        for waker in wakers {
            waker.wake();
        }
    }
}

/// How urgent one request is, which may rise while it waits. Cloning is
/// cheap and shares it.
#[derive(Clone, Default)]
pub struct Pace(Rc<Paced>);

#[derive(Default)]
struct Paced {
    urgency: Cell<Urgency>,
    sleepers: Sleepers,
}

impl Pace {
    pub fn of(urgency: Urgency) -> Self {
        let pace = Self::default();
        pace.0.urgency.set(urgency);
        pace
    }

    pub fn urgency(&self) -> Urgency {
        self.0.urgency.get()
    }

    /// Makes the request at least as urgent as `urgency`; one that waits
    /// looks again at once.
    pub fn raise(&self, urgency: Urgency) {
        if urgency > self.urgency() {
            self.0.urgency.set(urgency);
            self.0.sleepers.wake();
        }
    }
}

/// Follows a [`Pace`] from inside a future: wakes it when the pace rises.
pub(super) struct PaceWatch(Rc<Sleeper>);

impl PaceWatch {
    pub(super) fn new(pace: &Pace) -> Self {
        let sleeper = Rc::default();
        pace.0.sleepers.join(&sleeper);
        Self(sleeper)
    }

    /// Has the next rise wake `cx`'s task.
    pub(super) fn wake_in(&self, cx: &Context<'_>) {
        *self.0.borrow_mut() = Some(cx.waker().clone());
    }
}

/// One API's request budget. Cloning is cheap and shares it.
#[derive(Clone)]
pub struct RateBudget(Rc<Inner>);

struct Inner {
    capacity: u32,
    /// What only trading may spend, on top of the capacity.
    reserve: u32,
    window: Duration,
    /// What was spent within the last window, oldest first.
    spent: RefCell<VecDeque<Spend>>,
    /// The last number a [`Spend`] was given.
    last: Cell<u64>,
    /// The requests that wait for room. Held weakly, as [`Sleepers`] are.
    waiting: RefCell<Vec<Weak<Waiting>>>,
}

/// A request that waits for room.
struct Waiting {
    pace: Pace,
    waker: Sleeper,
}

/// A request's place among those that wait, from when it finds no room
/// until it is sent or dropped: whoever let it go first looks again.
struct Place {
    budget: RateBudget,
    waiting: Rc<Waiting>,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.budget
            .0
            .waiting
            .borrow_mut()
            .retain(|other| other.as_ptr() != Rc::as_ptr(&self.waiting));
        self.budget.wake();
    }
}

/// A timer that is waited on, and when it is due.
type Timing = (Instant, Pin<Box<dyn Future<Output = ()>>>);

/// A weight spent.
struct Spend {
    id: u64,
    at: Instant,
    weight: u32,
    /// Whether it was for a history.
    history: bool,
}

/// A weight held for what a request may yet be charged
/// ([`RateBudget::hold`]). One dropped unsettled (its request was
/// abandoned) stays spent: the API may have counted it.
#[must_use = "what is held stays spent until it is settled"]
pub struct Held {
    budget: RateBudget,
    id: u64,
}

impl Held {
    /// The request was charged `weight`: what was held beyond it is free
    /// again, for whoever waits.
    pub fn settle(self, weight: u32) {
        let inner = &self.budget.0;
        let freed = {
            let mut spent = inner.spent.borrow_mut();
            let Some(held) = spent.iter_mut().find(|spend| spend.id == self.id) else {
                // A window old already: it counts no more.
                return;
            };
            let freed = held.weight > weight;
            held.weight = weight;
            freed
        };
        if freed {
            self.budget.wake();
        }
    }
}

impl RateBudget {
    /// A budget of `capacity` weight in any `window`, with nothing in
    /// reserve.
    pub fn new(capacity: u32, window: Duration) -> Self {
        Self::reserving(capacity, 0, window)
    }

    /// A budget of `capacity` weight in any `window`, and `reserve` more
    /// that polls leave to trading ([`Urgency::Trading`]).
    pub fn reserving(capacity: u32, reserve: u32, window: Duration) -> Self {
        Self(Rc::new(Inner {
            capacity,
            reserve,
            window,
            spent: RefCell::new(VecDeque::new()),
            last: Cell::new(0),
            waiting: RefCell::default(),
        }))
    }

    /// The weight a window allows polls.
    pub fn capacity(&self) -> u32 {
        self.0.capacity
    }

    /// The weight spent in the window that ends now.
    pub fn used(&self) -> u32 {
        self.used_at(now())
    }

    /// Spends `weight` once the window has room for a request as urgent as
    /// `pace` says, waiting until it does; one that comes to be
    /// [`Urgency::Now`] waits no longer. A weight no window could hold is
    /// refused. Dropping the future spends nothing.
    pub async fn spend_at(&self, weight: u32, pace: &Pace) -> Result<(), ApiError> {
        self.enter(weight, 0, pace).await
    }

    /// [`Self::spend_at`] for a request the API may charge up to `most` more
    /// once it has answered, which is held ([`Self::hold`]). A history waits
    /// until there is room for that too.
    pub async fn spend_holding(
        &self,
        weight: u32,
        most: u32,
        pace: &Pace,
    ) -> Result<Held, ApiError> {
        self.enter(weight, most, pace).await?;
        Ok(self.hold(most, pace))
    }

    async fn enter(&self, weight: u32, most: u32, pace: &Pace) -> Result<(), ApiError> {
        let raised = PaceWatch::new(pace);
        let mut place: Option<Place> = None;
        let mut timing: Option<Timing> = None;
        poll_fn(|cx| {
            loop {
                let (urgency, at) = (pace.urgency(), now());
                if urgency == Urgency::Now {
                    self.charge(weight);
                    return Poll::Ready(Ok(()));
                }
                if weight > self.room(urgency) {
                    return Poll::Ready(Err(ApiError::invalid_request(format!(
                        "a request of weight {weight} exceeds the budget of {} per {}s",
                        self.room(urgency),
                        self.0.window.as_secs()
                    ))));
                }
                let due = match self.try_spend_at(weight, most, urgency, at) {
                    Ok(()) => return Poll::Ready(Ok(())),
                    Err(wait) => at + wait,
                };
                raised.wake_in(cx);
                let place = place.get_or_insert_with(|| self.queue(pace));
                *place.waiting.waker.borrow_mut() = Some(cx.waker().clone());
                let (_, waited) = match &mut timing {
                    Some(timing) if timing.0 == due => timing,
                    timing => timing.insert((due, Box::pin(timer(due - at)))),
                };
                if waited.as_mut().poll(cx).is_pending() {
                    return Poll::Pending;
                }
                timing = None;
            }
        })
        .await
    }

    /// Whether a request would be sent now ([`Self::spend_holding`]).
    pub fn has_room(&self, weight: u32, most: u32, pace: &Pace) -> bool {
        let urgency = pace.urgency();
        urgency == Urgency::Now || self.lacks(weight, most, urgency, now()).is_none()
    }

    /// Takes a place among those that wait, for a request of `pace`.
    fn queue(&self, pace: &Pace) -> Place {
        let waiting = Rc::new(Waiting {
            pace: pace.clone(),
            waker: Sleeper::default(),
        });
        self.0.waiting.borrow_mut().push(Rc::downgrade(&waiting));
        Place {
            budget: self.clone(),
            waiting,
        }
    }

    /// Has whoever waits look again.
    fn wake(&self) {
        let wakers: Vec<Waker> = self
            .0
            .waiting
            .borrow()
            .iter()
            .filter_map(|waiting| waiting.upgrade()?.waker.borrow_mut().take())
            .collect();
        for waker in wakers {
            waker.wake();
        }
    }

    /// Whether something more urgent than `urgency` waits.
    fn keener_waits(&self, urgency: Urgency) -> bool {
        self.0
            .waiting
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .any(|waiting| waiting.pace.urgency() > urgency)
    }

    /// Counts `weight` as spent whether or not the window has room for it:
    /// what is sent at once.
    pub fn charge(&self, weight: u32) {
        if weight > 0 {
            self.put(now(), weight, false);
        }
    }

    /// Counts `most` as spent until the request about to be sent has been
    /// answered, and it is known what the API charged it besides the
    /// weight it had to begin with.
    fn hold(&self, most: u32, pace: &Pace) -> Held {
        Held {
            budget: self.clone(),
            id: self.put(now(), most, pace.urgency().is_history()),
        }
    }

    /// Spends the whole of a window: the API said its limit was reached,
    /// so nothing that can wait goes out until a window has passed.
    pub fn exhaust(&self) {
        // All of it, whatever is spent already: what is held and then
        // settled lower must not make room.
        self.put(now(), self.room(Urgency::Trading), false);
    }

    /// What a request of `urgency` may spend up to.
    fn room(&self, urgency: Urgency) -> u32 {
        match urgency {
            Urgency::Whole | Urgency::History => self.0.capacity - self.0.capacity / SPARE,
            Urgency::Poll => self.0.capacity,
            Urgency::Trading => self.0.capacity.saturating_add(self.0.reserve),
            Urgency::Now => u32::MAX,
        }
    }

    /// Notes `weight` as spent at `at`; the number it is noted under.
    fn put(&self, at: Instant, weight: u32, history: bool) -> u64 {
        let id = self.0.last.get() + 1;
        self.0.last.set(id);
        self.0.spent.borrow_mut().push_back(Spend {
            id,
            at,
            weight,
            history,
        });
        id
    }

    /// The weight spent in the window that ends at `at`.
    fn used_at(&self, at: Instant) -> u32 {
        self.forget_before(at);
        let spent = self.0.spent.borrow();
        spent
            .iter()
            .fold(0_u32, |used, spend| used.saturating_add(spend.weight))
    }

    /// Forgets the spends that the window that ends at `at` does not reach.
    fn forget_before(&self, at: Instant) {
        let mut spent = self.0.spent.borrow_mut();
        while spent
            .front()
            .is_some_and(|spend| at.saturating_duration_since(spend.at) >= self.0.window)
        {
            spent.pop_front();
        }
    }

    /// Spends `weight` at `at` when there is room for it and for `most` more
    /// at `urgency`; else how long until there may be.
    fn try_spend_at(
        &self,
        weight: u32,
        most: u32,
        urgency: Urgency,
        at: Instant,
    ) -> Result<(), Duration> {
        if let Some(wait) = self.lacks(weight, most, urgency, at) {
            return Err(wait);
        }
        self.put(at, weight, urgency.is_history());
        Ok(())
    }

    /// How long until the window may have room for `weight` at `urgency`;
    /// `None` when it has at `at`.
    ///
    /// Histories have room for a request while what they spent leaves the
    /// polls their share, and all that was spent fits the capacity.
    fn lacks(&self, weight: u32, most: u32, urgency: Urgency, at: Instant) -> Option<Duration> {
        self.forget_before(at);
        let over = if urgency.is_history() {
            // Of no more than a window could ever have.
            let room = self.room(urgency);
            let weight = weight.saturating_add(most).min(room.max(weight));
            let ours = self.frees(weight, room, at, |spend| spend.history);
            ours.max(self.frees(weight, self.0.capacity, at, |_| true))
        } else {
            self.frees(weight, self.room(urgency), at, |_| true)
        };
        // Whoever goes first wakes this one as it does.
        over.or_else(|| self.keener_waits(urgency).then_some(self.0.window))
    }

    /// How long from `at` until `weight` fits in `room` beside the spends
    /// that `count`; `None` when it does already.
    fn frees(
        &self,
        weight: u32,
        room: u32,
        at: Instant,
        counts: impl Fn(&Spend) -> bool,
    ) -> Option<Duration> {
        let spent = self.0.spent.borrow();
        let counted = || spent.iter().filter(|spend| counts(spend));
        let used = counted().fold(0_u32, |used, spend| used.saturating_add(spend.weight));
        let over = used.saturating_add(weight).saturating_sub(room);
        if over == 0 {
            return None;
        }
        // Room comes back as the oldest spends leave the window: wait for
        // the one whose leaving frees enough.
        let mut freed = 0_u32;
        for spend in counted() {
            freed = freed.saturating_add(spend.weight);
            if freed >= over {
                let frees = spend.at + self.0.window;
                return Some(frees.saturating_duration_since(at));
            }
        }
        Some(self.0.window)
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use nsh_core::time::Clock;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    use super::*;
    use crate::data::net::{Queries, QuerySpec, StatusBoard};

    const MINUTE: Duration = Duration::from_secs(60);

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn a_window_takes_its_capacity_and_says_when_it_has_room_again() {
        let budget = RateBudget::new(100, MINUTE);
        let start = Instant::now();
        assert_eq!(budget.try_spend_at(60, 0, Urgency::Poll, start), Ok(()));
        assert_eq!(
            budget.try_spend_at(40, 0, Urgency::Poll, start + secs(10)),
            Ok(())
        );
        assert_eq!(budget.used_at(start + secs(10)), 100);

        // Full: 20 fits once the first spend is a window old, 50 too, and
        // 70 only once the second is.
        let at = start + secs(20);
        assert_eq!(budget.try_spend_at(20, 0, Urgency::Poll, at), Err(secs(40)));
        assert_eq!(budget.try_spend_at(50, 0, Urgency::Poll, at), Err(secs(40)));
        assert_eq!(budget.try_spend_at(70, 0, Urgency::Poll, at), Err(secs(50)));
        assert_eq!(budget.used_at(at), 100, "a refused spend spends nothing");

        // A window after the first spend its weight is back.
        let later = start + MINUTE;
        assert_eq!(budget.used_at(later), 40);
        assert_eq!(budget.try_spend_at(60, 0, Urgency::Poll, later), Ok(()));
        assert_eq!(
            budget.try_spend_at(1, 0, Urgency::Poll, later),
            Err(secs(10))
        );
    }

    #[test]
    fn charges_and_a_refusal_fill_the_window() {
        let budget = RateBudget::new(100, MINUTE);
        assert_eq!(budget.try_spend_at(10, 0, Urgency::Poll, now()), Ok(()));
        // What the API charged afterwards counts, past the capacity too.
        budget.charge(95);
        assert_eq!(budget.used(), 105);
        assert!(budget.try_spend_at(1, 0, Urgency::Poll, now()).is_err());

        let refused = RateBudget::new(100, MINUTE);
        assert_eq!(refused.try_spend_at(30, 0, Urgency::Poll, now()), Ok(()));
        refused.exhaust();
        assert!(refused.used() >= 100, "nothing is left to spend");
        let wait = refused
            .try_spend_at(2, 0, Urgency::Poll, now())
            .unwrap_err();
        assert!(wait > secs(58) && wait <= MINUTE, "{wait:?}");
    }

    #[test]
    fn polls_leave_the_reserve_to_trading_and_neither_holds_what_goes_now() {
        let budget = RateBudget::reserving(100, 30, MINUTE);
        let at = now();
        assert_eq!(budget.try_spend_at(100, 0, Urgency::Poll, at), Ok(()));
        // Polls stop at the capacity; trading has the reserve, and no more.
        assert_eq!(budget.try_spend_at(1, 0, Urgency::Poll, at), Err(MINUTE));
        assert_eq!(budget.try_spend_at(30, 0, Urgency::Trading, at), Ok(()));
        assert_eq!(budget.try_spend_at(1, 0, Urgency::Trading, at), Err(MINUTE));
        // What is sent at once counts against what is asked after it.
        budget.put(at, 50, false);
        assert_eq!(budget.used_at(at), 180);
        // It all comes back a window later.
        assert_eq!(budget.used_at(at + MINUTE), 0);
    }

    #[test]
    fn histories_leave_a_share_to_the_polls_and_go_after_them() {
        let (budget, at) = (RateBudget::reserving(100, 30, MINUTE), now());
        // A list that may come to 40 goes when all of it fits.
        assert_eq!(budget.try_spend_at(10, 30, Urgency::Whole, at), Ok(()));
        let held = budget.hold(30, &Pace::of(Urgency::Whole));
        assert_eq!(budget.try_spend_at(10, 30, Urgency::Whole, at), Ok(()));
        let other = budget.hold(30, &Pace::of(Urgency::Whole));
        for urgency in [Urgency::Whole, Urgency::History] {
            assert_eq!(budget.try_spend_at(1, 0, urgency, at), Err(MINUTE));
        }
        // The polls still have their share, and trading its reserve.
        assert_eq!(budget.try_spend_at(20, 0, Urgency::Poll, at), Ok(()));
        assert_eq!(budget.try_spend_at(1, 0, Urgency::Poll, at), Err(MINUTE));
        assert_eq!(budget.try_spend_at(30, 0, Urgency::Trading, at), Ok(()));

        // What a list did not come to is histories' again, once the window
        // has room for it.
        held.settle(0);
        other.settle(0);
        assert_eq!(budget.try_spend_at(20, 0, Urgency::History, at), Ok(()));

        // With room for both, the more urgent of those that wait goes first.
        let later = at + MINUTE;
        let whole = budget.queue(&Pace::of(Urgency::Whole));
        let poll = budget.queue(&Pace::of(Urgency::Poll));
        assert!(budget.try_spend_at(1, 0, Urgency::Whole, later).is_err());
        assert!(budget.try_spend_at(1, 0, Urgency::History, later).is_err());
        assert_eq!(budget.try_spend_at(1, 0, Urgency::Poll, later), Ok(()));
        drop(poll);
        assert_eq!(budget.try_spend_at(1, 0, Urgency::Whole, later), Ok(()));
        drop(whole);
    }

    #[test]
    fn what_an_answer_may_cost_is_held_and_settled_at_what_it_did() {
        let (budget, poll) = (RateBudget::new(100, MINUTE), Pace::default());
        let (first, second) = (budget.hold(60, &poll), budget.hold(40, &poll));
        assert!(budget.try_spend_at(1, 0, Urgency::Poll, now()).is_err());
        first.settle(5);
        assert_eq!(budget.used(), 45);
        // One whose request was abandoned stays spent.
        drop(second);
        assert_eq!(budget.used(), 45);
        // Refused by the API while another is held: what that one frees is
        // no room until a window has passed.
        let held = budget.hold(20, &poll);
        budget.exhaust();
        held.settle(0);
        assert!(budget.try_spend_at(1, 0, Urgency::Poll, now()).is_err());
    }

    /// A request that waits for a spent budget, asked for as a poll, and a
    /// control that wants its value now; how often it was fetched, and
    /// whether each of the two has it.
    #[component]
    fn Waiting() -> impl IntoElement {
        let budget = RateBudget::new(10, MINUTE);
        budget.charge(10);
        let queries = Queries::new(StatusBoard::new(), "test.queries", "Test requests");
        let fetched = signal(0);
        let spec = QuerySpec::paced("listing", move |pace: Pace| {
            let budget = budget.clone();
            async move {
                budget.spend_at(5, &pace).await?;
                fetched.set(fetched.get_untracked() + 1);
                Ok(())
            }
        })
        .refresh_every(MINUTE);
        let polled = queries.watch(spec.clone()).release_on_cleanup();
        let has = signal(false);
        view()
            .child(
                view()
                    .role(AccessibilityRole::Button)
                    .label("needed now")
                    .child(text("needed now"))
                    .on_press(move || {
                        let (queries, spec) = (queries.clone(), spec.clone());
                        spawn(async move {
                            let got = queries.get(spec.urgency(Urgency::Now)).await;
                            has.try_set(got.is_ok());
                        });
                    }),
            )
            .child(text(move || {
                let polled = polled.with(|state| state.data.is_some());
                format!(
                    "fetched {}, polled {polled}, has {}",
                    fetched.get(),
                    has.get()
                )
            }))
    }

    #[test]
    fn a_request_that_waits_goes_at_once_when_it_is_needed_now() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Waiting>());
        config.clock = Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("fetched 0, polled false, has false").unwrap();
        app.run_for(secs(30)).unwrap();
        assert!(app.shows("fetched 0, polled false, has false"));
        // One fetch, the one that waited, for both.
        app.press("needed now").unwrap();
        assert!(
            app.shows("fetched 1, polled true, has true"),
            "{:?}",
            app.screen().texts()
        );
    }
}
