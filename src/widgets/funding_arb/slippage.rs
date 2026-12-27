//! What the finder's best pairs would lose to their order books: each leg's
//! slippage ([`Books`]), which Ferris reads from the market's book
//! ([`Ferris::impact_query`]) and the finder asks for while it shows.
//!
//! The pairs change with every rate, one or two at a time, so each reply is
//! kept by market and only the markets without a figure, or with one older
//! than Ferris keeps, are asked for: one request at a time, of as many as it
//! may name, and none while the finder is hidden. A figure is let go once it
//! is too old to go by ([`KEPT`]), so a server that stops answering leaves
//! rows without slippage, not with an old one. A figure is as old as the book
//! it was read from: Ferris goes on answering with its last one while an
//! exchange is down.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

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
        net::{ApiError, Watch},
    },
    widgets::common::Shared,
};

/// How often the finder looks for figures that are due.
const TICK: Duration = Duration::from_secs(5);
/// How long after a failure it asks again, and after a server said it has no
/// such route.
const RETRY: Duration = Duration::from_secs(30);
const RETRY_UNSERVED: Duration = Duration::from_secs(10 * 60);
/// How old a figure may grow, and the book it is of.
const KEPT: Duration = Duration::from_secs(5 * 60);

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
        match error.status {
            Some(404 | 405 | 501) => Self::Unserved,
            _ => Self::Failed(error.message.clone()),
        }
    }

    fn retry(&self) -> Duration {
        match self {
            Self::Unserved => RETRY_UNSERVED,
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
    /// What the latest request met, and when; none once one is answered.
    trouble: Option<(Trouble, f64)>,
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
            Some((Depth::Costs(bps), stale)) => Slip::Bps { bps, stale },
            Some((Depth::TooThin, _)) => Slip::TooThin,
            Some((Depth::Unknown(why), _)) => Slip::NoBook(why.into()),
            None if asked && self.trouble.is_none() => Slip::Loading,
            None => Slip::Unread,
        }
    }

    pub fn trouble(&self) -> Option<&Trouble> {
        self.trouble.as_ref().map(|(trouble, _)| trouble)
    }

    /// Takes in what `markets` answered at `at`, and lets go of what is too
    /// old by `now`.
    pub fn take_in(&mut self, markets: &[Wanted], impacts: &[Impact], at: f64, now: f64) {
        self.trouble = None;
        for (market, impact) in markets.iter().zip(impacts) {
            self.read
                .entry(market.exchange.clone())
                .or_default()
                .insert(
                    market.market_id.clone(),
                    Read {
                        at_ms: at,
                        impact: impact.clone(),
                    },
                );
        }
        for markets in self.read.values_mut() {
            markets.retain(|_, read| within(read.at_ms, KEPT, now));
        }
    }

    pub fn fail(&mut self, error: &ApiError, now: f64) {
        self.trouble = Some((Trouble::of(error), now));
    }

    /// Those of `wanted` to ask for as of `now`, in its order.
    pub fn due(&self, wanted: &[Wanted], now: f64) -> Vec<Wanted> {
        let waits = self
            .trouble
            .as_ref()
            .is_some_and(|(trouble, at)| within(*at, trouble.retry(), now));
        if waits {
            return Vec::new();
        }
        wanted
            .iter()
            .filter(|market| {
                self.of(&market.exchange, &market.market_id)
                    .is_none_or(|read| !within(read.at_ms, impact::REFRESH, now))
            })
            .cloned()
            .collect()
    }
}

/// The request that is out, and the markets it names.
struct Asking {
    markets: Vec<Wanted>,
    watch: Watch<Vec<Impact>>,
}

/// The books of the markets a finder wants, read while it shows and kept as
/// long as its session.
pub(super) struct Slippage {
    pub books: Signal<Shared<Books>>,
    asking: RefCell<Option<Asking>>,
}

impl Slippage {
    pub fn new() -> Self {
        Self {
            books: signal(Shared::new(Books::default())),
            asking: RefCell::new(None),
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
        // The session holds the watch: hidden with a request out, it would be
        // asked again for as long as the widget is there.
        let hidden = self.clone();
        cleanup(move || {
            let asking = hidden.asking.take();
            drop(asking);
        });
        let slippage = self.clone();
        effect(move || {
            tick.get();
            let wanted = wanted.get();
            if !slippage.settle() {
                return;
            }
            let now = unix_ms();
            let due = untracked(|| slippage.books.with(|books| books.0.due(&wanted, now)));
            let (markets, targets): (Vec<Wanted>, Vec<RestTarget>) = untracked(|| {
                listing.with(|listing| {
                    due.into_iter()
                        .filter_map(|market| {
                            let listed = listing.0.market(&market.exchange, &market.market_id)?;
                            let target = listed.selection.rest_target().ok()?;
                            Some((market, target))
                        })
                        .take(impact::MOST)
                        .unzip()
                })
            });
            if markets.is_empty() {
                return;
            }
            // Under the session, not this run of the effect.
            let watch = session.run(|| ferris.queries().watch(ferris.impact_query(targets)));
            *slippage.asking.borrow_mut() = Some(Asking { markets, watch });
            // Another finder may have asked the same a moment ago; else the
            // answer runs this again.
            slippage.settle();
        });
    }

    /// Takes in the answer to the request that is out, if there is one
    /// (tracked). Whether none is out now.
    fn settle(&self) -> bool {
        let settled = {
            let asking = self.asking.borrow();
            let Some(asking) = &*asking else {
                return true;
            };
            asking.watch.state().with(|state| {
                if state.fetching {
                    return None;
                }
                let now = unix_ms();
                let mut books = untracked(|| self.books.with(|books| (*books.0).clone()));
                match (&state.error, &state.data) {
                    (Some(error), _) => books.fail(error, now),
                    (None, Some(impacts)) => {
                        let at = state.updated_at_ms.unwrap_or(now);
                        books.take_in(&asking.markets, impacts, at, now);
                    }
                    (None, None) => return None,
                }
                Some(books)
            })
        };
        let Some(books) = settled else {
            return false;
        };
        *self.asking.borrow_mut() = None;
        self.books.set(Shared::new(books));
        true
    }
}
