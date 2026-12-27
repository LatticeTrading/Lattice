//! Shared, keyed requests: the one place an integration's REST data is
//! fetched, cached and polled.
//!
//! A [`QuerySpec`] names a request by key. However many consumers ask for a
//! key, at most one request for it is in flight:
//!
//! - [`Queries::watch`] keeps the key's latest value in a signal the
//!   consumer owns. A key watched with a refresh interval is refetched on it
//!   while anyone watches; when the last watcher leaves, polling stops and
//!   an unanswered request is abandoned.
//! - [`Queries::get`] awaits the value once: a fresh cached value at once,
//!   else the request in flight, else a new one.
//!
//! What a stream brings may also be only a part of the value
//! ([`Queries::supply_part`]), or a part may be had long before the rest:
//! watchers get it, said to be a part ([`QueryState::partial`]), and the key
//! is fetched as one with no value is until a fetch brings all of it. A
//! fetch that takes in what was supplied while it was out
//! ([`QuerySpec::takes_in_supplies`]) is never dropped for it.
//!
//! A fetch that waits for its API's [`RateBudget`](super::RateBudget) waits
//! as long as the keenest of those who want its value may
//! ([`QuerySpec::urgency`]): when somebody more urgent comes to want a value
//! whose fetch is still waiting, that fetch is hurried, not asked twice.
//!
//! A failed fetch keeps the previous value and reports its error beside it.
//! A key that has never succeeded retries sooner (1s, doubling up to its
//! interval). An unwatched value is kept for ten minutes, or for as long as
//! its request says ([`QuerySpec::keep_for`]), so the next
//! widget to ask gets it immediately; then the hub drops it, whether or not
//! anything asks of it meanwhile.
//!
//! A released watch keeps nothing: its state goes with it, not with the
//! owner it was made under, which may live as long as the app (the market
//! directory watches the statistics anew each time a search opens). It goes
//! on the engine's next turn and without a notification, so what still
//! reads it while the turn that let it go settles reads what it last had.
//!
//! A key's interval is the shortest its watchers ask for, and follows them
//! as they come and go: what is refetched rarely while it is only kept is
//! refetched often while somebody looks at it, and at once when they begin
//! to and it is older than they accept. One refetched rarely says how soon
//! a failed fetch of it is asked again ([`QuerySpec::retry_within`]).
//!
//! A fetch that brings what a key already holds changes the value only for
//! a request that says how to tell ([`QuerySpec::keep_equal`]): its
//! watchers then keep the very value they have, now as old as the fetch.
//!
//! While the API says nothing at all ([`ApiError::is_outage`]: offline, or
//! the API is down), one of the watched keys that failed knocks for all of
//! them, about every [`OUTAGE_RETRY`]; the others keep to their own waits.
//! Once the API answers one of them, or its socket says it is there
//! ([`Queries::reachable`]), every key that was left without an answer is
//! asked again at once, one after another ([`Turns`]), whatever its wait
//! was. A key that only runs out of time while others are answered is not
//! among them, or each answer would ask it again.
//!
//! What the server does not have at all ([`ApiError::is_unserved`]: an older
//! server without the route) is asked for again after [`UNSERVED_RETRY`],
//! however often its watchers want it and whoever begins to watch it
//! meanwhile; [`Watch::refresh`] and [`Queries::get`] ask all the same.
//!
//! A stream may bring a key's value too ([`Queries::supply`]): an API that
//! both answers a request and pushes its answer as it changes (an account's
//! open orders) is polled as the fallback and supplied as it happens. What
//! is supplied counts as a fetch: watchers get it, the key's next poll is
//! an interval after it, and a fetch that was in flight meanwhile is dropped
//! when it lands, since what it asked for is older than what was supplied.
//!
//! A request may have its value kept between two runs of the app
//! ([`QuerySpec::kept_on`]). The first fetch of its key then looks on the
//! [`Shelf`] before it asks: what is there is shown while the request is
//! out, and is held like any value, but it is of the last run: a key with
//! nothing newer still counts as waiting for its first answer, and is
//! retried as soon as one with nothing to show. [`Queries::get`] does not
//! give it; [`Queries::recalled`] does, to whoever can use an old answer.
//! Only a request that says so ([`Kept::for_its_interval`]) spares its
//! first fetch when what was kept is younger than its interval.
//!
//! A fetch that panics (building its future or in a poll) settles as a
//! failed fetch with a `PANICKED` error, so the key never stays "fetching",
//! its waiters wake and its poll loop goes on; a watcher whose signal write
//! panics misses that one update and the others still get it. Both are
//! logged with the key (desktop; on the web a panic ends the app, see
//! `guard.rs`).

use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    future::{Future, poll_fn},
    pin::{Pin, pin},
    rc::{Rc, Weak},
    task::{Context, Poll, Waker},
    time::Duration,
};

use nsh_core::{
    prelude::*,
    time::{Instant, now, unix_ms},
};

use super::{
    budget::{Pace, PaceWatch, Urgency},
    consumer::{Held, Holder},
    error::ApiError,
    guard::{contain, contained},
    pace::{Turns, backoff, doubled, jittered},
    shelf::{Keep, Shelf, first_frame},
    status::{
        Failure, Feed, FeedState, Health, SourceDetails, SourceStatus, StatusBoard, Subject,
        Transport, Unrouted,
    },
    task::TaskHandle,
};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T>>>;
type Erased = Rc<dyn Any>;
type Fetcher = Rc<dyn Fn(Pace) -> BoxFuture<Result<Erased, ApiError>>>;
type Push = Rc<dyn Fn(&Snapshot) -> bool>;
/// Looks a value up on the shelf: what it is and when it was true (Unix ms).
type Recall = Rc<dyn Fn() -> BoxFuture<Option<(Erased, f64)>>>;

/// How a request's value is kept between two runs of the app: how it is
/// written down, and how it is read, `R` off the engine thread and `T` from
/// it there. Reading gives `None` for what it cannot make sense of.
pub struct Kept<T, R> {
    pub write: fn(&T) -> Option<Vec<u8>>,
    pub read: fn(&[u8]) -> Option<R>,
    pub make: fn(R) -> T,
    /// What was kept is as good as an answer until it is as old as the
    /// request's interval; else the first fetch goes out whatever its age.
    /// Something that lasts so long is no hurry to read either: it is read
    /// after the app's first frame ([`Shelf::read_later`]).
    pub for_its_interval: bool,
}

/// A [`Kept`] with its types gone.
#[derive(Clone)]
struct Memory {
    recall: Recall,
    keep: Rc<dyn Fn(Erased, f64)>,
    for_its_interval: bool,
}

/// Whether two values of one key are equal.
type Same = fn(&dyn Any, &dyn Any) -> bool;

/// How long a value nobody watches is kept for the next consumer.
const RETAIN: Duration = Duration::from_secs(10 * 60);
/// Failed fetches of one key in a row after which the hub reports `Failing`.
const FAILING_AFTER: u32 = 3;
/// How often an API that does not answer is asked whether it does, by one of
/// the keys that wait for it.
const OUTAGE_RETRY: Duration = Duration::from_secs(8);
/// How long what the server does not have at all is not asked for again: it
/// gets a route only when it is replaced.
pub const UNSERVED_RETRY: Duration = Duration::from_secs(5 * 60);

/// One shareable request: its key, how to fetch it, and how fresh it must be.
pub struct QuerySpec<T> {
    key: String,
    fetch: Rc<dyn Fn(Pace) -> BoxFuture<Result<T, ApiError>>>,
    refresh: Option<Duration>,
    retry: Option<Duration>,
    fresh_for: Option<Duration>,
    retain: Duration,
    urgency: Urgency,
    takes_in_supplies: bool,
    same: Option<Same>,
    memory: Option<Memory>,
    subject: Option<Subject>,
}

impl<T> Clone for QuerySpec<T> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            fetch: self.fetch.clone(),
            refresh: self.refresh,
            retry: self.retry,
            fresh_for: self.fresh_for,
            retain: self.retain,
            urgency: self.urgency,
            takes_in_supplies: self.takes_in_supplies,
            same: self.same,
            memory: self.memory.clone(),
            subject: self.subject.clone(),
        }
    }
}

