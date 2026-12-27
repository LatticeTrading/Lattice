//! What was liquidated before a lease began to stream, and while it was cut:
//! asked of what Ferris recorded of the exchange, and joined to the live
//! rows ([`Kept::take`], [`Kept::insert`]).
//!
//! A lease asks once its stream has spoken ([`pursue`]), so that nothing
//! happens between the two: for the last day, a page at a time from the
//! newest back, and [`MOST_PAGES`] of them at most. Each time the stream
//! begins again it asks for what it may have missed since it was last heard.
//! What it asks for is the exchange whole, or each market of it that is
//! watched, by its catalog's id ([`Scopes`]).
//!
//! A page that did not come is asked for again, backing off. An exchange
//! that is not recorded is not asked: the feed then has what happens from
//! when it is watched, as with a server that records nothing.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    session::{Kept, Source},
    settings::Window,
};
use crate::data::{
    ferris::{Ferris, LiquidationRow, RecordedPage},
    net::{TaskHandle, backoff},
};

/// The pages one asking goes back at most.
const MOST_PAGES: usize = 4;
/// How long before the stream was last heard what it missed is asked for,
/// in milliseconds: this machine's clock is not the exchange's.
const MARGIN: f64 = 60_000.0;
/// The longest wait between two tries for a page: after no answer at all,
/// and after one that was an error.
const RETRY_OUTAGE: Duration = Duration::from_secs(30);
const RETRY_ERROR: Duration = Duration::from_secs(5 * 60);

/// What a lease asks for.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Scopes {
    /// Nothing: its exchange is not recorded.
    #[default]
    None,
    /// The catalog that has its market's id is on its way.
    Awaited,
    /// Each market by its catalog id; the exchange whole for none.
    Of(Vec<Option<Rc<str>>>),
}

/// What is known of a lease's recorded past.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Known {
    /// The last day is still on its way.
    pub loading: bool,
    /// A page did not come, and is asked for again.
    pub failed: bool,
    /// When the exchange began to be recorded (Unix ms).
    pub since: Option<f64>,
    /// Everything since this time is there (Unix ms); before it, some was
    /// cut off, or nothing was recorded yet. 0 while nothing is known to be
    /// missing.
    pub from: f64,
    /// The recording was interrupted as it was asked.
    pub stale: bool,
}

/// A lease's asking.
pub(super) struct Recording {
    ferris: Ferris,
    scopes: RefCell<Scopes>,
    known: Cell<Known>,
    /// The server has no recording of them: it is not asked again.
    refused: Cell<bool>,
    /// How often the stream had begun when it last asked; none before it
    /// first did.
    began: Cell<Option<u64>>,
    /// When it last asked, and the oldest time it still has to ask for
    /// (Unix ms): infinity for nothing.
    asked: Cell<f64>,
    owed: Cell<f64>,
    /// How many rows it has numbered.
    numbered: Cell<u64>,
    task: RefCell<Option<TaskHandle>>,
    busy: Cell<bool>,
}

impl Recording {
    pub fn new(ferris: &Ferris) -> Self {
        Self {
            ferris: ferris.clone(),
            scopes: RefCell::default(),
            known: Cell::default(),
            refused: Cell::new(false),
            began: Cell::new(None),
            asked: Cell::new(0.0),
            owed: Cell::new(f64::INFINITY),
            numbered: Cell::new(0),
            task: RefCell::new(None),
            busy: Cell::new(false),
        }
    }

    pub fn known(&self) -> Known {
        self.known.get()
    }

    /// Whether it asks for anything.
    pub fn asks(&self) -> bool {
        *self.scopes.borrow() != Scopes::None && !self.refused.get()
    }

    /// Has it ask for `scopes` from the start, unless it does already.
    pub fn ask_for(&self, scopes: Scopes) {
        if *self.scopes.borrow() == scopes {
            return;
        }
        let loading = scopes != Scopes::None;
        self.known.set(Known {
            loading,
            ..Known::default()
        });
        *self.scopes.borrow_mut() = scopes;
        self.refused.set(false);
        self.began.set(None);
        self.owed.set(f64::INFINITY);
        self.busy.set(false);
        let ended = self.task.borrow_mut().take();
        drop(ended);
    }

    fn learn(&self, change: impl FnOnce(&mut Known)) {
        let mut known = self.known.get();
        change(&mut known);
        self.known.set(known);
    }
}

