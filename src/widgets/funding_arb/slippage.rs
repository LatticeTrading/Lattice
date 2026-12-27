//! What the finder's best pairs would lose to their order books: each leg's
//! slippage ([`Books`]), which Ferris reads from the market's book
//! ([`Ferris::impact_query`]) and the finder asks for while it shows.
//!
//! The pairs change with every rate, one or two at a time, so each reply is
//! kept by market and only the markets without a figure, or with one older
//! than Ferris keeps, are asked for: a request an exchange, one at a time, so
//! that one whose books take long holds up no other, and none while the finder
//! is hidden. A book Ferris did not wait for is asked for again soon. A figure is let go once it
//! is too old to go by ([`KEPT`]), so a server that stops answering leaves
//! rows without slippage, not with an old one. A figure is as old as the book
//! it was read from: Ferris goes on answering with its last one while an
//! exchange is down.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::calc::Slip;
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris, RestTarget,
            impact::{self, Depth, Impact},
        },
        markets::Directory,
        net::{ApiError, UNSERVED_RETRY, Watch},
    },
    widgets::common::Shared,
};

/// How often the finder looks for figures that are due.
const TICK: Duration = Duration::from_secs(5);
/// How long after a failure it asks again.
const RETRY: Duration = Duration::from_secs(30);
/// How long after a reply that came without a market's book it is asked for
/// again, and for how long that is taken to be on its way.
const SOON: Duration = Duration::from_secs(10);
const PATIENCE: Duration = Duration::from_secs(120);
/// How old a figure may grow, and the book it is of.
const KEPT: Duration = Duration::from_secs(5 * 60);
/// The most basis points a buy and a sell of a leg may lose to its book for
/// the size to count as fitting in it. Past that the size is sweeping stray
/// orders far from the price, which nobody would trade against, and no
/// funding makes up for it before it changes.
const TOO_DEAR: f64 = 200.0;

/// A market whose slippage is wanted: its exchange and its catalog id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Wanted {
    pub exchange: String,
    pub market_id: String,
}

/// Why the latest request brought nothing.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Trouble {
    /// The server is from before it could say.
    Unserved,
    Failed(String),
}

impl Trouble {
    fn of(error: &ApiError) -> Self {
        if error.is_unserved() {
            Self::Unserved
        } else {
            Self::Failed(error.message.clone())
        }
    }

    fn retry(&self) -> Duration {
        match self {
            Self::Unserved => UNSERVED_RETRY,
            Self::Failed(_) => RETRY,
        }
    }
}

/// A market's figures, and when they came: how old the book is they say
/// themselves.
#[derive(Clone)]
struct Read {
    at_ms: f64,
    impact: Impact,
    /// When it is asked for again.
    due_ms: f64,
    /// Since when its book has been late, while it is.
    late_ms: Option<f64>,
}

/// Whether something from `at` is younger than `age` as of `now` (Unix
/// milliseconds).
fn within(at: f64, age: Duration, now: f64) -> bool {
    now - at < age.as_secs_f64() * 1_000.0
}

/// What is known of the books read so far.
#[derive(Clone, Default)]
pub(super) struct Books {
    /// By exchange, then catalog id.
    read: HashMap<String, HashMap<String, Read>>,
    /// What each exchange's latest request met, and when; none once one is
    /// answered.
    trouble: BTreeMap<String, (Trouble, f64)>,
}

impl Books {
    fn of(&self, exchange: &str, market_id: &str) -> Option<&Read> {
        self.read.get(exchange)?.get(market_id)
    }

