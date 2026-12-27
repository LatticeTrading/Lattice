//! A market's price a day ago, for a market whose statistics say nothing
//! of its last 24 hours.
//!
//! Where Ferris's statistics carry a 24h price change, a tile's color is
//! read from them ([`super::board`]) and nothing here is asked for. Where
//! they do not (a backend from before 2026-12-10, or a venue that
//! publishes none: Variational, Phoenix, TxFlow), it is worked out here:
//! the market's hourly candles of the last day and a little more
//! (`fetchOHLCV`, which the Chart's history asks too) say what it traded
//! at 24 hours ago ([`day_ago`]), and its statistics say what it trades at
//! now.
//!
//! One request per such market shown, shared by every heatmap showing it
//! ([`hours_query`]: a query of Ferris's hub, so it is in the connection
//! panel with the rest) and asked again every half hour: the hours it is
//! read from are over, so what a reply holds is good until the day's start
//! has moved on past it. A map of fifty such markets is fifty requests, so
//! they are started a few at a time ([`DayAgo`]), the largest markets
//! first.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};
use serde_json::{Value, json};

use crate::{
    data::{
        SessionScope,
        ferris::{Candle, Ferris, MarketSelection, Operation, RestTarget, Timeframe, candles},
        net::{QuerySpec, QueryState, Request, Subject, Watch, canonical_json},
    },
    widgets::common::Shared,
};

/// The candles the change is read from: the shortest that covers a day
/// with few bars, and puts the day's start within half an hour of a bar's
/// edge.
const BARS: Timeframe = Timeframe::H1;
/// A day, in seconds.
const DAY: f64 = 86_400.0;
/// The hours asked for: the day, the hour that held its start, and two
/// more for a market that did not trade in that one.
const SPAN: f64 = 27.0 * 3_600.0;
/// The bars a reply is asked for at most (no fewer than the Chart's
/// history asks, which is what venues are known to answer).
const LIMIT: u32 = 50;
/// How long one request may take.
const TIMEOUT: Duration = Duration::from_secs(15);
/// How often a market's hours are asked again while a map shows it.
const REFRESH: Duration = Duration::from_secs(30 * 60);
/// The requests not yet answered at one time: the rest wait their turn, so
/// a new map does not ask an exchange for fifty histories at once.
const IN_FLIGHT: usize = 4;

/// What `bars` (hourly, oldest first) say the market traded at a day
/// before `now` (Unix seconds): the open or the close, whichever is nearer
/// that moment, of the last bar that began by then. A market that did not
/// trade in that hour has no bar for it, and what it last traded at before
/// is what it was worth. `None` when no bar began by then (a market listed
/// since, or a reply that starts later) or the price is no price.
pub(super) fn day_ago(bars: &[Candle], now: f64) -> Option<f64> {
    let then = now - DAY;
    let after = bars.partition_point(|bar| bar.time <= then);
    let bar = bars.get(after.checked_sub(1)?)?;
    let price = if then - bar.time < BARS.seconds() / 2.0 {
        bar.open
    } else {
        bar.close
    };
    (price.is_finite() && price > 0.0).then_some(price)
}

/// How much `price` is above what it was (`0.05`: five percent up); `None`
/// when either is no price.
pub(super) fn change(price: f64, was: f64) -> Option<f64> {
    let change = (price - was) / was;
    (price > 0.0 && was > 0.0 && change.is_finite()).then_some(change)
}