impl<T: 'static> QuerySpec<T> {
    /// The request `key` fetched by `fetch`. The key must identify the
    /// request exactly (endpoint plus canonical parameters, see
    /// [`super::canonical_json`]): equal keys share one value.
    pub fn new<F, Fut>(key: impl Into<String>, fetch: F) -> Self
    where
        F: Fn() -> Fut + 'static,
        Fut: Future<Output = Result<T, ApiError>> + 'static,
    {
        Self::paced(key, move |_| fetch())
    }

    /// [`Self::new`] for a request that spends from a budget: `fetch` is
    /// given how urgent its value is, which may rise while it waits
    /// ([`RateBudget::spend_at`](super::RateBudget::spend_at)).
    pub fn paced<F, Fut>(key: impl Into<String>, fetch: F) -> Self
    where
        F: Fn(Pace) -> Fut + 'static,
        Fut: Future<Output = Result<T, ApiError>> + 'static,
    {
        Self {
            key: key.into(),
            fetch: Rc::new(move |pace| Box::pin(fetch(pace))),
            refresh: None,
            retry: None,
            fresh_for: None,
            retain: RETAIN,
            urgency: Urgency::default(),
            takes_in_supplies: false,
            same: None,
            memory: None,
            subject: None,
        }
    }

    /// Refetches every `interval` while watched. A value younger than the
    /// interval is then fresh unless [`Self::fresh_for`] says otherwise.
    #[must_use]
    pub fn refresh_every(mut self, interval: Duration) -> Self {
        self.refresh = Some(interval);
        self
    }

    /// Refetches at least this often while its latest fetch failed: for a
    /// refresh interval too long to wait out after a failure. Without it: the
    /// refresh interval.
    #[must_use]
    pub fn retry_within(mut self, interval: Duration) -> Self {
        self.retry = Some(interval);
        self
    }

    /// Keeps the value held when a fetch brings one equal to it, so nothing
    /// that follows the value runs again: for a request asked again that
    /// mostly answers the same, whose values compare for less than they
    /// cost whoever follows them.
    #[must_use]
    pub fn keep_equal(mut self) -> Self
    where
        T: PartialEq,
    {
        self.same = Some(|held, new| {
            held.downcast_ref::<T>()
                .zip(new.downcast_ref::<T>())
                .is_some_and(|(held, new)| held == new)
        });
        self
    }

    /// Keeps its value on `shelf` under `name` for the app's next run, whose
    /// first fetch of the key finds it there.
    #[must_use]
    pub fn kept_on<R: Send + 'static>(
        mut self,
        shelf: &Shelf,
        name: String,
        how: Kept<T, R>,
    ) -> Self {
        let Kept {
            write,
            read,
            make,
            for_its_interval,
        } = how;
        let recall: Recall = {
            let (shelf, name) = (shelf.clone(), name.clone());
            Rc::new(move || {
                let (shelf, name) = (shelf.clone(), name.clone());
                Box::pin(async move {
                    let decode = move |at, bytes: &[u8]| Some((read(bytes)?, at));
                    let (value, at) = if for_its_interval {
                        shelf.read_later(&name, decode).await?
                    } else {
                        shelf.read(&name, decode).await?
                    };
                    Some((Rc::new(make(value)) as Erased, at))
                })
            })
        };
        let shelf = shelf.clone();
        let keep = Rc::new(move |value: Erased, at_ms| {
            shelf.keep(name.clone(), move || {
                let bytes = write(value.downcast_ref::<T>()?)?;
                Some(Keep { at_ms, bytes })
            });
        });
        self.memory = Some(Memory {
            recall,
            keep,
            for_its_interval,
        });
        self
    }

    /// How old a cached value may be and still be served without a fetch.
    /// Without it: the refresh interval, else zero (always fetch).
    #[must_use]
    pub fn fresh_for(mut self, age: Duration) -> Self {
        self.fresh_for = Some(age);
        self
    }

    /// How long the value is kept while nobody watches it, where ten minutes
    /// is too short: for one that is only ever asked for once at a time
    /// ([`Queries::get`]), and is good for longer.
    #[must_use]
    pub fn keep_for(mut self, age: Duration) -> Self {
        self.retain = age;
        self
    }

    /// How urgent the value is to who asks with this spec; a poll's
    /// urgency without it.
    #[must_use]
    pub fn urgency(mut self, urgency: Urgency) -> Self {
        self.urgency = urgency;
        self
    }

    /// Says that the fetch joins what it brings to the value the hub holds
    /// as it finishes ([`Queries::cached`]), what was supplied while it was
    /// out included: it is then the newest there is, and is kept.
    #[must_use]
    pub fn takes_in_supplies(mut self) -> Self {
        self.takes_in_supplies = true;
        self
    }

    /// What the connection panel calls the request: whose it is, what it
    /// is of and what is asked of it. Without it, it goes by its key.
    #[must_use]
    pub fn subject(mut self, subject: Subject) -> Self {
        self.subject = Some(subject);
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// Its subject, or its key for one.
    fn named(&self) -> Subject {
        self.subject
            .clone()
            .unwrap_or_else(|| Subject::named(self.key.as_str()))
    }

    fn freshness(&self) -> Duration {
        self.fresh_for.or(self.refresh).unwrap_or_default()
    }

    fn erased(&self) -> Fetcher {
        let fetch = self.fetch.clone();
        Rc::new(move |pace| {
            let pending = fetch(pace);
            Box::pin(async move { pending.await.map(|value| Rc::new(value) as Erased) })
        })
    }
}

/// What a watcher sees of one key.
pub struct QueryState<T> {
    /// The latest good value, kept through later failures.
    pub data: Option<Rc<T>>,
    /// The latest fetch's error, cleared by the next success.
    pub error: Option<ApiError>,
    /// When `data` arrived, in Unix milliseconds.
    pub updated_at_ms: Option<f64>,
    /// Whether a fetch is in flight.
    pub fetching: bool,
    /// Whether `data` is only a part of the value, the rest being on its
    /// way: right as far as it goes, and not what anything adds up to.
    pub partial: bool,
}

impl<T> QueryState<T> {
    /// Nothing yet: no value and no error.
    pub fn is_loading(&self) -> bool {
        self.data.is_none() && self.error.is_none()
    }
}

impl<T> Clone for QueryState<T> {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            error: self.error.clone(),
            updated_at_ms: self.updated_at_ms,
            fetching: self.fetching,
            partial: self.partial,
        }
    }
}

impl<T> Default for QueryState<T> {
    fn default() -> Self {
        Self {
            data: None,
            error: None,
            updated_at_ms: None,
            fetching: false,
            partial: false,
        }
    }
}

/// The same fetched value is equal; values are never compared by content.
impl<T> PartialEq for QueryState<T> {
    fn eq(&self, other: &Self) -> bool {
        let same_data = match (&self.data, &other.data) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_data
            && self.error == other.error
            && self.updated_at_ms == other.updated_at_ms
            && self.fetching == other.fetching
            && self.partial == other.partial
    }
}

impl<T: 'static> QueryState<T> {
    fn of(snapshot: &Snapshot, key: &str) -> Self {
        let data = snapshot.data.clone().map(|data| typed::<T>(data, key));
        let (data, error) = match data {
            Some(Err(mismatch)) => (None, Some(mismatch)),
            Some(Ok(data)) => (Some(data), snapshot.error.clone()),
            None => (None, snapshot.error.clone()),
        };
        Self {
            data,
            error,
            updated_at_ms: snapshot.updated_at_ms,
            fetching: snapshot.fetching,
            partial: snapshot.partial,
        }
    }
}

/// A key's state before it is typed for a watcher.
#[derive(Clone)]
struct Snapshot {
    data: Option<Erased>,
    error: Option<ApiError>,
    updated_at_ms: Option<f64>,
    fetching: bool,
    partial: bool,
}

fn typed<T: 'static>(data: Erased, key: &str) -> Result<Rc<T>, ApiError> {
    data.downcast::<T>()
        .map_err(|_| ApiError::invalid_request(format!("query `{key}` holds another type")))
}

/// A consumer's hold on a key. Dropping it stops watching.
#[must_use = "dropping a watch stops it"]
pub struct Watch<T> {
    state: ReadSignal<QueryState<T>>,
    lease: Lease,
}

impl<T: 'static> Watch<T> {
    /// The key's state, a signal that ends with the watch, or with the
    /// watching owner if that goes first. It may be read until the end of
    /// the turn the watch is let go in, and never after: whoever holds it
    /// takes the next watch's in the same turn.
    pub fn state(&self) -> ReadSignal<QueryState<T>> {
        self.state
    }

    /// Fetches now, unless a fetch is already in flight.
    pub fn refresh(&self) {
        if let Some(core) = self.lease.hub.upgrade() {
            core.fetch_now(&self.lease.key, Urgency::LEAST);
        }
    }

    /// Fetches now, unless a fetch is already in flight or one was answered
    /// or failed within `age`.
    pub fn refresh_older_than(&self, age: Duration) {
        if let Some(core) = self.lease.hub.upgrade()
            && !core.settled_within(&self.lease.key, age)
        {
            core.fetch_now(&self.lease.key, Urgency::LEAST);
        }
    }

    /// Keeps watching until the current owner (a widget) is cleaned up, and
    /// gives the state signal to read meanwhile.
    pub fn release_on_cleanup(self) -> ReadSignal<QueryState<T>> {
        let Self { state, lease } = self;
        cleanup(move || drop(lease));
        state
    }
}

