//! Market history (`GET /v1/market-history`): the past of what an exchange
//! says of one market beside its price ([`Metric`]: funding, open interest,
//! the premium over the index, long/short ratios, margin positions,
//! liquidations), from the exchange itself or from what Ferris recorded of
//! it, shared by everything that shows it.
//!
//! What an exchange has a past of, for which products and in which steps,
//! is its capabilities' to say ([`Capabilities::history`]). Nothing is asked
//! for that they do not list, and a server that lists nothing is an older
//! one, which has no history at all.
//!
//! A [`HistoryFeed`] is a lease on the past of one market, metric and
//! interval. The first lease asks for the newest page. What is before it is
//! asked for page by page, as far back as the lease that wants the most
//! ([`HistoryFeed::want_older`]): each reply says where the next one ends,
//! so they cannot go out side by side as a candle feed's pieces do. While a
//! lease follows the market ([`HistoryFeed::follow`]: its chart shows) the
//! newest page is asked for again after each of the history's own steps. A
//! feed nobody followed for so long that the newest page no longer reaches
//! what it kept starts over from that page, so there is never a hole that
//! would be drawn as if nothing had been known then.
//!
//! What a feed does next is one function of its state ([`State::next`]), and
//! one task does it ([`work`]). A page that did not come is asked for again,
//! backing off; one the server says it will never have is not
//! ([`Past::Refused`], in the server's own words).
//!
//! Times are Unix seconds, as candles' are; what a reply does not know is no
//! number, never nothing ([`HistoryPoint::values`]).

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use nsh_core::{
    prelude::*,
    time::{Instant, now, unix_ms},
};
use serde_json::Value;

use super::{
    Capabilities, CapabilityState, Ferris, Product, Venue,
    reply::{number, stale, string},
};
use crate::data::net::{ApiError, FeedLease, FeedNode, Request, TaskHandle, backoff};

/// The points a page asks for, and the most one can hold: as many as are
/// wanted, between the two.
const PAGE: f64 = 500.0;
const MOST_A_PAGE: f64 = 1_500.0;
/// The points a feed keeps at most.
const MOST: usize = 50_000;
/// How long after a step ends its point is asked for: the exchange says it
/// a little late, and Ferris may be asked by many at once.
const SETTLES: Duration = Duration::from_secs(15);
/// When a funding that is due and not there yet is asked for again, or the
/// newest of a market none was ever paid on.
const OVERDUE: Duration = Duration::from_secs(5 * 60);
/// The longest wait between two tries for a page: after no answer at all,
/// and after one that was an error.
const RETRY_OUTAGE: Duration = Duration::from_secs(30);
const RETRY_ERROR: Duration = Duration::from_secs(5 * 60);
/// What is said of an exchange whose server has no history.
const UNAVAILABLE: &str = "History isn't available";

/// What an exchange says of a market over time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Metric {
    /// Each funding settled, at its time: its rate (percent of the position,
    /// positive where longs pay), how long since the one before (ms), and
    /// the rate a year of such would be (percent, not compounded).
    Funding,
    /// The open interest of one side: in the base asset, and in the quote.
    OpenInterest,
    /// How far the mark price is over the index, in percent.
    Premium,
    /// The share of accounts that are long, in percent.
    LongShortAccounts,
    /// The same of the accounts that hold the most.
    LongShortTopAccounts,
    /// The share of what those hold that is long, in percent.
    LongShortTopPositions,
    /// What is held long and short on margin, in the base asset.
    MarginPositions,
    /// What was closed by force, in the quote asset: longs, shorts, both,
    /// and how many.
    Liquidations,
}

