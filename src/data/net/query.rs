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
//! A failed fetch keeps the previous value and reports its error beside it.
//! A key that has never succeeded retries sooner (1s, doubling up to its
//! interval). An unwatched value is kept for ten minutes, so the next
//! widget to ask gets it immediately; then the hub drops it, whether or not
//! anything asks of it meanwhile.
//!
//! A released watch keeps nothing: its state goes with it, not with the
//! owner it was made under, which may live as long as the app (the market
//! directory watches the statistics anew each time a search opens). It goes
//! on the engine's next turn and without a notification, so what still
//! reads it while the turn that let it go settles reads what it last had.
//!
//! A stream may bring a key's value too ([`Queries::supply`]): an API that
//! both answers a request and pushes its answer as it changes (an account's
//! open orders) is polled as the fallback and supplied as it happens. What
//! is supplied counts as a fetch: watchers get it, the key's next poll is
//! an interval after it, and a fetch that was in flight meanwhile is dropped
//! when it lands, since what it asked for is older than what was supplied.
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
    consumer::{Held, Holder},
    error::ApiError,
    guard::{contain, contained},
    status::{
        Failure, Feed, FeedState, Health, SourceDetails, SourceStatus, StatusBoard, Subject,
        Transport, Unrouted,
    },
    task::TaskHandle,
};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T>>>;
type Erased = Rc<dyn Any>;
type Fetcher = Rc<dyn Fn() -> BoxFuture<Result<Erased, ApiError>>>;
type Push = Rc<dyn Fn(&Snapshot) -> bool>;

/// How long a value nobody watches is kept for the next consumer.
const RETAIN: Duration = Duration::from_secs(10 * 60);
/// Failed fetches of one key in a row after which the hub reports `Failing`.
const FAILING_AFTER: u32 = 3;
/// The first retry of a key that has never succeeded; it doubles from here.
const FIRST_RETRY: Duration = Duration::from_secs(1);

/// One shareable request: its key, how to fetch it, and how fresh it must be.
pub struct QuerySpec<T> {
    key: String,
    fetch: Rc<dyn Fn() -> BoxFuture<Result<T, ApiError>>>,
    refresh: Option<Duration>,
    fresh_for: Option<Duration>,
    subject: Option<Subject>,
}