struct Lease {
    key: String,
    id: u64,
    hub: Weak<Core>,
    /// What owns the watch's state, and nothing else.
    state: Owner,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(core) = self.hub.upgrade() {
            core.unwatch(&self.key, self.id);
            core.let_go(self.state);
        }
    }
}

/// One integration's shared requests. Cloning is cheap and shares it.
#[derive(Clone)]
pub struct Queries(Rc<Core>);

struct Core {
    me: Weak<Core>,
    status: StatusBoard,
    id: &'static str,
    label: &'static str,
    next_watcher: Cell<u64>,
    last_failure: RefCell<Option<Failure>>,
    /// When the API was last heard from: a reply, whatever it said, or its
    /// socket.
    heard_at: Cell<Option<Instant>>,
    /// What an outage left unanswered goes out by.
    turns: Turns,
    entries: RefCell<HashMap<String, Entry>>,
    /// What owns the states of the watches let go this turn.
    released: RefCell<Vec<Owner>>,
    /// Whether [`tidy`] has something to look at: a watch was let go, or a
    /// key is no longer wanted.
    untidy: Cell<bool>,
    /// [`tidy`], while it waits.
    waiting: RefCell<Option<Waker>>,
    tidying: RefCell<Option<TaskHandle>>,
    /// How often the API was heard from, and who waits for the next time.
    answers: Cell<u64>,
    listening: RefCell<Vec<Waker>>,
}

struct Entry {
    fetch: Fetcher,
    /// Tells a value equal to the one held, which is then kept.
    same: Option<Same>,
    /// Where its value is kept between two runs of the app.
    memory: Option<Memory>,
    /// The shelf is being asked for it.
    recalling: bool,
    /// The value held is the last run's: nothing newer came yet.
    recalled: bool,
    /// What the connection panel calls it.
    subject: Subject,
    data: Option<Erased>,
    /// Whether `data` is only a part of the value.
    partial: bool,
    /// Whether a fetch takes in what was supplied while it was out.
    takes_in_supplies: bool,
    error: Option<ApiError>,
    /// The latest fetch's error and when it failed, as the panel shows it.
    failure: Option<Failure>,
    updated_at: Option<Instant>,
    updated_at_ms: Option<f64>,
    settled_at: Option<Instant>,
    /// When the latest fetch went out.
    asked_at: Option<Instant>,
    /// When it is asked again after a failure, where that is not an
    /// interval after it.
    retry_at: Option<Instant>,
    /// The server does not have it: until `retry_at` it is not asked for.
    unserved: bool,
    /// The latest fetch met an API that did not answer.
    outage: bool,
    /// And the API has not been heard from since it went out: it is asked
    /// again as soon as it is.
    unanswered: bool,
    /// Fetches settled so far; a waiter waits for the count to pass its own.
    settled: u64,
    failures: u32,
    in_flight: Option<TaskHandle>,
    /// How urgent the fetch in flight is, or the last one was.
    pace: Pace,
    /// Whether a value was supplied while the fetch in flight was out: what
    /// the fetch brings is then the older of the two, and is dropped.
    superseded: bool,
    waiters: Vec<Waker>,
    watchers: Vec<Watcher>,
    poller: Option<TaskHandle>,
    idle_since: Option<Instant>,
    /// How long it is kept from then.
    retain: Duration,
}

struct Watcher {
    id: u64,
    refresh: Option<Duration>,
    urgency: Urgency,
    /// How often it asks for it while the latest fetch failed, when that is
    /// sooner.
    retry: Option<Duration>,
    /// Writes the watcher's signal; false once its owner is gone.
    push: Push,
    /// Who watches.
    holder: Holder,
}

impl Entry {
    fn new<T: 'static>(spec: &QuerySpec<T>) -> Self {
        Self {
            fetch: spec.erased(),
            same: spec.same,
            memory: spec.memory.clone(),
            recalling: false,
            recalled: false,
            subject: spec.named(),
            data: None,
            partial: false,
            takes_in_supplies: spec.takes_in_supplies,
            error: None,
            failure: None,
            updated_at: None,
            updated_at_ms: None,
            settled_at: None,
            asked_at: None,
            retry_at: None,
            unserved: false,
            outage: false,
            unanswered: false,
            settled: 0,
            failures: 0,
            in_flight: None,
            pace: Pace::default(),
            superseded: false,
            waiters: Vec::new(),
            watchers: Vec::new(),
            poller: None,
            idle_since: None,
            retain: spec.retain,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            data: self.data.clone(),
            error: self.error.clone(),
            updated_at_ms: self.updated_at_ms,
            fetching: self.in_flight.is_some(),
            partial: self.partial,
        }
    }

    /// Waiting for something to show as this run's: there is nothing, or
    /// only the last run's while the first fetch is out.
    fn is_waiting(&self) -> bool {
        self.data.is_none() || (self.recalled && self.in_flight.is_some())
    }

    fn is_fresh(&self, age: Duration, now: Instant) -> bool {
        self.data.is_some() && !self.partial && self.updated_at.is_some_and(|at| at + age > now)
    }

    /// The shortest interval any watcher asked for, as the latest fetch
    /// went.
    fn interval(&self) -> Option<Duration> {
        let failing = self.failures > 0;
        self.watchers
            .iter()
            .filter_map(|watcher| {
                let retry = watcher.retry.filter(|_| failing);
                watcher
                    .refresh
                    .map(|refresh| retry.map_or(refresh, |retry| retry.min(refresh)))
            })
            .min()
    }

    /// Whether the server lacked it so lately that it still will.
    fn is_unserved(&self, now: Instant) -> bool {
        self.unserved && self.retry_at.is_some_and(|at| at > now)
    }

    /// The most any watcher asked for.
    fn urgency(&self) -> Urgency {
        let asked = self.watchers.iter().map(|watcher| watcher.urgency);
        asked.max().unwrap_or(Urgency::LEAST)
    }

    /// How long after its latest failure it is asked again, where that is
    /// sooner than its interval; `knocks`: it is the one that knocks for an
    /// API that does not answer.
    fn retry(&self, knocks: bool) -> Option<Duration> {
        if self.data.is_some() && !self.partial && !self.recalled {
            return knocks.then(|| jittered(OUTAGE_RETRY));
        }
        // Nothing to show yet, or a part of it: sooner, backing off.
        Some(if knocks {
            backoff(self.failures, OUTAGE_RETRY)
        } else {
            doubled(self.failures)
        })
    }

    /// The latest answer came: no wait but the interval's is left.
    fn answered(&mut self) {
        self.failures = 0;
        self.retry_at = None;
        self.unserved = false;
        self.outage = false;
        self.unanswered = false;
    }

    /// Holds `value`, or goes on holding one equal to it, and keeps it for
    /// the next run, true now.
    fn hold(&mut self, value: Erased) {
        self.recalled = false;
        let kept = self
            .same
            .zip(self.data.as_deref())
            .is_some_and(|(same, held)| same(held, &*value));
        if !kept {
            self.data = Some(value);
        }
        if let (Some(memory), Some(value)) = (&self.memory, &self.data) {
            (memory.keep)(value.clone(), unix_ms());
        }
    }

    fn demanded(&self) -> bool {
        !self.watchers.is_empty() || self.in_flight.is_some()
    }

    fn evictable(&self, now: Instant) -> bool {
        !self.demanded()
            && self.waiters.is_empty()
            && self.idle_since.is_some_and(|at| at + self.retain <= now)
    }
}

/// A [`Queries`] hub that may be gone ([`Queries::downgrade`]).
#[derive(Clone)]
pub struct WeakQueries(Weak<Core>);

impl WeakQueries {
    /// The hub, while the services that own it are there.
    pub fn upgrade(&self) -> Option<Queries> {
        self.0.upgrade().map(Queries)
    }
}