impl Metric {
    /// What Ferris calls it, in a request and in the capabilities.
    pub fn id(self) -> &'static str {
        match self {
            Self::Funding => "funding",
            Self::OpenInterest => "openInterest",
            Self::Premium => "premium",
            Self::LongShortAccounts => "longShortAccounts",
            Self::LongShortTopAccounts => "longShortTopAccounts",
            Self::LongShortTopPositions => "longShortTopPositions",
            Self::MarginPositions => "marginPositions",
            Self::Liquidations => "liquidations",
        }
    }

    /// The columns of a reply that [`HistoryPoint::values`] are, in their
    /// order.
    fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Funding => &["ratePercent", "intervalMs", "annualizedPercent"],
            Self::OpenInterest => &["amount", "value"],
            Self::Premium => &["premiumPercent"],
            Self::LongShortAccounts | Self::LongShortTopAccounts | Self::LongShortTopPositions => {
                &["longPercent"]
            }
            Self::MarginPositions => &["long", "short"],
            Self::Liquidations => &["long", "short", "total", "count"],
        }
    }
}

/// How far apart a history's points are. Funding has none: it is each
/// settlement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HistoryInterval {
    M5,
    M15,
    H1,
    H4,
    D1,
}

impl HistoryInterval {
    /// Shortest first.
    const ALL: [Self; 5] = [Self::M5, Self::M15, Self::H1, Self::H4, Self::D1];

    fn id(self) -> &'static str {
        match self {
            Self::M5 => "5m",
            Self::M15 => "15m",
            Self::H1 => "1h",
            Self::H4 => "4h",
            Self::D1 => "1d",
        }
    }

    pub fn seconds(self) -> f64 {
        match self {
            Self::M5 => 300.0,
            Self::M15 => 900.0,
            Self::H1 => 3_600.0,
            Self::H4 => 14_400.0,
            Self::D1 => 86_400.0,
        }
    }

    /// The one of those `listed` by their names to ask for beside bars
    /// `step` seconds long (none: ticks): the longest that divides a bar,
    /// else the shortest there is; none without one this client knows.
    fn beside(listed: &[String], step: Option<f64>) -> Option<Self> {
        let known = || {
            let all = Self::ALL.into_iter();
            all.filter(|interval| listed.iter().any(|name| name == interval.id()))
        };
        let divides = |interval: &Self| {
            step.is_some_and(|step| step > 0.0 && step % interval.seconds() == 0.0)
        };
        known().rfind(divides).or_else(|| known().next())
    }
}

impl Capabilities {
    /// The interval to ask for the past of `metric` in, for a market of
    /// `product` on `exchange`, beside bars `step` seconds long (none:
    /// ticks): none for funding, which has none. Where there is no such past
    /// to ask for, why, for people.
    pub fn history(
        &self,
        exchange: &str,
        metric: Metric,
        product: Product,
        step: Option<f64>,
    ) -> Result<Option<HistoryInterval>, String> {
        let unavailable = || UNAVAILABLE.to_owned();
        let listed = self
            .exchange(exchange)
            .and_then(|exchange| exchange.history.as_ref())
            .ok_or_else(unavailable)?;
        let given = |metric: Metric| {
            let listed = listed.get(metric.id())?;
            matches!(
                listed.state,
                CapabilityState::Supported | CapabilityState::Partial
            )
            .then_some(listed)
        };
        let Some(offer) = given(metric) else {
            let top = matches!(
                metric,
                Metric::LongShortTopAccounts | Metric::LongShortTopPositions
            );
            if top && given(Metric::LongShortAccounts).is_some() {
                let name = Venue::listed(exchange).map_or(exchange, |venue| venue.name);
                return Err(format!("{name} publishes all accounts only"));
            }
            let reason = listed.get(metric.id()).and_then(|listed| {
                let said = listed.reason.as_deref().map(str::trim);
                said.filter(|said| !said.is_empty()).map(str::to_owned)
            });
            return Err(reason.unwrap_or_else(|| "This exchange publishes none".to_owned()));
        };
        if !offer.products.contains(&product) {
            return Err(match (offer.products.as_slice(), product) {
                ([Product::Spot], _) => "Spot markets only",
                (_, Product::Spot) => "A spot market has none",
                (_, Product::Future) => "A dated future has none",
                _ => "This market has none",
            }
            .to_owned());
        }
        if metric == Metric::Funding {
            return Ok(None);
        }
        HistoryInterval::beside(&offer.intervals, step)
            .map(Some)
            .ok_or_else(unavailable)
    }
}

