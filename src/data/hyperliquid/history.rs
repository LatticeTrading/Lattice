//! An account's latest trades, as many as Hyperliquid lists
//! ([`MOST_FILLS`]), without asking for all of them more than once.
//!
//! - The whole list ([`Info::UserFills`]) is asked for once. After that a
//!   refresh asks for the trades since the newest known
//!   ([`Info::UserFillsByTime`]), which are the same trades under the same
//!   ids, and joins them to what is held
//!   ([`joined`](crate::data::portfolio::joined)): the list is the one asking for
//!   all of it would give.
//! - A reply that is full may have left some out (it lists the oldest of
//!   those asked for), so the whole list is asked for instead, which is all
//!   there is to hold by then. So it is, with nothing asked in between, when
//!   the account trades so much that a list's worth has gone by since.
//! - What a stream of the account adds meanwhile ([`super::live`]) is taken
//!   in, never written over. A stream that starts, or starts again, may have
//!   missed trades: what it brings is then a run apart from what is held
//!   ([`Histories::apart`]), the history is a part of itself until a reply
//!   reaches the run, and one made before the run began is followed by
//!   another.
//! - The whole list weighs 120 of the 600 a minute polls may spend, and
//!   goes after everything else ([`Urgency::Whole`]), so of many accounts
//!   opened at once most wait. One that has nothing to show
//!   and must wait shows its newest thirty meanwhile, which Hyperliquid
//!   sends whoever subscribes to an account's fills, and weighs nothing
//!   ([`Histories::page`]).
//!
//! Hyperliquid lets an address follow ten accounts at once, over all its
//! connections. The pages take four turns, each leaving as it is read; one
//! that leaves is counted until Hyperliquid has read that, so eight may
//! count, and the account that trades has room. They have a connection of
//! their own, open while there is a page to read, so that nothing about
//! them reaches the account that trades.
//!
//! Checked 2026-12-26 against the live API: 1,001 trades asked for both ways
//! are the same, member for member and in the opposite order; a reply is
//! capped at the oldest 2000 of what is asked for; a subscription opens with
//! the newest thirty, the same trades again, within half a second; and
//! thirteen accounts were read one lot after another over one connection.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    pin::pin,
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{Semaphore, oneshot};

use super::{
    Api, Hyperliquid, Info,
    fills::UserFills,
    info::MOST_FILLS,
    stream::{self, Channel, Topic},
};
use crate::data::{
    net::{ApiError, Pace, QuerySpec, SharedSocket, Urgency, WeakQueries, deadline},
    portfolio::{Fills, joined, since},
};

/// How many accounts' newest trades are read at once.
const PAGES_AT_ONCE: usize = 4;
/// How long an account's newest trades may take before the next one's turn.
const PAGE_WITHIN: Duration = Duration::from_secs(5);

/// How long after a reply that did not reach the trades a stream brought the
/// next is asked for, and twice as long each time up to the longest.
const REACH_AGAIN: Duration = Duration::from_secs(1);
const REACH_AGAIN_MAX: Duration = Duration::from_secs(60);

/// The request for the whole of `user`'s list, whose key the history goes
/// by.
pub(super) fn whole(user: &str) -> Info {
    Info::UserFills {
        user: user.to_owned(),
        aggregate_by_time: true,
    }
}

/// What the histories share.
pub(super) struct Histories {
    /// The connection the newest trades of accounts that wait are read over.
    pub(super) pages: SharedSocket<stream::Protocol>,
    turns: Semaphore,
    /// Where the run of trades a stream has brought begins, by account, for
    /// those that are not known to join what was held before it.
    runs: RefCell<HashMap<String, f64>>,
}

impl Histories {
    pub(super) fn new(pages: SharedSocket<stream::Protocol>) -> Self {
        Self {
            pages,
            turns: Semaphore::new(PAGES_AT_ONCE),
            runs: RefCell::default(),
        }
    }

    /// Notes that `user`'s trades from `from_ms` on came from its stream
    /// with nothing to say that none is missing before them.
    pub(super) fn apart(&self, user: &str, from_ms: f64) {
        self.runs.borrow_mut().insert(user.to_owned(), from_ms);
    }

    /// Whether `user`'s history is known to have no gap once a reply reached
    /// `newest_ms`: there is no run apart, or the reply reaches into it.
    fn joins(&self, user: &str, newest_ms: Option<f64>) -> bool {
        let mut runs = self.runs.borrow_mut();
        let apart = runs
            .get(user)
            .is_some_and(|from| newest_ms.is_none_or(|newest| newest < *from));
        if !apart {
            runs.remove(user);
        }
        !apart
    }

    /// `user`'s newest trades, as a subscription to them opens; nothing when
    /// that takes too long.
    async fn page(&self, user: &str) -> Option<Fills> {
        let _turn = self.turns.acquire().await.ok()?;
        let (send, page) = oneshot::channel();
        let (send, of) = (Cell::new(Some(send)), user.to_owned());
        let _subscribed =
            self.pages
                .subscribe(Topic::new(Channel::UserFills, user), move |data: &Value| {
                    let fills = data
                        .get("fills")
                        .and_then(|fills| UserFills::deserialize(fills).ok());
                    let opens = data.get("isSnapshot").and_then(Value::as_bool) == Some(true);
                    if let Some(fills) = fills.filter(|_| opens)
                        && let Some(send) = send.take()
                    {
                        // Whoever waited may be gone.
                        drop(send.send(fills.oldest_first(&of)));
                    }
                });
        deadline(PAGE_WITHIN, page).await?.ok()
    }
}