impl Queries {
    /// A hub that reports to `status` as source `id` (`ferris.queries`)
    /// named `label` (`Ferris requests`).
    pub fn new(status: StatusBoard, id: &'static str, label: &'static str) -> Self {
        let queries = Self(Rc::new_cyclic(|me| Core {
            me: me.clone(),
            status,
            id,
            label,
            next_watcher: Cell::new(0),
            last_failure: RefCell::new(None),
            heard_at: Cell::new(None),
            turns: Turns::default(),
            entries: RefCell::new(HashMap::new()),
            released: RefCell::new(Vec::new()),
            untidy: Cell::new(false),
            waiting: RefCell::new(None),
            tidying: RefCell::new(None),
            answers: Cell::new(0),
            listening: RefCell::default(),
        }));
        let tidying = TaskHandle::spawn(tidy(Rc::downgrade(&queries.0)));
        *queries.0.tidying.borrow_mut() = Some(tidying);
        queries.0.publish();
        queries
    }

    /// Watches `spec`'s key: the returned state follows every fetch of it,
    /// and with a refresh interval it is refetched on it while watched.
    pub fn watch<T: 'static>(&self, spec: QuerySpec<T>) -> Watch<T> {
        let core = &self.0;
        core.evict();
        let id = core.next_watcher.get() + 1;
        core.next_watcher.set(id);
        let (owner, state) = own_state::<T>();
        let push: Push = {
            let key = spec.key.clone();
            Rc::new(move |snapshot| state.try_set(QueryState::of(snapshot, &key)))
        };
        let holder = Holder::current();
        let replaced;
        let (snapshot, started, pace) = {
            let mut entries = core.entries.borrow_mut();
            let entry = entries
                .entry(spec.key.clone())
                .or_insert_with(|| Entry::new(&spec));
            let before = entry.interval();
            entry.watchers.push(Watcher {
                id,
                refresh: spec.refresh,
                retry: spec.retry,
                urgency: spec.urgency,
                push,
                holder,
            });
            entry.idle_since = None;
            let at = now();
            let started = entry.in_flight.is_none()
                && !entry.is_fresh(spec.freshness(), at)
                && !entry.is_unserved(at);
            if started {
                core.start_fetch(&spec.key, entry, spec.urgency);
            }
            replaced = core.follow_interval(&spec.key, entry, before);
            (entry.snapshot(), started, entry.pace.clone())
        };
        drop(replaced);
        // One in flight already goes as fast as this watcher needs it.
        pace.raise(spec.urgency);
        if started {
            core.notify(&spec.key);
        } else {
            state.set(QueryState::of(&snapshot, &spec.key));
        }
        core.publish();
        Watch {
            state: state.read_only(),
            lease: Lease {
                key: spec.key,
                id,
                hub: Rc::downgrade(core),
                state: owner,
            },
        }
    }

    /// `spec`'s value: a fresh cached one at once, else the result of the
    /// fetch in flight, else of a new one.
    pub async fn get<T: 'static>(&self, spec: QuerySpec<T>) -> Result<Rc<T>, ApiError> {
        let pace = Pace::of(spec.urgency);
        self.get_at(spec, &pace).await
    }

    /// [`Self::get`] as urgently as `pace` says, whatever the spec does:
    /// what a query's own fetch asks for another request with, which then
    /// is hurried whenever that query is.
    pub async fn get_at<T: 'static>(
        &self,
        spec: QuerySpec<T>,
        pace: &Pace,
    ) -> Result<Rc<T>, ApiError> {
        let core = &self.0;
        core.evict();
        let (target, started) = {
            let mut entries = core.entries.borrow_mut();
            let entry = entries
                .entry(spec.key.clone())
                .or_insert_with(|| Entry::new(&spec));
            if entry.is_fresh(spec.freshness(), now())
                && let Some(data) = &entry.data
            {
                return typed(data.clone(), &spec.key);
            }
            let started = entry.in_flight.is_none();
            if started {
                core.start_fetch(&spec.key, entry, pace.urgency());
            }
            (entry.settled + 1, started)
        };
        if started {
            core.notify(&spec.key);
            core.publish();
        }
        let me = Rc::downgrade(core);
        settled(&me, &spec.key, target, pace).await;
        let gone = || ApiError::network("the data services shut down");
        let core = me.upgrade().ok_or_else(gone)?;
        let entries = core.entries.borrow();
        let entry = entries.get(&spec.key).ok_or_else(gone)?;
        if let Some(error) = &entry.error {
            return Err(error.clone());
        }
        let data = entry
            .data
            .clone()
            .ok_or_else(|| ApiError::network("the request was abandoned"))?;
        typed(data, &spec.key)
    }

    /// `spec`'s value from the app's last run, while nothing newer has come:
    /// for a caller who can do something with an old answer meanwhile.
    /// `None` when none was kept, or once this run has its own ([`Self::get`]
    /// gives it). Asks for the key as [`Self::get`] does if nobody has.
    pub async fn recalled<T: 'static>(&self, spec: QuerySpec<T>) -> Option<Rc<T>> {
        let core = &self.0;
        spec.memory.as_ref()?;
        let started = {
            let mut entries = core.entries.borrow_mut();
            let entry = entries
                .entry(spec.key.clone())
                .or_insert_with(|| Entry::new(&spec));
            let started = entry.settled == 0 && entry.in_flight.is_none();
            if started {
                core.start_fetch(&spec.key, entry, spec.urgency);
            }
            started
        };
        if started {
            core.notify(&spec.key);
            core.publish();
        }
        let me = Rc::downgrade(core);
        let pace = Pace::of(spec.urgency);
        until(&me, &spec.key, &pace, |entry| !entry.recalling).await;
        let core = me.upgrade()?;
        let entries = core.entries.borrow();
        let entry = entries.get(&spec.key).filter(|entry| entry.recalled)?;
        typed(entry.data.clone()?, &spec.key).ok()
    }

    /// The hub, held without keeping it alive: what a query's own fetch
    /// holds to ask the hub for another request (one several reports are
    /// read from), since the hub holds the fetch.
    pub fn downgrade(&self) -> WeakQueries {
        WeakQueries(Rc::downgrade(&self.0))
    }

    /// The cached value of `key`, without fetching.
    pub fn cached<T: 'static>(&self, key: &str) -> Option<Rc<T>> {
        let data = self.0.entries.borrow().get(key)?.data.clone()?;
        typed(data, key).ok()
    }

    /// Fetches `key` now, unless a fetch is already in flight.
    pub fn refresh(&self, key: &str) {
        self.0.fetch_now(key, Urgency::LEAST);
    }

    /// [`Self::refresh`] at least as urgently as `urgency`; a fetch that
    /// is in flight already is hurried to it.
    pub fn refresh_at(&self, key: &str, urgency: Urgency) {
        self.0.fetch_now(key, urgency);
    }

    /// The API is there, as something else than a request says (its socket
    /// took a subscription): what an outage left unanswered is asked again.
    pub fn reachable(&self) {
        self.0.heard();
    }

    /// Gives `key` the value `value`, as a fetch of it would have: what a
    /// stream of the same data brings. Its watchers get it, its error is
    /// cleared, its next poll is an interval from now, and a fetch of it in
    /// flight is dropped when it lands (it asked before this value was made).
    /// `false`, and nothing kept, for a key nobody has asked for: there is
    /// nobody to give it to, and whoever asks next fetches it.
    ///
    /// `T` must be the type the key's fetch gives: a watcher of another
    /// type reads the value as a mismatch.
    pub fn supply<T: 'static>(&self, key: &str, value: T) -> bool {
        let core = &self.0;
        let changed = {
            let mut entries = core.entries.borrow_mut();
            let Some(entry) = entries.get_mut(key) else {
                return false;
            };
            // What the hub's health is read from.
            let changed = entry.failures > 0 || entry.data.is_none();
            let at = now();
            entry.hold(Rc::new(value));
            entry.partial = false;
            entry.error = None;
            entry.failure = None;
            entry.answered();
            entry.updated_at = Some(at);
            entry.updated_at_ms = Some(unix_ms());
            entry.settled_at = Some(at);
            entry.superseded = entry.in_flight.is_some();
            changed
        };
        core.notify(key);
        // A stream supplies often: the board hears of it only when it
        // changes what the hub reports.
        if changed {
            core.publish();
        }
        true
    }

    /// Gives `key` the part `value` of its value, the rest of which a fetch
    /// is to bring: watchers get it as that ([`QueryState::partial`]), in
    /// place of the value they had, if any (one found to miss something).
    /// It is no fetch's answer: the fetch in flight goes on, and a failed
    /// one is tried again as for a key with no value. `false`, and nothing
    /// kept, for a key nobody has asked for.
    pub fn supply_part<T: 'static>(&self, key: &str, value: T) -> bool {
        let core = &self.0;
        let first = {
            let mut entries = core.entries.borrow_mut();
            let Some(entry) = entries.get_mut(key) else {
                return false;
            };
            entry.partial = true;
            entry.updated_at_ms = Some(unix_ms());
            entry.data.replace(Rc::new(value) as Erased).is_none()
        };
        core.notify(key);
        if first {
            core.publish();
        }
        true
    }

    /// Whether what is held of `key` is only a part of its value
    /// ([`Self::supply_part`]).
    pub fn is_partial(&self, key: &str) -> bool {
        let entries = self.0.entries.borrow();
        entries.get(key).is_some_and(|entry| entry.partial)
    }

    /// How often the API was heard from so far: a reply, or its
    /// socket.
    pub fn answers(&self) -> u64 {
        self.0.answers.get()
    }

    /// Waits until the API was heard from more often than `seen`
    /// ([`Self::answers`]).
    pub async fn answered_since(&self, seen: u64) {
        poll_fn(|cx| {
            if self.answers() > seen {
                return Poll::Ready(());
            }
            let mut listening = self.0.listening.borrow_mut();
            if !listening.iter().any(|waker| waker.will_wake(cx.waker())) {
                listening.push(cx.waker().clone());
            }
            Poll::Pending
        })
        .await;
    }

    /// The hub in full, as it stands now: its report, and every watched
    /// request with who watches it and when its value last came. Read from
    /// the hub's own entries, so it costs nothing until something asks (the
    /// open connection panel).
    pub fn details(&self) -> SourceDetails {
        let core = &self.0;
        let mut feeds: Vec<Feed> = core
            .entries
            .borrow()
            .iter()
            .filter(|(_, entry)| !entry.watchers.is_empty())
            .map(|(key, entry)| Feed {
                key: key.clone(),
                subject: entry.subject.clone(),
                state: FeedState::Request {
                    loaded: !entry.is_waiting(),
                    fetching: entry.in_flight.is_some(),
                    failures: entry.failures,
                    every: entry.interval(),
                },
                held: Held::of(entry.watchers.iter().map(|watcher| &watcher.holder)),
                last_data_ms: entry.updated_at_ms,
                failure: entry.failure.clone(),
            })
            .collect();
        // The entries are a hash map: by key, so the order never jumps.
        feeds.sort_by(|a, b| a.key.cmp(&b.key));
        SourceDetails {
            status: core.describe(),
            transport: Transport::Http,
            link: None,
            feeds,
        }
    }

    /// Drops every key and abandons every request.
    pub fn shutdown(&self) {
        let entries = std::mem::take(&mut *self.0.entries.borrow_mut());
        for entry in entries.values() {
            for waiter in &entry.waiters {
                waiter.wake_by_ref();
            }
        }
        drop(entries);
        self.0.publish();
    }
}