    /// What `usd` dollars of a market lose as of `now`; `asked`: its book is
    /// asked for, so one not read is on its way unless asking fails.
    pub fn slip(&self, exchange: &str, market_id: &str, usd: u32, asked: bool, now: f64) -> Slip {
        let read = self
            .of(exchange, market_id)
            .filter(|read| within(read.at_ms, KEPT, now));
        // Its book is on its way still.
        let late = read.and_then(|read| read.late_ms);
        if late.is_some_and(|since| within(since, PATIENCE, now)) {
            return if asked { Slip::Loading } else { Slip::Unread };
        }
        let old = |read: &&Read| {
            let fetched = read.impact.fetched_at_ms;
            !fetched.is_some_and(|at| within(at, KEPT, now))
        };
        // One without any book says why itself.
        let has_book = |read: &&Read| !matches!(read.impact.round_trip(0.0), Depth::Unknown(_));
        if read.filter(old).filter(has_book).is_some() {
            return Slip::NoBook("its last order book is too old to go by".into());
        }
        match read.map(|read| (read.impact.round_trip(f64::from(usd)), read.impact.stale)) {
            Some((Depth::Costs(bps), _)) if bps > TOO_DEAR => Slip::TooDear(bps),
            Some((Depth::Costs(bps), stale)) => Slip::Bps { bps, stale },
            Some((Depth::TooThin, _)) => Slip::TooThin,
            Some((Depth::Unknown(why), _)) => Slip::NoBook(why.into()),
            None if asked && !self.trouble.contains_key(exchange) => Slip::Loading,
            None => Slip::Unread,
        }
    }

    /// What went wrong, by exchange.
    pub fn troubles(&self) -> impl Iterator<Item = (&str, &Trouble)> {
        let troubles = self.trouble.iter();
        troubles.map(|(exchange, (trouble, _))| (exchange.as_str(), trouble))
    }

    /// Takes in what `markets`, all of one exchange, answered at `at`, and lets
    /// go of what is too old by `now`.
    pub fn take_in(&mut self, markets: &[Wanted], impacts: &[Impact], at: f64, now: f64) {
        if let Some(market) = markets.first() {
            self.trouble.remove(&market.exchange);
        }
        for (market, impact) in markets.iter().zip(impacts) {
            let read = self.read.entry(market.exchange.clone()).or_default();
            let held = read.get_mut(&market.market_id);
            let soon = at + SOON.as_secs_f64() * 1_000.0;
            let since = held.as_ref().and_then(|held| held.late_ms).unwrap_or(at);
            match held {
                // What was read before stands until it is too old.
                Some(held) if impact.late && held.late_ms.is_none() => held.due_ms = soon,
                _ => {
                    let waits = impact.late && within(since, PATIENCE, at);
                    let next = Read {
                        at_ms: at,
                        impact: impact.clone(),
                        due_ms: if waits {
                            soon
                        } else {
                            at + impact::REFRESH.as_secs_f64() * 1_000.0
                        },
                        late_ms: impact.late.then_some(since),
                    };
                    read.insert(market.market_id.clone(), next);
                }
            }
        }
        for markets in self.read.values_mut() {
            markets.retain(|_, read| within(read.at_ms, KEPT, now));
        }
    }

    /// Takes the failure of a request to `exchange`.
    pub fn fail(&mut self, exchange: &str, error: &ApiError, now: f64) {
        let trouble = (Trouble::of(error), now);
        self.trouble.insert(exchange.to_owned(), trouble);
    }

    /// Those of `wanted` to ask for as of `now`, in its order.
    pub fn due(&self, wanted: &[Wanted], now: f64) -> Vec<Wanted> {
        // A server without the route has it for no exchange.
        let unserved = self.trouble.values().any(|(trouble, at)| {
            *trouble == Trouble::Unserved && within(*at, trouble.retry(), now)
        });
        if unserved {
            return Vec::new();
        }
        let waits = |exchange: &str| {
            let trouble = self.trouble.get(exchange);
            trouble.is_some_and(|(trouble, at)| within(*at, trouble.retry(), now))
        };
        wanted
            .iter()
            .filter(|market| {
                !waits(&market.exchange)
                    && self
                        .of(&market.exchange, &market.market_id)
                        .is_none_or(|read| read.due_ms <= now)
            })
            .cloned()
            .collect()
    }
}