/// What was known at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HistoryPoint {
    /// When its step began, or the funding was settled (Unix seconds).
    pub time: f64,
    /// Its figures, in the order [`Metric`] says; no number for one that is
    /// not known, and past the metric's last.
    pub values: [f64; 4],
}

/// The past of one metric of one market, as far as it came.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// Oldest first, one a time. A step nothing is known of is not there.
    pub points: Vec<HistoryPoint>,
    /// How far apart they are; none for funding.
    pub interval: Option<HistoryInterval>,
    /// How a premium was measured: `mark` (against the index),
    /// `markOverSpot`, or `impact` (an impact price, not the mark).
    pub method: Option<String>,
    /// What Ferris has to say about it.
    pub note: Option<String>,
    /// The exchange does not say all of it (Binance's liquidations).
    pub partial: bool,
    /// The newest did not come: what is here ends too early.
    pub stale: bool,
    /// When it begins, once that is known: nothing is before it.
    pub start: Option<f64>,
    /// Older points are on their way.
    pub loading_older: bool,
}

/// How a feed's past stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Past {
    /// The first page is on its way.
    Loading,
    /// It did not come; it is asked for again.
    Failed,
    /// There is none, and why.
    Refused(Rc<str>),
    Here(Rc<History>),
}

/// One reply.
#[derive(Debug, PartialEq)]
struct Page {
    points: Vec<HistoryPoint>,
    /// Where the page before it ends (Unix ms); none at the beginning.
    older: Option<f64>,
    /// The earliest time anything is known of, where the server knows.
    begins: Option<f64>,
    method: Option<String>,
    note: Option<String>,
    partial: bool,
    stale: bool,
}

/// `reply` as a page of `metric`: its columns are found by their names.
fn read(metric: Metric, reply: &Value) -> Result<Page, ApiError> {
    let unreadable = || ApiError::invalid_response("the market history reply has no points");
    let columns = reply.get("columns").and_then(Value::as_array);
    let columns = columns.ok_or_else(unreadable)?;
    let place = |name: &str| columns.iter().position(|column| column == name);
    let time = place("time").ok_or_else(unreadable)?;
    let mut places = [None; 4];
    for (held, name) in places.iter_mut().zip(metric.columns()) {
        *held = place(name);
    }
    let rows = reply.get("points").and_then(Value::as_array);
    let points = rows.ok_or_else(unreadable)?.iter().filter_map(|row| {
        let figure = |at: usize| row.get(at)?.as_f64().filter(|figure| figure.is_finite());
        Some(HistoryPoint {
            time: figure(time)? / 1_000.0,
            values: places.map(|at| at.and_then(figure).unwrap_or(f64::NAN)),
        })
    });
    Ok(Page {
        points: points.collect(),
        older: number(reply, "older"),
        begins: number(reply, "availableFrom").map(|ms| ms / 1_000.0),
        method: string(reply, "method"),
        note: string(reply, "note"),
        partial: reply.get("partial").and_then(Value::as_bool) == Some(true),
        stale: stale(reply),
    })
}

/// What a feed asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Newest,
    /// The page that ends at this time (Unix ms).
    Older(f64),
}

/// What a feed does next.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    Ask(Ask),
    Wait(Instant),
    Rest,
}