impl Core {
    /// Starts a fetch of `key` as urgent as `urgency`, or as its keenest
    /// watcher needs it.
    fn start_fetch(&self, key: &str, entry: &mut Entry, urgency: Urgency) {
        let pace = Pace::of(urgency.max(entry.urgency()));
        entry.pace = pace.clone();
        let fetch = entry.fetch.clone();
        let (me, key, label) = (self.me.clone(), key.to_owned(), self.label);
        entry.asked_at = Some(now());
        // Once per key: by the second fetch the shelf has nothing to add.
        let first = entry.settled == 0 && entry.data.is_none();
        let memory = entry.memory.clone().filter(|_| first);
        entry.recalling = memory.is_some();
        entry.in_flight = Some(TaskHandle::spawn(async move {
            if let Some(memory) = memory {
                let found = (memory.recall)().await;
                let Some(core) = me.upgrade() else {
                    return;
                };
                if core.recall(&key, found) {
                    return;
                }
            }
            // The fetch is the consumer's code: a panic in it settles this
            // fetch as failed instead of killing the task unsettled.
            let result = match contain(|| fetch(pace)) {
                Ok(pending) => contained(pending).await,
                Err(panic) => Err(panic),
            }
            .unwrap_or_else(|panic| {
                log::error!("{label}: fetching `{key}` panicked: {panic}");
                Err(ApiError::panicked(format!("the fetch panicked: {panic}")))
            });
            if let Some(core) = me.upgrade() {
                core.settle(&key, result);
            }
        }));
    }

    /// What the shelf had under `key`: the value and when it was true (Unix
    /// ms). True when that settles the fetch under way, which has nothing
    /// left to ask.
    fn recall(&self, key: &str, found: Option<(Erased, f64)>) -> bool {
        let (waiters, settles) = {
            let mut entries = self.entries.borrow_mut();
            let Some(entry) = entries.get_mut(key) else {
                return true;
            };
            entry.recalling = false;
            let mut settles = false;
            // A stream may have brought a newer one meanwhile.
            if let Some((value, at_ms)) = found.filter(|_| entry.data.is_none()) {
                let age = Duration::try_from_secs_f64((unix_ms() - at_ms) / 1_000.0);
                // A clock that cannot say that long ago says it is due.
                let at = age.ok().and_then(|age| now().checked_sub(age));
                entry.data = Some(value);
                entry.recalled = true;
                entry.updated_at_ms = Some(at_ms);
                let counts = entry
                    .memory
                    .as_ref()
                    .is_some_and(|how| how.for_its_interval);
                if counts {
                    entry.updated_at = at;
                    settles = entry
                        .interval()
                        .is_some_and(|age| entry.is_fresh(age, now()));
                }
                if settles {
                    entry.settled_at = at;
                    entry.settled += 1;
                    // This task's own handle: the executor drops it after
                    // this poll.
                    entry.in_flight = None;
                    if !entry.demanded() {
                        entry.idle_since = Some(now());
                        self.untidy.set(true);
                    }
                }
            }
            (std::mem::take(&mut entry.waiters), settles)
        };
        for waiter in waiters {
            waiter.wake();
        }
        self.wake_tidy();
        // What the watchers do with it (the capabilities have every widget
        // ask for its data) is not for before the first frame.
        let (me, key) = (self.me.clone(), key.to_owned());
        Owner::detached().run(|| {
            spawn(async move {
                first_frame().await;
                if let Some(core) = me.upgrade() {
                    core.notify(&key);
                    core.publish();
                }
            });
        });
        settles
    }

    /// Starts a fetch of `key` unless one is in flight, which is hurried to
    /// `urgency`; the settle count to wait for.
    fn fetch_now(&self, key: &str, urgency: Urgency) -> Option<u64> {
        let (target, started, pace) = {
            let mut entries = self.entries.borrow_mut();
            let entry = entries.get_mut(key)?;
            let started = entry.in_flight.is_none();
            if started {
                self.start_fetch(key, entry, urgency);
            }
            (entry.settled + 1, started, entry.pace.clone())
        };
        pace.raise(urgency);
        if started {
            self.notify(key);
            self.publish();
        }
        Some(target)
    }

    /// Whether a fetch of `key` was answered or failed within `age`, or found
    /// that the server does not have it, which holds for longer.
    fn settled_within(&self, key: &str, age: Duration) -> bool {
        let entries = self.entries.borrow();
        let Some(entry) = entries.get(key) else {
            return false;
        };
        let now = now();
        entry.is_unserved(now) || entry.settled_at.is_some_and(|at| at + age > now)
    }

    /// Has `entry`, which was polled every `before`, polled as it is now
    /// asked for: a poll already waiting waits no longer than a new, shorter
    /// interval. The wait given up, to drop once the entries are let go.
    fn follow_interval(
        &self,
        key: &str,
        entry: &mut Entry,
        before: Option<Duration>,
    ) -> Option<TaskHandle> {
        let interval = entry.interval()?;
        let waits_longer = before.is_none_or(|before| interval < before);
        if entry.poller.is_some() && !waits_longer {
            return None;
        }
        entry.poller.replace(self.poll(key.to_owned()))
    }