/// Has `source` ask for what it lacks: the last day once its stream spoke,
/// or was given up on, and what it missed each time that began again. What
/// comes goes to `kept`, and `mark` is told.
pub(super) fn pursue(source: &Rc<Source>, kept: &Rc<RefCell<Kept>>, mark: &Rc<dyn Fn()>) {
    let recording = &source.recording;
    let asks = matches!(*recording.scopes.borrow(), Scopes::Of(_));
    if !asks || recording.refused.get() || source.loading() {
        return;
    }
    let began = source.began();
    let from = match recording.began.replace(Some(began.times)) {
        None => unix_ms() - Window::LONGEST.millis(),
        Some(times) if times == began.times => return,
        Some(_) => {
            let asked = recording.asked.get();
            began.heard.map_or(asked, |heard| heard.max(asked)) - MARGIN
        }
    };
    recording.owed.set(recording.owed.get().min(from));
    if recording.busy.replace(true) {
        return;
    }
    let task = TaskHandle::spawn(recall(Rc::downgrade(source), kept.clone(), mark.clone()));
    let ended = recording.task.borrow_mut().replace(task);
    drop(ended);
}

/// Asks for what a source owes until it owes nothing.
async fn recall(source: Weak<Source>, kept: Rc<RefCell<Kept>>, mark: Rc<dyn Fn()>) {
    loop {
        let (ferris, exchange, scopes, since) = {
            let Some(source) = source.upgrade() else {
                return;
            };
            let recording = &source.recording;
            let since = recording.owed.replace(f64::INFINITY);
            let scopes = recording.scopes.borrow().clone();
            let (true, Scopes::Of(scopes)) = (since.is_finite(), scopes) else {
                recording.busy.set(false);
                recording.learn(|known| known.loading = false);
                mark();
                return;
            };
            recording.asked.set(unix_ms());
            let ferris = recording.ferris.clone();
            (ferris, source.exchange.clone(), scopes, since)
        };
        for scope in scopes {
            let mut until = None;
            for page in 1..=MOST_PAGES {
                let mut failures = 0;
                let reply = loop {
                    let asking =
                        ferris.recorded_liquidations(&exchange, scope.as_deref(), since, until);
                    let error = match asking.await {
                        Ok(reply) => break reply,
                        Err(error) => error,
                    };
                    let Some(source) = source.upgrade() else {
                        return;
                    };
                    log::warn!(
                        "Liquidations: no recorded ones of {exchange} ({}: {})",
                        error.code,
                        error.message
                    );
                    // Not an exchange or a market that is recorded.
                    if matches!(error.status, Some(400 | 404 | 422 | 501)) {
                        source.recording.refused.set(true);
                        source.recording.busy.set(false);
                        mark();
                        return;
                    }
                    failures += 1;
                    source.recording.learn(|known| known.failed = true);
                    mark();
                    drop(source);
                    let longest = if error.is_outage() {
                        RETRY_OUTAGE
                    } else {
                        RETRY_ERROR
                    };
                    timer(backoff(failures, longest)).await;
                };
                let Some(source) = source.upgrade() else {
                    return;
                };
                let older = reply.oldest.filter(|_| reply.more);
                take(&source, &kept, reply, until.is_none());
                let next = older.map(|oldest| oldest + 1.0);
                // A page that goes no further back is the last.
                let next = next.filter(|next| until.is_none_or(|until| *next < until));
                let ends = next.is_none() || page == MOST_PAGES;
                if let Some(oldest) = older.filter(|_| ends) {
                    source
                        .recording
                        .learn(|known| known.from = known.from.max(oldest));
                }
                mark();
                until = next;
                if ends {
                    break;
                }
            }
        }
    }
}

/// Keeps the rows of `page` that a line of `source` counts, and what the
/// page says of the recording; `newest`: it reaches up to now.
fn take(source: &Source, kept: &RefCell<Kept>, page: RecordedPage, newest: bool) {
    let recording = &source.recording;
    recording.learn(|known| {
        known.failed = false;
        known.since = page.since.or(known.since);
        known.from = known.from.max(page.since.unwrap_or(0.0));
        if newest {
            known.stale = page.stale;
        }
    });
    let filters = source.filters.borrow();
    let rows = page.rows.into_iter().filter(|row| {
        let mut filters = filters.iter();
        filters.any(|filter| filter.admits(row.market_id.as_deref(), &row.exchange_market_id))
    });
    let events = rows.map(|liquidation| {
        let number = recording.numbered.get();
        recording.numbered.set(number + 1);
        source.event_of_row(&LiquidationRow {
            liquidation,
            sequence: Kept::RECORDED + number,
        })
    });
    kept.borrow_mut().take(events, unix_ms());
}