impl<T> Clone for QuerySpec<T> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            fetch: self.fetch.clone(),
            refresh: self.refresh,
            fresh_for: self.fresh_for,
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
        Self {
            key: key.into(),
            fetch: Rc::new(move || Box::pin(fetch())),
            refresh: None,
            fresh_for: None,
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

    /// How old a cached value may be and still be served without a fetch.
    /// Without it: the refresh interval, else zero (always fetch).
    #[must_use]
    pub fn fresh_for(mut self, age: Duration) -> Self {
        self.fresh_for = Some(age);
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
        Rc::new(move || {
            let pending = fetch();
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
            core.fetch_now(&self.lease.key);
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
    entries: RefCell<HashMap<String, Entry>>,
    /// What owns the states of the watches let go this turn.
    released: RefCell<Vec<Owner>>,
    /// Whether [`tidy`] has something to look at: a watch was let go, or a
    /// key is no longer wanted.
    untidy: Cell<bool>,
    /// [`tidy`], while it waits.
    waiting: RefCell<Option<Waker>>,
    tidying: RefCell<Option<TaskHandle>>,
}

struct Entry {
    fetch: Fetcher,
    /// What the connection panel calls it.
    subject: Subject,
    data: Option<Erased>,
    error: Option<ApiError>,
    /// The latest fetch's error and when it failed, as the panel shows it.
    failure: Option<Failure>,
    updated_at: Option<Instant>,
    updated_at_ms: Option<f64>,
    settled_at: Option<Instant>,
    /// Fetches settled so far; a waiter waits for the count to pass its own.
    settled: u64,
    failures: u32,
    in_flight: Option<TaskHandle>,
    /// Whether a value was supplied while the fetch in flight was out: what
    /// the fetch brings is then the older of the two, and is dropped.
    superseded: bool,
    waiters: Vec<Waker>,
    watchers: Vec<Watcher>,
    poller: Option<TaskHandle>,
    idle_since: Option<Instant>,
}

struct Watcher {
    id: u64,
    refresh: Option<Duration>,
    /// Writes the watcher's signal; false once its owner is gone.
    push: Push,
    /// Who watches.
    holder: Holder,
}

impl Entry {
    fn new(fetch: Fetcher, subject: Subject) -> Self {
        Self {
            fetch,
            subject,
            data: None,
            error: None,
            failure: None,
            updated_at: None,
            updated_at_ms: None,
            settled_at: None,
            settled: 0,
            failures: 0,
            in_flight: None,
            superseded: false,
            waiters: Vec::new(),
            watchers: Vec::new(),
            poller: None,
            idle_since: None,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            data: self.data.clone(),
            error: self.error.clone(),
            updated_at_ms: self.updated_at_ms,
            fetching: self.in_flight.is_some(),
        }
    }

    fn is_fresh(&self, age: Duration, now: Instant) -> bool {
        self.data.is_some() && self.updated_at.is_some_and(|at| at + age > now)
    }

    /// The shortest interval any watcher asked for.
    fn interval(&self) -> Option<Duration> {
        self.watchers
            .iter()
            .filter_map(|watcher| watcher.refresh)
            .min()
    }

    fn demanded(&self) -> bool {
        !self.watchers.is_empty() || self.in_flight.is_some()
    }

    fn evictable(&self, now: Instant) -> bool {
        !self.demanded()
            && self.waiters.is_empty()
            && self.idle_since.is_some_and(|at| at + RETAIN <= now)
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
            entries: RefCell::new(HashMap::new()),
            released: RefCell::new(Vec::new()),
            untidy: Cell::new(false),
            waiting: RefCell::new(None),
            tidying: RefCell::new(None),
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
        let (snapshot, started) = {
            let mut entries = core.entries.borrow_mut();
            let entry = entries
                .entry(spec.key.clone())
                .or_insert_with(|| Entry::new(spec.erased(), spec.named()));
            entry.watchers.push(Watcher {
                id,
                refresh: spec.refresh,
                push,
                holder,
            });
            entry.idle_since = None;
            let started = entry.in_flight.is_none() && !entry.is_fresh(spec.freshness(), now());
            if started {
                core.start_fetch(&spec.key, entry);
            }
            if entry.interval().is_some() && entry.poller.is_none() {
                entry.poller = Some(core.poll(spec.key.clone()));
            }
            (entry.snapshot(), started)
        };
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
        let core = &self.0;
        core.evict();
        let (target, started) = {
            let mut entries = core.entries.borrow_mut();
            let entry = entries
                .entry(spec.key.clone())
                .or_insert_with(|| Entry::new(spec.erased(), spec.named()));
            if entry.is_fresh(spec.freshness(), now())
                && let Some(data) = &entry.data
            {
                return typed(data.clone(), &spec.key);
            }
            let started = entry.in_flight.is_none();
            if started {
                core.start_fetch(&spec.key, entry);
            }
            (entry.settled + 1, started)
        };
        if started {
            core.notify(&spec.key);
            core.publish();
        }
        let me = Rc::downgrade(core);
        settled(&me, &spec.key, target).await;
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
        self.0.fetch_now(key);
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
            entry.data = Some(Rc::new(value) as Erased);
            entry.error = None;
            entry.failure = None;
            entry.failures = 0;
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
                    loaded: entry.data.is_some(),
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
    fn start_fetch(&self, key: &str, entry: &mut Entry) {
        let fetch = entry.fetch.clone();
        let (me, key, label) = (self.me.clone(), key.to_owned(), self.label);
        entry.in_flight = Some(TaskHandle::spawn(async move {
            // The fetch is the consumer's code: a panic in it settles this
            // fetch as failed instead of killing the task unsettled.
            let result = match contain(|| fetch()) {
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

    /// Starts a fetch of `key` unless one is in flight; the settle count to
    /// wait for.
    fn fetch_now(&self, key: &str) -> Option<u64> {
        let (target, started) = {
            let mut entries = self.entries.borrow_mut();
            let entry = entries.get_mut(key)?;
            let started = entry.in_flight.is_none();
            if started {
                self.start_fetch(key, entry);
            }
            (entry.settled + 1, started)
        };
        if started {
            self.notify(key);
            self.publish();
        }
        Some(target)
    }

    fn settle(&self, key: &str, result: Result<Erased, ApiError>) {
        let waiters = {
            let mut entries = self.entries.borrow_mut();
            let Some(entry) = entries.get_mut(key) else {
                return;
            };
            // This task's own handle: the executor drops it after this poll.
            entry.in_flight = None;
            entry.settled += 1;
            let at = now();
            match result {
                // A value was supplied while this fetch was out: it is the
                // newer one, whatever the fetch came back with.
                _ if std::mem::take(&mut entry.superseded) => {}
                Ok(value) => {
                    entry.settled_at = Some(at);
                    entry.data = Some(value);
                    entry.error = None;
                    entry.failure = None;
                    entry.failures = 0;
                    entry.updated_at = Some(at);
                    entry.updated_at_ms = Some(unix_ms());
                }
                Err(error) => {
                    log::debug!("{}: {key}: {error}", self.label);
                    entry.settled_at = Some(at);
                    entry.failures += 1;
                    let failure = Failure::from(&error);
                    *self.last_failure.borrow_mut() = Some(failure.clone());
                    entry.failure = Some(failure);
                    entry.error = Some(error);
                }
            }
            if !entry.demanded() {
                entry.idle_since = Some(at);
                self.untidy.set(true);
            }
            std::mem::take(&mut entry.waiters)
        };
        for waiter in waiters {
            waiter.wake();
        }
        self.notify(key);
        self.publish();
        self.wake_tidy();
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
                    let Some(target) = core.fetch_now(&key) else {
                        return;
                    };
                    target
                };
                settled(&me, &key, target).await;
            }
        })
    }

    fn next_poll(&self, key: &str) -> Option<Instant> {
        let entries = self.entries.borrow();
        let entry = entries.get(key)?;
        let interval = entry.interval()?;
        Some(match entry.settled_at {
            None => now(),
            // Nothing to show yet: retry sooner, backing off to the interval.
            Some(at) if entry.data.is_none() && entry.failures > 0 => {
                let backoff = FIRST_RETRY.saturating_mul(1 << (entry.failures - 1).min(16));
                at + backoff.min(interval)
            }
            Some(at) => at + interval,
        })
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
        let oldest = idle.filter_map(|entry| entry.idle_since).min()?;
        Some(oldest + RETAIN)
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
        } else if demanded.iter().any(|entry| entry.data.is_none()) {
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
/// abandoned, or the key or hub is gone.
async fn settled(me: &Weak<Core>, key: &str, target: u64) {
    poll_fn(|cx| {
        let Some(core) = me.upgrade() else {
            return Poll::Ready(());
        };
        let mut entries = core.entries.borrow_mut();
        match entries.get_mut(key) {
            Some(entry) if entry.settled < target && entry.in_flight.is_some() => {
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