    fn settle(&self, key: &str, result: Result<Erased, ApiError>) {
        let replaced;
        let outage = result.as_ref().is_err_and(ApiError::is_outage);
        // A request refused before it was sent says nothing of the API.
        let heard = match &result {
            Ok(_) => true,
            Err(error) => error.status.is_some() && !outage,
        };
        let waiters = {
            let mut entries = self.entries.borrow_mut();
            // Unless another key is about to, this one knocks.
            let at = now();
            let knocks = outage
                && !entries.iter().any(|(other, entry)| {
                    let soon = |retry: Instant| retry > at && retry <= at + OUTAGE_RETRY;
                    let waits = entry.outage && entry.poller.is_some();
                    waits && entry.retry_at.is_some_and(soon) && other != key
                });
            let Some(entry) = entries.get_mut(key) else {
                return;
            };
            let before = entry.interval();
            // This task's own handle: the executor drops it after this poll.
            entry.in_flight = None;
            entry.settled += 1;
            match result {
                // A value was supplied while this fetch was out: it is the
                // newer one, whatever the fetch came back with.
                _ if std::mem::take(&mut entry.superseded) && !entry.takes_in_supplies => {}
                Ok(value) => {
                    entry.settled_at = Some(at);
                    entry.hold(value);
                    entry.partial = false;
                    entry.error = None;
                    entry.failure = None;
                    entry.answered();
                    entry.updated_at = Some(at);
                    entry.updated_at_ms = Some(unix_ms());
                }
                Err(error) => {
                    log::debug!("{}: {key}: {error}", self.label);
                    entry.settled_at = Some(at);
                    entry.failures += 1;
                    entry.outage = outage;
                    entry.unanswered = outage && self.heard_at.get() <= entry.asked_at;
                    // Before the API was ever heard from, the one that knocks
                    // asks for all: the last run's answers may have sent many
                    // out at once.
                    let waits = outage && !knocks && self.heard_at.get().is_none();
                    entry.unserved = error.is_unserved();
                    let retry = if entry.unserved {
                        Some(UNSERVED_RETRY)
                    } else if waits {
                        None
                    } else {
                        entry.retry(knocks)
                    };
                    entry.retry_at = retry.map(|wait| at + wait);
                    let failure = Failure::from(&error);
                    *self.last_failure.borrow_mut() = Some(failure.clone());
                    entry.failure = Some(failure);
                    entry.error = Some(error);
                }
            }
            // Failing, it may be asked for sooner than it was.
            replaced = self.follow_interval(key, entry, before);
            if !entry.demanded() {
                entry.idle_since = Some(at);
                self.untidy.set(true);
            }
            std::mem::take(&mut entry.waiters)
        };
        drop(replaced);
        for waiter in waiters {
            waiter.wake();
        }
        self.notify(key);
        self.publish();
        self.wake_tidy();
        if heard {
            self.heard();
        }
    }

    /// The API was just heard from: every watched key it left unanswered is
    /// asked again now, the ones with nothing to show first, each in its
    /// turn.
    fn heard(&self) {
        self.heard_at.set(Some(now()));
        self.answers.set(self.answers.get() + 1);
        for waker in self.listening.take() {
            waker.wake();
        }
        let mut entries = self.entries.borrow_mut();
        let mut waiting: Vec<(&String, &mut Entry)> = entries
            .iter_mut()
            .filter(|(_, entry)| entry.unanswered && entry.poller.is_some())
            .collect();
        waiting.sort_by(|(a, x), (b, y)| (x.data.is_some(), a).cmp(&(y.data.is_some(), b)));
        let mut waits = Vec::with_capacity(waiting.len());
        for (key, entry) in waiting {
            entry.unanswered = false;
            entry.retry_at = Some(self.turns.next());
            // The one before it sleeps until the old time.
            waits.extend(entry.poller.replace(self.poll(key.clone())));
        }
        drop(entries);
        drop(waits);
    }

    /// Pushes `key`'s state to its watchers, dropping those whose owner is
    /// gone. A push runs the watcher's bindings; one that panics misses
    /// this update and the rest still get it.
    fn notify(&self, key: &str) {
        let (snapshot, pushes) = {
            let entries = self.entries.borrow();
            let Some(entry) = entries.get(key) else {
                return;
            };
            let pushes: Vec<(u64, Push)> = entry
                .watchers
                .iter()
                .map(|watcher| (watcher.id, watcher.push.clone()))
                .collect();
            (entry.snapshot(), pushes)
        };
        for (id, push) in pushes {
            match contain(|| push(&snapshot)) {
                Ok(true) => {}
                Ok(false) => self.unwatch(key, id),
                Err(panic) => {
                    log::error!("{}: a watcher of `{key}` panicked: {panic}", self.label);
                }
            }
        }
    }

    fn unwatch(&self, key: &str, id: u64) {
        let removed = {
            let mut entries = self.entries.borrow_mut();
            let Some(entry) = entries.get_mut(key) else {
                return;
            };
            let Some(index) = entry.watchers.iter().position(|watcher| watcher.id == id) else {
                return;
            };
            let removed = entry.watchers.remove(index);
            if entry.interval().is_none() {
                entry.poller = None;
            }
            if entry.watchers.is_empty() {
                // Nobody waits for the answer: abandon the request.
                if entry.waiters.is_empty() {
                    entry.in_flight = None;
                }
                entry.idle_since = Some(now());
                self.untidy.set(true);
            }
            removed
        };
        drop(removed);
        self.publish();
        self.wake_tidy();
    }

    /// Lets the state `owner` owns go on the engine's next turn, unless it
    /// went with the owner it was made under.
    fn let_go(&self, owner: Owner) {
        if owner.is_live() {
            self.released.borrow_mut().push(owner);
            self.untidy.set(true);
            self.wake_tidy();
        }
    }

    /// Has [`tidy`] look again, when there is something for it.
    fn wake_tidy(&self) {
        if !self.untidy.get() {
            return;
        }
        let waiting = self.waiting.borrow_mut().take();
        if let Some(task) = waiting {
            task.wake();
        }
    }

    /// The task that refetches `key` on its interval while watched.
    fn poll(&self, key: String) -> TaskHandle {
        let me = self.me.clone();
        TaskHandle::spawn(async move {
            loop {
                let Some(due) = me.upgrade().and_then(|core| core.next_poll(&key)) else {
                    return;
                };
                timer_until(due).await;
                let target = {
                    let Some(core) = me.upgrade() else {
                        return;
                    };
                    // A value supplied meanwhile is as good as a fetch: the
                    // wait starts over from it.
                    match core.next_poll(&key) {
                        None => return,
                        Some(next) if next > now() => continue,
                        Some(_) => {}
                    }
                    let Some(target) = core.fetch_now(&key, Urgency::LEAST) else {
                        return;
                    };
                    target
                };
                settled(&me, &key, target, &Pace::of(Urgency::LEAST)).await;
            }
        })
    }

    fn next_poll(&self, key: &str) -> Option<Instant> {
        let entries = self.entries.borrow();
        let entry = entries.get(key)?;
        let interval = entry.interval()?;
        if entry.unserved {
            return entry.retry_at;
        }
        let Some(settled_at) = entry.settled_at else {
            return Some(now());
        };
        let due = settled_at + interval;
        Some(entry.retry_at.map_or(due, |retry| retry.min(due)))
    }

    fn evict(&self) {
        let now = now();
        let evicted: Vec<Entry> = {
            let mut entries = self.entries.borrow_mut();
            entries
                .extract_if(|_, entry| entry.evictable(now))
                .map(|(_, entry)| entry)
                .collect()
        };
        drop(evicted);
    }

    /// When the next unwatched value has been kept long enough.
    fn next_eviction(&self) -> Option<Instant> {
        let entries = self.entries.borrow();
        let idle = entries
            .values()
            .filter(|entry| !entry.demanded() && entry.waiters.is_empty());
        idle.filter_map(|entry| Some(entry.idle_since? + entry.retain))
            .min()
    }

    /// Whether there is something to tidy; `cx` hears when there is.
    fn poll_untidy(&self, cx: &Context<'_>) -> Poll<()> {
        if self.untidy.replace(false) {
            return Poll::Ready(());
        }
        *self.waiting.borrow_mut() = Some(cx.waker().clone());
        Poll::Pending
    }

    fn publish(&self) {
        let status = self.describe();
        self.status.publish(status);
    }

    fn describe(&self) -> SourceStatus {
        let entries = self.entries.borrow();
        let demanded: Vec<&Entry> = entries.values().filter(|entry| entry.demanded()).collect();
        let demand = demanded.len();
        let health = if demand == 0 {
            Health::Idle
        } else if demanded.iter().any(|entry| entry.failures >= FAILING_AFTER) {
            Health::Failing
        } else if demanded.iter().any(|entry| entry.failures > 0) {
            Health::Degraded
        } else if demanded.iter().any(|entry| entry.is_waiting()) {
            Health::Pending
        } else {
            Health::Healthy
        };
        let watched = entries
            .values()
            .filter(|entry| !entry.watchers.is_empty())
            .count();
        let loading = entries
            .values()
            .filter(|entry| entry.in_flight.is_some())
            .count();
        SourceStatus {
            id: self.id,
            label: self.label,
            health,
            demand,
            summary: format!("{watched} watched · {loading} loading"),
            last_failure: self.last_failure.borrow().clone(),
            unrouted: Unrouted::default(),
        }
    }
}

