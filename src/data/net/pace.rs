//! When something is asked again: how long after a failure ([`backoff`]),
//! and how what many consumers missed at once is spread out ([`Turns`]).
//!
//! An API that comes back after an outage meets every client that waited
//! for it, and each client everything it missed. So no wait is exactly as
//! long as another client's, and what one client asks again goes out one
//! request after another rather than all in one instant.

use std::{cell::Cell, time::Duration};

use nsh_core::{
    prelude::*,
    time::{Instant, now, unix_ms},
};

/// The wait after the first failure; each one after it doubles it.
const FIRST_RETRY: Duration = Duration::from_secs(1);
/// How far apart two requests of one [`Turns`] go out.
const APART: Duration = Duration::from_millis(60);

/// A second after the first failure, twice as long after each one more in a
/// row.
pub(crate) fn doubled(failures: u32) -> Duration {
    FIRST_RETRY.saturating_mul(1 << failures.saturating_sub(1).min(16))
}

/// How long to wait after `failures` failures in a row (at least one) before
/// asking again: [`doubled`] up to `cap`, less up to a quarter.
pub(crate) fn backoff(failures: u32, cap: Duration) -> Duration {
    jittered(doubled(failures).min(cap))
}

/// `wait` less up to a quarter of it, by the clock's milliseconds: two
/// clients do not read the same ones, and a test's clock says which.
pub(crate) fn jittered(wait: Duration) -> Duration {
    // Fibonacci hashing: neighbouring milliseconds land far apart.
    let mixed = (unix_ms() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    wait.mul_f64(1.0 - 0.25 * mixed as f64 / f64::from(u32::MAX))
}

/// The turns of requests that would otherwise all go out at once: the first
/// goes at once, each next one [`APART`] after the one before it.
#[derive(Default)]
pub(crate) struct Turns(Cell<Option<Instant>>);

impl Turns {
    /// When the next request may go.
    pub(crate) fn next(&self) -> Instant {
        let now = now();
        let at = self.0.get().map_or(now, |last| now.max(last + APART));
        self.0.set(Some(at));
        at
    }

    /// Waits for the next turn.
    pub(crate) async fn turn(&self) {
        let at = self.next();
        if at > now() {
            timer_until(at).await;
        }
    }
}