/// What a feed has, and when it may ask for more.
#[derive(Default)]
struct State {
    /// Shared with whoever reads it as a page lands, which then makes a copy.
    history: Rc<History>,
    /// Where the page before what it has ends (Unix ms); none at the
    /// beginning.
    older: Option<f64>,
    /// When the newest page is to be asked for again; none before the first.
    due: Option<Instant>,
    /// There is none to ask for, and why.
    refused: Option<Rc<str>>,
    /// The failures in a row, and when it may ask again after the last.
    failures: u32,
    retry: Option<Instant>,
}

impl State {
    /// What to do at `at`, the oldest time wanted being `goal` (Unix
    /// seconds) and the newest page being `followed` or not.
    fn next(&self, goal: f64, followed: bool, at: Instant) -> Next {
        if self.refused.is_some() {
            return Next::Rest;
        }
        let ask = match self.due {
            None => Some(Ask::Newest),
            Some(due) if followed && due <= at => Some(Ask::Newest),
            Some(_) => self
                .older
                .filter(|older| goal * 1_000.0 < *older && self.history.points.len() < MOST)
                .map(Ask::Older),
        };
        match (ask, self.retry.filter(|retry| *retry > at), self.due) {
            (Some(_), Some(retry), _) => Next::Wait(retry),
            (Some(ask), None, _) => Next::Ask(ask),
            (None, _, Some(due)) if followed => Next::Wait(due),
            (None, _, _) => Next::Rest,
        }
    }

    /// How many points to ask for, for `ask` to reach `goal`.
    fn points(&self, ask: Ask, goal: f64) -> f64 {
        let Ask::Older(until) = ask else {
            return PAGE;
        };
        let settled = || {
            let newest = self.history.points.last()?;
            Some(newest.values[1] / 1_000.0).filter(|step| *step > 0.0)
        };
        let step = self.history.interval.map(HistoryInterval::seconds);
        let step = step.or_else(settled).unwrap_or(3_600.0);
        ((until / 1_000.0 - goal) / step)
            .ceil()
            .clamp(PAGE, MOST_A_PAGE)
    }

    /// Takes `page`, which `ask` asked for, at `at`, `time` on the clock
    /// (Unix seconds).
    fn land(&mut self, ask: Ask, page: Page, at: Instant, time: f64) {
        let history = Rc::make_mut(&mut self.history);
        history.loading_older = false;
        let Page {
            mut points, older, ..
        } = page;
        match ask {
            Ask::Newest => {
                let first = points.first().map(|point| point.time);
                let kept = first.map_or(history.points.len(), |first| {
                    history.points.partition_point(|point| point.time < first)
                });
                // Nothing of it is of a time it has already, and more is
                // between the two: it starts over.
                let apart = kept == history.points.len() && kept > 0 && first.is_some();
                if self.due.is_none() || (apart && older.is_some()) {
                    history.points = points;
                    self.older = older;
                } else {
                    history.points.truncate(kept);
                    history.points.append(&mut points);
                }
                history.method = page.method;
                history.note = page.note;
                history.partial = page.partial;
                history.stale = page.stale;
                self.due = Some(at + due_in(history, time));
            }
            Ask::Older(until) => {
                points.append(&mut history.points);
                history.points = points;
                // One that goes nowhere is the last.
                self.older = older.filter(|older| *older < until);
            }
        }
        let begins = history.points.first().map(|point| point.time);
        history.start = match self.older {
            None => begins.or(page.begins),
            Some(_) => page.begins,
        };
        (self.failures, self.retry) = (0, None);
    }

    /// Takes the failure of `ask` at `at`.
    fn fail(&mut self, ask: Ask, error: &ApiError, at: Instant) {
        // Unsupported, or not a market Ferris knows.
        if matches!(error.status, Some(400 | 404 | 422 | 501)) && self.due.is_none() {
            self.refused = Some(error.message.as_str().into());
            return;
        }
        self.failures += 1;
        let longest = if error.is_outage() {
            RETRY_OUTAGE
        } else {
            RETRY_ERROR
        };
        self.retry = Some(at + backoff(self.failures, longest));
        if self.due.is_some() {
            let history = Rc::make_mut(&mut self.history);
            history.loading_older = false;
            history.stale |= ask == Ask::Newest;
        }
    }