/// A state for one watch, and what owns it: a memo that only makes the state,
/// since a memo is an owner of its own that also goes with the current one.
fn own_state<T: 'static>() -> (Owner, Signal<QueryState<T>>) {
    let make = || (Owner::current(), signal(QueryState::default()));
    // Under an owner that is gone the memo never runs, and a state made
    // there is gone too.
    computed(make).try_get().unwrap_or_else(make)
}

/// Lets go of what a hub no longer needs, for as long as the hub lives: the
/// states of the watches released in the last turn, whose readers have moved
/// on by now, and the values nobody has watched for [`RETAIN`]. It sleeps
/// until the first of those is due, and with none until it is woken.
async fn tidy(me: Weak<Core>) {
    loop {
        let next = {
            let Some(core) = me.upgrade() else {
                return;
            };
            let released = std::mem::take(&mut *core.released.borrow_mut());
            for state in released {
                state.dispose();
            }
            core.evict();
            core.next_eviction()
        };
        let mut due = pin!(async move {
            match next {
                Some(at) => timer_until(at).await,
                None => std::future::pending().await,
            }
        });
        poll_fn(|cx| match me.upgrade() {
            Some(core) if core.poll_untidy(cx).is_pending() => due.as_mut().poll(cx),
            _ => Poll::Ready(()),
        })
        .await;
    }
}

/// Waits until `key` has settled `target` fetches, or its fetch was
/// abandoned, or the key or hub is gone. While it waits the fetch is at
/// least as urgent as `pace`.
async fn settled(me: &Weak<Core>, key: &str, target: u64, pace: &Pace) {
    until(me, key, pace, |entry| entry.settled >= target).await;
}