/// One account's history, as its request fetches it.
#[derive(Clone)]
struct History {
    api: Api,
    queries: WeakQueries,
    histories: Rc<Histories>,
    user: String,
    /// The time of the newest trade a reply has reached: everything
    /// Hyperliquid lists up to it is held. Kept as long as the request is,
    /// which is as long as what it brought.
    known: Rc<Cell<Option<f64>>>,
}

impl History {
    fn held(&self) -> Option<Rc<Fills>> {
        self.queries.upgrade()?.cached(&whole(&self.user).key())
    }

    /// The latest trades, with what is held taken in.
    async fn latest(self, pace: Pace) -> Result<Fills, ApiError> {
        let mut again = REACH_AGAIN;
        loop {
            let held = self.held();
            let known = self.known.get().zip(held.as_ref());
            let reply = match known.filter(|(known, held)| !outrun(*known, held)) {
                Some((known, _)) => match self.after(known, &pace).await? {
                    Some(reply) => reply,
                    None => self.all(&pace).await?,
                },
                None if held.is_none() => self.all_after_a_page(&pace).await?,
                None => self.all(&pace).await?,
            };
            let newest = reply.0.first().map(|fill| fill.time_ms);
            // As it is by now: a stream may have added to it.
            let held = self.held().unwrap_or_default();
            let fills = Fills(joined(&held.0, reply.0, MOST_FILLS));
            // An answer from a copy that is behind takes nothing back.
            if newest > self.known.get() {
                self.known.set(newest);
            }
            if self.histories.joins(&self.user, newest) {
                return Ok(fills);
            }
            if let Some(queries) = self.queries.upgrade() {
                queries.supply_part(&whole(&self.user).key(), fills);
            }
            timer(again).await;
            again = (again * 2).min(REACH_AGAIN_MAX);
        }
    }

    /// The trades since the one at `known_ms`; `None` when there may be more
    /// than a reply holds.
    async fn after(&self, known_ms: f64, pace: &Pace) -> Result<Option<Fills>, ApiError> {
        pace.raise(Urgency::History);
        let request = Info::UserFillsByTime {
            user: self.user.clone(),
            aggregate_by_time: true,
            start_time: since(known_ms),
        };
        let reply: UserFills = self.api.info_list(&request, pace, UserFills::count).await?;
        Ok((reply.count() < MOST_FILLS).then(|| reply.oldest_first(&self.user)))
    }

    /// Every trade Hyperliquid lists.
    async fn all(&self, pace: &Pace) -> Result<Fills, ApiError> {
        let request = whole(&self.user);
        let reply: UserFills = self.api.info_list(&request, pace, UserFills::count).await?;
        Ok(reply.newest_first(&self.user))
    }

    /// [`Self::all`] of an account with nothing to show yet: while it waits
    /// for the budget, its newest trades show.
    async fn all_after_a_page(&self, pace: &Pace) -> Result<Fills, ApiError> {
        let request = whole(&self.user);
        let (weight, most) = (request.weight(), request.most_item_weight());
        if self.api.budget.has_room(weight, most, pace) {
            return self.all(pace).await;
        }
        let mut all = pin!(self.all(pace));
        tokio::select! {
            biased;
            all = &mut all => return all,
            page = self.histories.page(&self.user) => {
                // A stream of the account may have been quicker.
                if let Some(page) = page
                    && let Some(queries) = self.queries.upgrade()
                    && self.held().is_none()
                {
                    queries.supply_part(&request.key(), page);
                }
            }
        }
        all.await
    }
}

/// Whether as many trades as a list holds have likely gone by since the one
/// at `known_ms`, going by how long those `held` took: what came after it
/// is then no less to ask for than all of them. Only a guess of what is
/// cheaper: either way gives the same history.
fn outrun(known_ms: f64, held: &Fills) -> bool {
    let (Some(newest), Some(oldest)) = (held.0.first(), held.0.last()) else {
        return false;
    };
    held.0.len() >= MOST_FILLS && unix_ms() - known_ms >= newest.time_ms - oldest.time_ms
}

impl Hyperliquid {
    /// The request for `user`'s latest trades: the whole list once, then
    /// what is new.
    pub(super) fn history_query(&self, user: &str) -> QuerySpec<Fills> {
        let history = History {
            api: self.api.clone(),
            queries: self.queries.downgrade(),
            histories: self.histories.clone(),
            user: user.to_owned(),
            known: Rc::default(),
        };
        QuerySpec::paced(whole(user).key(), move |pace| history.clone().latest(pace))
            .urgency(Urgency::Whole)
            .takes_in_supplies()
    }

    /// The request for `user`'s trades from `since_ms` on, kept nowhere: for
    /// what just happened, which the whole list would be long in coming to
    /// say.
    pub(super) fn fills_since(&self, user: &str, since_ms: u64) -> QuerySpec<Fills> {
        let (api, user) = (self.api.clone(), user.to_owned());
        let request = Info::UserFillsByTime {
            user: user.clone(),
            aggregate_by_time: true,
            start_time: since_ms,
        };
        QuerySpec::paced(request.key(), move |pace| {
            let (api, request, user) = (api.clone(), request.clone(), user.clone());
            async move {
                let reply: UserFills = api.info_list(&request, &pace, UserFills::count).await?;
                Ok(reply.oldest_first(&user))
            }
        })
    }
}

#[cfg(test)]
mod tests;