    fn past(&self) -> Past {
        match (&self.refused, self.due) {
            (Some(why), _) => Past::Refused(why.clone()),
            (None, Some(_)) => Past::Here(self.history.clone()),
            (None, None) if self.failures > 0 => Past::Failed,
            (None, None) => Past::Loading,
        }
    }
}

/// How long after `time` (Unix seconds) the newest page of `history` has
/// something new: once the step then running ends, or the next funding is
/// settled.
fn due_in(history: &History, time: f64) -> Duration {
    let left = match history.interval.map(HistoryInterval::seconds) {
        Some(step) => step - time.rem_euclid(step),
        None => history
            .points
            .last()
            .map_or(0.0, |last| last.time + last.values[1] / 1_000.0 - time),
    };
    // No number where no interval is known.
    if left > 0.0 {
        Duration::from_secs_f64(left) + SETTLES
    } else {
        OVERDUE
    }
}

/// What one lease wants: the oldest time (Unix seconds), infinity for none,
/// and whether the newest page is kept up to date for it.
struct Want {
    since: Cell<f64>,
    follows: Cell<bool>,
}

/// What a feed is of: the exchange, its catalog's id of the market, what
/// about it, and how far apart the points are.
type Key = (String, String, Metric, Option<HistoryInterval>);
/// The past of one metric of one market, shared by its leases.
type Feed = FeedNode<Key, Pages>;

/// What a feed keeps, and the task that adds to it.
struct Pages {
    ferris: Ferris,
    key: Key,
    state: RefCell<State>,
    wants: RefCell<Vec<Weak<Want>>>,
    task: RefCell<Option<TaskHandle>>,
    doing: Cell<Doing>,
}

/// What a feed's task is at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Nothing,
    Asking,
    Waiting(Instant),
}

impl Pages {
    /// The oldest time any lease wants, and whether one follows the newest.
    fn wanted(&self) -> (f64, bool) {
        let mut wants = self.wants.borrow_mut();
        wants.retain(|want| want.strong_count() > 0);
        let wants = wants.iter().filter_map(Weak::upgrade);
        wants.fold((f64::INFINITY, false), |(since, follows), want| {
            (since.min(want.since.get()), follows || want.follows.get())
        })
    }

    fn next(&self) -> Next {
        let (goal, followed) = self.wanted();
        self.state.borrow().next(goal, followed, now())
    }

    /// The request for `ask`.
    fn path(&self, ask: Ask) -> String {
        let (exchange, market, metric, interval) = &self.key;
        let points = self.state.borrow().points(ask, self.wanted().0);
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("exchange", exchange);
        query.append_pair("marketId", market);
        query.append_pair("metric", metric.id());
        if let Some(interval) = interval {
            query.append_pair("interval", interval.id());
        }
        if let Ask::Older(until) = ask {
            query.append_pair("until", &format!("{until:.0}"));
        }
        query.append_pair("limit", &format!("{points:.0}"));
        format!("/v1/market-history?{}", query.finish())
    }
}

/// Has `feed` do what it is to do next, unless its task is at it already.
fn pursue(feed: &Rc<Feed>) {
    let pages = feed.state();
    let next = pages.next();
    let busy = match (pages.doing.get(), next) {
        (Doing::Asking, _) | (_, Next::Rest) => true,
        (Doing::Waiting(until), Next::Wait(at)) => until <= at,
        _ => false,
    };
    if busy {
        return;
    }
    let task = TaskHandle::spawn(work(Rc::downgrade(feed)));
    let ended = pages.task.borrow_mut().replace(task);
    drop(ended);
}