/// Waits until `done` with `key`, or its fetch was abandoned, or the key or
/// hub is gone, the fetch meanwhile at least as urgent as `pace`.
async fn until(me: &Weak<Core>, key: &str, pace: &Pace, done: impl Fn(&Entry) -> bool) {
    let raised = PaceWatch::new(pace);
    poll_fn(|cx| {
        let Some(core) = me.upgrade() else {
            return Poll::Ready(());
        };
        raised.wake_in(cx);
        let fetching = core
            .entries
            .borrow()
            .get(key)
            .map(|entry| entry.pace.clone());
        if let Some(fetching) = fetching {
            fetching.raise(pace.urgency());
        }
        let mut entries = core.entries.borrow_mut();
        match entries.get_mut(key) {
            Some(entry) if !done(entry) && entry.in_flight.is_some() => {
                if !entry
                    .waiters
                    .iter()
                    .any(|waiter| waiter.will_wake(cx.waker()))
                {
                    entry.waiters.push(cx.waker().clone());
                }
                Poll::Pending
            }
            _ => Poll::Ready(()),
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use nsh_core::time::Clock;
    use nsh_engine::EngineConfig;
    use nsh_testing::{Headless, MemoryStorage};

    use super::*;

    const KEY: &str = "statistics";
    /// Long enough for the engine's next turn.
    const TURN: Duration = Duration::from_millis(10);

    /// A hub, and a key of it whose fetch never answers: what it holds is
    /// what a test supplies.
    fn hub() -> Queries {
        Queries::new(StatusBoard::new(), "test.queries", "Test requests")
    }

    fn watch(queries: &Queries) -> Watch<u32> {
        queries.watch(QuerySpec::new(KEY, std::future::pending))
    }

    /// Gives the key `value`, and says whether it is still kept.
    fn give(queries: &Queries, value: u32) -> Weak<u32> {
        queries.supply(KEY, value);
        let kept = queries.cached::<u32>(KEY).map(|kept| Rc::downgrade(&kept));
        kept.unwrap_or_default()
    }

    fn alive(value: &Weak<u32>) -> bool {
        value.strong_count() > 0
    }

    /// Counts the runs of a reader of `state` under the current owner, and
    /// what it read last.
    fn reader(state: ReadSignal<QueryState<u32>>) -> Rc<Cell<(u32, Option<u32>)>> {
        let seen = Rc::new(Cell::new((0, None)));
        let read = seen.clone();
        effect(move || {
            let value = state.with(|state| state.data.as_deref().copied());
            read.set((read.get().0 + 1, value));
        });
        seen
    }

    /// Runs `scenario` in the app, and shows what it ends with.
    fn play(scenario: impl Future<Output = String> + 'static) -> impl IntoElement {
        let said = signal("playing".to_owned());
        spawn(async move { said.set(scenario.await) });
        text(move || said.get())
    }

    /// Plays the scenario `root` shows for `time` on a clock that moves only
    /// so far, to its end.
    fn plays(root: nsh_core::element::Root, time: Duration) {
        let mut config = EngineConfig::new(root);
        config.storage = Some(MemoryStorage::new([]));
        config.clock = Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).expect("the app starts");
        app.run_for(time).expect("the clock moves");
        app.wait_for("as it should").expect("the scenario held");
    }

    /// Ends a scenario: `held` is what must hold, each with what it is.
    fn verdict(held: &[(bool, &str)]) -> String {
        match held.iter().find(|(held, _)| !held) {
            Some((_, what)) => format!("not so: {what}"),
            None => "as it should".to_owned(),
        }
    }

    #[test]
    fn a_released_watch_keeps_no_value_whoever_owns_it() {
        #[component]
        fn Scenario() -> impl IntoElement {
            // The scenario's owner lives as long as the app, as the market
            // directory's does.
            let owner = Owner::current();
            play(async move {
                let queries = hub();
                let mut old = Vec::new();
                for value in 0..3 {
                    let watch = owner.run(|| watch(&queries));
                    old.push(give(&queries, value));
                    drop(watch);
                    timer(TURN).await;
                }
                let kept: Vec<bool> = old.iter().map(alive).collect();
                verdict(&[
                    (!kept[0] && !kept[1], "a released watch keeps nothing"),
                    (kept[2], "the hub keeps the last value"),
                ])
            })
        }
        plays(nsh_testing::windowed_root::<Scenario>(), TURN * 10);
    }

    #[test]
    fn a_watch_whose_owner_ended_keeps_no_value_either() {
        #[component]
        fn Scenario() -> impl IntoElement {
            play(async move {
                let queries = hub();
                let (owner, held) = nsh_core::element::create_root(|| watch(&queries));
                let first = give(&queries, 1);
                owner.dispose();
                let second = give(&queries, 2);
                let gone = !alive(&first);
                drop(held);
                timer(TURN).await;
                verdict(&[
                    (gone, "its value goes with its owner"),
                    (alive(&second), "the hub keeps the last value"),
                ])
            })
        }
        plays(nsh_testing::windowed_root::<Scenario>(), TURN * 10);
    }

    #[test]
    fn a_reader_of_a_released_watch_hears_nothing_and_reads_on_for_the_turn() {
        #[component]
        fn Scenario() -> impl IntoElement {
            let owner = Owner::current();
            play(async move {
                let queries = hub();
                let watch = owner.run(|| watch(&queries));
                give(&queries, 7);
                let state = watch.state();
                let seen = owner.run(|| reader(state));
                let before = seen.get();
                drop(watch);
                let still = state.with_untracked(|state| state.data.as_deref().copied());
                timer(TURN).await;
                give(&queries, 8);
                timer(TURN).await;
                verdict(&[
                    (before == (1, Some(7)), "the reader read the value once"),
                    (still == Some(7), "the state reads on for the turn"),
                    (seen.get() == before, "the reader never ran again"),
                    (state.try_get().is_none(), "the state is gone after it"),
                ])
            })
        }
        plays(nsh_testing::windowed_root::<Scenario>(), TURN * 10);
    }

    #[test]
    fn a_watcher_that_leaves_takes_nothing_from_the_one_that_stays() {
        #[component]
        fn Scenario() -> impl IntoElement {
            let owner = Owner::current();
            play(async move {
                let queries = hub();
                let (leaves, stays) = owner.run(|| (watch(&queries), watch(&queries)));
                give(&queries, 1);
                let (left, stayed) = owner.run(|| (reader(leaves.state()), reader(stays.state())));
                drop(leaves);
                timer(TURN).await;
                let between = stayed.get();
                give(&queries, 2);
                // Watched, a value stays however long nothing new comes.
                timer(RETAIN * 2).await;
                verdict(&[
                    (
                        left.get() == (1, Some(1)),
                        "the one that left heard nothing",
                    ),
                    (between == (1, Some(1)), "the other did not hear it leave"),
                    (stayed.get() == (2, Some(2)), "and hears what comes next"),
                    (queries.cached::<u32>(KEY).is_some(), "the value is kept"),
                ])
            })
        }
        plays(
            nsh_testing::windowed_root::<Scenario>(),
            RETAIN * 2 + TURN * 10,
        );
    }

    #[test]
    fn an_unwatched_value_goes_after_ten_minutes_with_nothing_asked_meanwhile() {
        #[component]
        fn Scenario() -> impl IntoElement {
            let owner = Owner::current();
            play(async move {
                let queries = hub();
                let first = owner.run(|| watch(&queries));
                let value = give(&queries, 1);
                drop(first);
                timer(RETAIN - TURN).await;
                let kept = alive(&value);
                // Watched again in time, it is kept anew from its release.
                let again = owner.run(|| watch(&queries));
                timer(TURN * 2).await;
                let watched = alive(&value);
                drop(again);
                timer(RETAIN - TURN).await;
                let renewed = alive(&value);
                timer(TURN * 2).await;
                verdict(&[
                    (kept, "it is kept for the next widget"),
                    (watched, "a watched value does not go"),
                    (renewed, "its ten minutes start over"),
                    (!alive(&value), "then it goes, by itself"),
                ])
            })
        }
        plays(
            nsh_testing::windowed_root::<Scenario>(),
            RETAIN * 2 + TURN * 10,
        );
    }
}

#[cfg(test)]
mod outage_tests {
    use std::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        time::SystemTime,
    };

    use nsh_core::time::Clock;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    use super::*;

    const EVERY: Duration = Duration::from_secs(5 * 60);

    fn start(root: nsh_core::element::Root) -> Headless {
        let mut config = EngineConfig::new(root);
        config.clock = Clock::manual(SystemTime::now());
        Headless::start(config).expect("the app starts")
    }

    fn secs(app: &mut Headless, secs: u64) {
        app.run_for(Duration::from_secs(secs)).unwrap();
    }

    fn hub() -> Queries {
        let hub = Queries::new(StatusBoard::new(), "test.queries", "Test requests");
        // Lives as long as the app.
        provide_context(hub.clone());
        hub
    }

    static UP: AtomicBool = AtomicBool::new(false);
    static KNOCKS: AtomicUsize = AtomicUsize::new(0);

    /// Ten requests of an API that answers while [`UP`], and a button that
    /// says it was heard from.
    #[component]
    fn Ten() -> impl IntoElement {
        let hub = hub();
        let states: Vec<_> = (0..10)
            .map(|at| {
                let spec = QuerySpec::new(format!("key {at}"), || async {
                    KNOCKS.fetch_add(1, Ordering::SeqCst);
                    if UP.load(Ordering::SeqCst) {
                        Ok(())
                    } else {
                        Err(ApiError::network("offline"))
                    }
                });
                hub.watch(spec.refresh_every(EVERY)).release_on_cleanup()
            })
            .collect();
        let answered = move || {
            let have = states
                .iter()
                .filter(|state| state.with(|state| state.data.is_some()));
            format!("{} answered", have.count())
        };
        view().child(text(answered)).child(
            view()
                .test_id("heard")
                .on_press(move || hub.reachable())
                .child(text("heard")),
        )
    }

    #[test]
    fn keys_an_outage_leaves_unanswered_knock_together_and_all_ask_once_one_is() {
        let mut app = start(nsh_testing::windowed_root::<Ten>());
        // Never heard from: they ask once each, then one knocks for them,
        // after a second and after two more.
        secs(&mut app, 5);
        assert_eq!(KNOCKS.load(Ordering::SeqCst), 12);
        secs(&mut app, 295);
        let knocks = KNOCKS.load(Ordering::SeqCst);
        // Settled: a knock in about eight seconds, and what the ten ask at
        // their own intervals.
        secs(&mut app, 300);
        let more = KNOCKS.load(Ordering::SeqCst) - knocks;
        assert!((35..=65).contains(&more), "{more} knocks");

        // Heard from, but still unable to answer: once more each, no loop.
        let knocks = KNOCKS.load(Ordering::SeqCst);
        app.press("id:heard").unwrap();
        secs(&mut app, 2);
        let more = KNOCKS.load(Ordering::SeqCst) - knocks;
        assert!((10..=12).contains(&more), "{more} knocks");

        UP.store(true, Ordering::SeqCst);
        secs(&mut app, 12);
        // The first answer had the rest asked at once.
        assert!(app.shows("10 answered"));
        let knocks = KNOCKS.load(Ordering::SeqCst);
        secs(&mut app, 200);
        assert_eq!(KNOCKS.load(Ordering::SeqCst), knocks);
    }

    static LATE: AtomicUsize = AtomicUsize::new(0);

    /// One request that never answers in time beside one that always does.
    #[component]
    fn Late() -> impl IntoElement {
        let hub = hub();
        let late = QuerySpec::new("late", || async {
            LATE.fetch_add(1, Ordering::SeqCst);
            timer(Duration::from_secs(5)).await;
            Err::<(), _>(ApiError::timeout(Duration::from_secs(5)))
        });
        let well = QuerySpec::new("well", || async { Ok(()) });
        let _ = hub.watch(late.refresh_every(EVERY)).release_on_cleanup();
        let _ = hub
            .watch(well.refresh_every(Duration::from_secs(1)))
            .release_on_cleanup();
        text("both")
    }

    #[test]
    fn a_key_that_alone_goes_unanswered_is_not_asked_at_every_other_answer() {
        let mut app = start(nsh_testing::windowed_root::<Late>());
        secs(&mut app, 120);
        let asked = LATE.load(Ordering::SeqCst);
        // Five seconds to run out of time and six to eight to wait.
        assert!((8..=14).contains(&asked), "{asked} times");
    }

    static ROUTE: AtomicBool = AtomicBool::new(false);
    static LACKING: AtomicUsize = AtomicUsize::new(0);
    static LOOKING: AtomicUsize = AtomicUsize::new(0);

    /// A request every five seconds of a route the server gets with
    /// [`ROUTE`], one of something nobody has, and a button that watches the
    /// first anew.
    #[component]
    fn Older() -> impl IntoElement {
        const OFTEN: Duration = Duration::from_secs(5);
        let hub = hub();
        let route = || {
            let spec = QuerySpec::new("route", || async {
                LACKING.fetch_add(1, Ordering::SeqCst);
                if ROUTE.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err(ApiError::api(Some(404), "HTTP_ERROR", "HTTP 404"))
                }
            });
            spec.refresh_every(OFTEN)
        };
        let person = QuerySpec::new("person", || async {
            LOOKING.fetch_add(1, Ordering::SeqCst);
            Err::<(), _>(ApiError::api(Some(404), "NOT_FOUND", "nobody"))
        });
        let _ = hub.watch(person.refresh_every(OFTEN)).release_on_cleanup();
        let state = hub.watch(route()).release_on_cleanup();
        let more = RefCell::new(Vec::new());
        let again = move || {
            let watch = hub.watch(route());
            watch.refresh_older_than(OFTEN);
            more.borrow_mut().push(watch);
        };
        let said = move || state.with(|state| format!("{}", state.data.is_some()));
        view()
            .child(text(said))
            .child(view().test_id("again").on_press(again).child(text("again")))
    }

    #[test]
    fn a_route_the_server_lacks_is_asked_for_every_five_minutes_whoever_watches() {
        let mut app = start(nsh_testing::windowed_root::<Older>());
        secs(&mut app, 60);
        assert_eq!(LACKING.load(Ordering::SeqCst), 1);
        // What it has the route for, but not found, keeps its pace.
        let looked = LOOKING.load(Ordering::SeqCst);
        assert!(looked >= 10, "{looked} times");
        app.press("id:again").unwrap();
        secs(&mut app, 230);
        assert_eq!(LACKING.load(Ordering::SeqCst), 1);
        secs(&mut app, 15);
        assert_eq!(LACKING.load(Ordering::SeqCst), 2);

        // Once it is served, it is asked for as often as its watchers want.
        ROUTE.store(true, Ordering::SeqCst);
        secs(&mut app, 310);
        assert!(app.shows("true"));
        let asked = LACKING.load(Ordering::SeqCst);
        secs(&mut app, 60);
        assert!(LACKING.load(Ordering::SeqCst) >= asked + 10);
    }
}
