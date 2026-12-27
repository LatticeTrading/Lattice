//! A list of trades brought up to date without asking for all of it again:
//! what an exchange's integration makes of the trades it holds of an
//! account and of those since the newest of them.
//!
//! A refresh asks for every trade from some time on ([`since`]) and joins
//! what comes to what is held ([`joined`]). Which trades are held is never
//! taken from the held list alone: a stream may have added newer ones after
//! a gap, so the integration keeps the time up to which it has asked.

use std::collections::HashSet;

use super::model::Fill;

/// How far before the newest trade known a refresh asks from, in
/// milliseconds. Several trades share a millisecond, and an exchange may
/// answer from a copy that is moments behind: a trade it had not listed yet
/// is older than the newest by seconds at most, and what is asked for twice
/// is told apart by its id.
const OVERLAP_MS: f64 = 60_000.0;

/// From when a refresh asks, in whole Unix milliseconds, everything up to
/// the trade at `known_ms` being known.
pub(in crate::data) fn since(known_ms: f64) -> u64 {
    // Whole milliseconds since 1970 fit a `u64` for good.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let since = (known_ms - OVERLAP_MS).max(0.0) as u64;
    since
}

/// `held` with `reply`, both newest first, as one list of the latest `most`:
/// what asking for the whole list would give.
///
/// A trade in both is the reply's, in the reply's place. One that is only
/// held stays: it is older than what was asked for, or a stream brought it
/// after the reply was made, or the exchange answered from a copy that does
/// not have it yet. Of two at one time the one only held is the newer.
pub(in crate::data) fn joined(held: &[Fill], reply: Vec<Fill>, most: usize) -> Vec<Fill> {
    let told: HashSet<&str> = reply.iter().map(|fill| fill.id.as_str()).collect();
    let mut kept: Vec<Fill> = Vec::with_capacity(held.len().min(most));
    kept.extend(
        held.iter()
            .filter(|fill| !told.contains(fill.id.as_str()))
            .cloned(),
    );
    drop(told);
    let mut all = Vec::with_capacity((kept.len() + reply.len()).min(most));
    let (mut kept, mut reply) = (kept.into_iter().peekable(), reply.into_iter().peekable());
    while all.len() < most {
        let next = match (kept.peek(), reply.peek()) {
            (Some(held), Some(told)) if told.time_ms > held.time_ms => reply.next(),
            (Some(_), _) => kept.next(),
            (None, _) => reply.next(),
        };
        match next {
            Some(fill) => all.push(fill),
            None => break,
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::portfolio::TradeSide;

    fn fill(id: &str, time_ms: f64) -> Fill {
        Fill {
            id: id.to_owned(),
            time_ms,
            instrument: "BTC".to_owned(),
            side: TradeSide::Buy,
            action: None,
            price: 61_000.0,
            size: 0.01,
            fee: None,
            fee_asset: None,
            closed_pnl: None,
            taker: None,
            liquidated: false,
        }
    }

    /// Trades by their ids and times, newest first.
    fn fills(listed: &[(&str, f64)]) -> Vec<Fill> {
        listed.iter().map(|(id, at)| fill(id, *at)).collect()
    }

    fn ids(fills: &[Fill]) -> Vec<&str> {
        fills.iter().map(|fill| fill.id.as_str()).collect()
    }

    #[test]
    fn what_is_asked_again_joins_what_is_held_each_once() {
        let held = fills(&[
            ("5", 50.0),
            ("4", 40.0),
            ("3", 30.0),
            ("2", 30.0),
            ("1", 10.0),
        ]);
        // From 30 on: two at 30 in the reply's order, one listed late
        // between two known, and the new ones.
        let reply = fills(&[
            ("7", 60.0),
            ("6", 60.0),
            ("5", 50.0),
            ("late", 45.0),
            ("4", 40.0),
            ("3", 30.0),
            ("2", 30.0),
        ]);
        let all = joined(&held, reply, 100);
        assert_eq!(ids(&all), ["7", "6", "5", "late", "4", "3", "2", "1"]);
        // No more than the latest are kept.
        assert_eq!(
            ids(&joined(&all, fills(&[("8", 70.0)]), 3)),
            ["8", "7", "6"]
        );
        assert_eq!(ids(&joined(&[], fills(&[("1", 1.0)]), 3)), ["1"]);
        assert_eq!(ids(&joined(&held, Vec::new(), 2)), ["5", "4"]);
    }

    #[test]
    fn a_reply_that_is_behind_takes_nothing_away() {
        // The stream brought two the reply does not have, one of them in the
        // millisecond of its newest.
        let held = fills(&[("4", 40.0), ("3", 30.0), ("1", 10.0)]);
        let reply = fills(&[("2", 30.0), ("1", 10.0)]);
        assert_eq!(ids(&joined(&held, reply, 100)), ["4", "3", "2", "1"]);
    }

    #[test]
    fn a_refresh_asks_from_a_minute_before_what_is_known() {
        assert_eq!(since(1_798_271_543_550.0), 1_798_271_483_550);
        assert_eq!(since(5.0), 0);
    }
}