/// Does what the feed is to do until there is nothing.
async fn work(feed: Weak<Feed>) {
    loop {
        let Some(held) = feed.upgrade() else {
            return;
        };
        let pages = held.state();
        match pages.next() {
            Next::Rest => {
                pages.doing.set(Doing::Nothing);
                return;
            }
            Next::Wait(at) => {
                pages.doing.set(Doing::Waiting(at));
                drop(held);
                timer_until(at).await;
            }
            Next::Ask(ask) => {
                pages.doing.set(Doing::Asking);
                let (http, metric) = (pages.ferris.http.clone(), pages.key.2);
                let request = Request::get(pages.path(ask)).can_wait(Duration::ZERO);
                if let Ask::Older(_) = ask {
                    let mut state = pages.state.borrow_mut();
                    Rc::make_mut(&mut state.history).loading_older = true;
                    drop(state);
                    held.notify();
                }
                drop(held);
                let reply = http.send::<Value>(request).await;
                let page = reply.and_then(|reply| read(metric, &reply));
                let Some(held) = feed.upgrade() else {
                    return;
                };
                let pages = held.state();
                match page {
                    Ok(page) => {
                        let mut state = pages.state.borrow_mut();
                        state.land(ask, page, now(), unix_ms() / 1_000.0);
                    }
                    Err(error) => {
                        let (exchange, market, ..) = &pages.key;
                        log::warn!(
                            "Market history: no {} of {exchange} {market} ({}: {})",
                            metric.id(),
                            error.code,
                            error.message
                        );
                        pages.state.borrow_mut().fail(ask, &error, now());
                    }
                }
                held.notify();
            }
        }
    }
}

impl Ferris {
    /// A lease on the past of `metric` of the market of `exchange` its
    /// catalog calls `market_id`
    /// ([`Directory::market_id`](crate::data::markets::Directory::market_id)),
    /// its points `interval` apart (what [`Capabilities::history`] says):
    /// the shared feed, started if no lease holds it. `on_change` is told
    /// each time it changes, until the lease drops.
    pub fn market_history(
        &self,
        exchange: &str,
        market_id: &str,
        metric: Metric,
        interval: Option<HistoryInterval>,
        on_change: impl Fn() + 'static,
    ) -> HistoryFeed {
        let key = (exchange.to_owned(), market_id.to_owned(), metric, interval);
        let lease = self.feeds.hub::<Key, Pages>().lease(
            key.clone(),
            || Pages {
                ferris: self.clone(),
                key,
                state: RefCell::new(State {
                    history: Rc::new(History {
                        interval,
                        ..History::default()
                    }),
                    ..State::default()
                }),
                wants: RefCell::default(),
                task: RefCell::default(),
                doing: Cell::new(Doing::Nothing),
            },
            pursue,
            on_change,
        );
        let want = Rc::new(Want {
            since: Cell::new(f64::INFINITY),
            follows: Cell::new(false),
        });
        lease.state().wants.borrow_mut().push(Rc::downgrade(&want));
        HistoryFeed { lease, want }
    }
}

/// One consumer's lease on a market's past (see [`Ferris::market_history`]).
/// Dropping it stops its `on_change`, and the last lease ends the feed.
#[must_use = "dropping a history feed releases it"]
pub struct HistoryFeed {
    lease: FeedLease<Key, Pages>,
    want: Rc<Want>,
}

impl HistoryFeed {
    /// What there is of it.
    pub fn past(&self) -> Past {
        self.lease.state().state.borrow().past()
    }

    /// Wants the points from `since` (Unix seconds) on, instead of what it
    /// wanted before: they are asked for until they are there or there are
    /// no more, and `on_change` hears as they come. What no lease wants any
    /// more is not asked for any further.
    pub fn want_older(&self, since: f64) {
        self.want.since.set(since);
        pursue(self.lease.node());
    }

    /// Keeps the newest points up to date from now on, or no more.
    pub fn follow(&self, follows: bool) {
        self.want.follows.set(follows);
        pursue(self.lease.node());
    }
}

#[cfg(test)]
mod tests;