/// An exchange's request that is out, and the markets it names.
struct Asking {
    exchange: String,
    markets: Vec<Wanted>,
    watch: Watch<Vec<Impact>>,
}

/// The books of the markets a finder wants, read while it shows and kept as
/// long as its session.
pub(super) struct Slippage {
    pub books: Signal<Shared<Books>>,
    /// At most one an exchange.
    asking: RefCell<Vec<Asking>>,
}

impl Slippage {
    pub fn new() -> Self {
        Self {
            books: signal(Shared::new(Books::default())),
            asking: RefCell::default(),
        }
    }

    /// Reads the books of the markets `wanted` names, as `listing` has them,
    /// for as long as the current owner is there.
    pub fn follow(
        self: &Rc<Self>,
        session: SessionScope,
        ferris: Ferris,
        listing: Memo<Shared<Directory>>,
        wanted: Signal<Vec<Wanted>>,
    ) {
        let tick = signal(0_u64);
        spawn(async move {
            loop {
                timer(TICK).await;
                tick.try_set(tick.get_untracked().wrapping_add(1));
            }
        });
        // The session holds the watches: hidden with a request out, it would
        // be asked again for as long as the widget is there.
        let hidden = self.clone();
        cleanup(move || drop(hidden.asking.take()));
        let slippage = self.clone();
        effect(move || {
            tick.get();
            let wanted = wanted.get();
            slippage.settle();
            let now = unix_ms();
            let due = untracked(|| slippage.books.with(|books| books.0.due(&wanted, now)));
            let mut asks: BTreeMap<String, (Vec<Wanted>, Vec<RestTarget>)> = BTreeMap::new();
            untracked(|| {
                listing.with(|listing| {
                    for market in due {
                        if slippage.is_out(&market.exchange) {
                            continue;
                        }
                        let listed = listing.0.market(&market.exchange, &market.market_id);
                        let target = listed.and_then(|listed| listed.selection.rest_target().ok());
                        let Some(target) = target else {
                            continue;
                        };
                        let (markets, targets) = asks.entry(market.exchange.clone()).or_default();
                        if markets.len() < impact::MOST {
                            markets.push(market);
                            targets.push(target);
                        }
                    }
                });
            });
            if asks.is_empty() {
                return;
            }
            for (exchange, (markets, targets)) in asks {
                // Under the session, not this run of the effect.
                let watch = session.run(|| ferris.queries().watch(ferris.impact_query(targets)));
                slippage.asking.borrow_mut().push(Asking {
                    exchange,
                    markets,
                    watch,
                });
            }
            // Another finder may have asked the same a moment ago; else each
            // answer runs this again.
            slippage.settle();
        });
    }

    /// Whether a request to `exchange` is out.
    fn is_out(&self, exchange: &str) -> bool {
        let asking = self.asking.borrow();
        asking.iter().any(|asking| asking.exchange == exchange)
    }

    /// Takes in the answers that came to the requests that are out (tracked).
    fn settle(&self) {
        let now = unix_ms();
        let mut books: Option<Books> = None;
        let mut asking = self.asking.take();
        asking.retain(|asking| {
            asking.watch.state().with(|state| {
                if state.fetching || (state.error.is_none() && state.data.is_none()) {
                    return true;
                }
                let books = books.get_or_insert_with(|| {
                    untracked(|| self.books.with(|books| (*books.0).clone()))
                });
                match (&state.error, &state.data) {
                    (None, Some(impacts)) => {
                        let at = state.updated_at_ms.unwrap_or(now);
                        books.take_in(&asking.markets, impacts, at, now);
                    }
                    (Some(error), _) => books.fail(&asking.exchange, error, now),
                    (None, None) => {}
                }
                false
            })
        });
        *self.asking.borrow_mut() = asking;
        if let Some(books) = books {
            self.books.set(Shared::new(books));
        }
    }
}