/// `market`'s hourly candles of the last 27 hours, oldest first: one
/// shared request per market, asked again every half hour while watched.
/// `None` for a market no request can name.
pub(super) fn hours_query(
    ferris: &Ferris,
    market: &MarketSelection,
) -> Option<QuerySpec<Vec<Candle>>> {
    let RestTarget {
        exchange,
        symbol,
        params,
    } = market.rest_target().ok()?;
    // What the request is of. When it is asked says the hours, so they are
    // no part of its identity.
    let target = json!({
        "exchange": exchange,
        "symbol": symbol,
        "timeframe": BARS.to_string(),
        "params": params,
    });
    let key = format!("ferris:fetchOHLCV:last-day:{}", canonical_json(&target));
    // The client alone: the hub holds the fetch, and Ferris holds the hub.
    let http = ferris.http().clone();
    let query = QuerySpec::new(key, move || {
        let (http, mut body) = (http.clone(), target.clone());
        async move {
            let until = unix_ms();
            body["since"] = json!((until - SPAN * 1_000.0) as i64);
            body["until"] = json!(until as i64);
            body["limit"] = json!(LIMIT);
            let request = Request::post_json(Operation::FetchOhlcv.path(), &body)?.timeout(TIMEOUT);
            let payload: Value = http.send(request).await?;
            Ok(candles::decode(&payload))
        }
    })
    .refresh_every(REFRESH)
    .subject(Subject {
        exchange,
        name: market.symbol.clone(),
        detail: "Hourly candles · last day".to_owned(),
    });
    Some(query)
}

/// A market whose price a day ago is wanted: its catalog id, and how a
/// request names it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Wanted {
    pub id: Rc<str>,
    pub market: Rc<MarketSelection>,
}

/// One market's hours as its query has them.
type Hours = ReadSignal<QueryState<Vec<Candle>>>;
/// The markets watched, by catalog id, and each one's hours.
type Watched = Vec<(Rc<str>, Hours)>;
/// The watches in hand, by catalog id.
type Held = Vec<(Rc<str>, Watch<Vec<Candle>>)>;

/// The hours of the markets a map shows: a watch per market, started a few
/// at a time in the order wanted.
pub(super) struct DayAgo {
    watched: Signal<Shared<Watched>>,
}

impl DayAgo {
    /// Watches the hours of the markets `wanted` names, in its order, and
    /// lets go of the ones it no longer names (the hub keeps their values a
    /// while, so a market that comes back is not asked for again). At most
    /// [`IN_FLIGHT`] first requests are out at a time: the next start as
    /// they are answered. Made under the session, so the watches live as
    /// long as it does, shown or not.
    pub fn follow(
        session: SessionScope,
        ferris: Ferris,
        wanted: Signal<Shared<Vec<Wanted>>>,
    ) -> Self {
        let watched = signal(Shared::new(Watched::new()));
        let held: RefCell<Held> = RefCell::new(Vec::new());
        effect(move || {
            let wanted = wanted.get();
            let mut changed = false;
            {
                let mut held = held.borrow_mut();
                let before = held.len();
                held.retain(|(id, _)| wanted.0.iter().any(|wanted| wanted.id == *id));
                changed |= held.len() != before;
                // Tracked: an answer runs this again, and starts the next.
                let mut waiting = held
                    .iter()
                    .filter(|(_, watch)| watch.state().with(QueryState::is_loading))
                    .count();
                for wanted in wanted.0.iter() {
                    if waiting >= IN_FLIGHT {
                        break;
                    }
                    if held.iter().any(|(id, _)| *id == wanted.id) {
                        continue;
                    }
                    let Some(query) = hours_query(&ferris, &wanted.market) else {
                        continue;
                    };
                    // Under the session, not this effect, which is run
                    // again: the watch's state must outlive the run.
                    let watch = session.run(|| ferris.queries().watch(query));
                    if watch.state().with(QueryState::is_loading) {
                        waiting += 1;
                    }
                    held.push((wanted.id.clone(), watch));
                    changed = true;
                }
            }
            if changed {
                let next = held
                    .borrow()
                    .iter()
                    .map(|(id, watch)| (id.clone(), watch.state()))
                    .collect();
                watched.set(Shared::new(next));
            }
        });
        Self { watched }
    }

    /// What each market watched traded at a day before `now` (Unix
    /// milliseconds), by catalog id, for those whose hours say (tracked).
    pub fn prices(&self, now: f64) -> HashMap<Rc<str>, f64> {
        self.watched.with(|watched| {
            watched
                .0
                .iter()
                .filter_map(|(id, hours)| {
                    let price =
                        hours.with(|state| day_ago(state.data.as_deref()?, now / 1_000.0))?;
                    Some((id.clone(), price))
                })
                .collect()
        })
    }
}
