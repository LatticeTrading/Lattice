//! How far a topic's books are behind the market: a link slower than the
//! topic brings each frame later than the one before, and every one of them
//! looks live.
//!
//! A book says when the venue made it, but the venue's clock and this
//! machine's need not agree, so no single frame tells. The delay of each is
//! held against the least any had on this connection: what is over it is time
//! the frames spent waiting on the way.

use std::time::Duration;

use nsh_core::time::Instant;

/// What frames may be late by before the topic counts as behind: more than a
/// venue's own jitter.
const LATE: Duration = Duration::from_secs(3);
/// How much the least delay grows with time: two clocks run apart by some
/// seconds a day, which is not a late book.
const DRIFT: f64 = 1e-4;

/// The least delay of a topic's frames, on one connection.
#[derive(Default)]
pub(super) struct Delay(Option<Least>);

struct Least {
    /// The local clock's zero: the first frame's arrival.
    from: Instant,
    /// The least delay, in milliseconds between the two clocks, which means
    /// nothing by itself, and when it was last judged (since `from`).
    delay: f64,
    at: f64,
}

impl Delay {
    /// How far a frame that came `now` with a book made at `timestamp` (Unix
    /// milliseconds) is behind, in whole seconds; `None` while it is not.
    pub fn behind(&mut self, timestamp: f64, now: Instant) -> Option<Duration> {
        let least = self.0.get_or_insert(Least {
            from: now,
            delay: f64::INFINITY,
            at: 0.0,
        });
        let at = now.saturating_duration_since(least.from).as_secs_f64() * 1_000.0;
        let delay = at - timestamp;
        least.delay = (least.delay + (at - least.at) * DRIFT).min(delay);
        least.at = at;
        let late = Duration::try_from_secs_f64((delay - least.delay) / 1_000.0).ok()?;
        (late >= LATE).then(|| Duration::from_secs(late.as_secs()))
    }

    /// Another connection: its frames are judged by themselves.
    pub fn reset(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MADE: f64 = 1_700_000_000_000.0;

    /// What `delay` says of a book made `made` seconds in that comes `came`
    /// seconds in, in seconds.
    fn judged(delay: &mut Delay, from: Instant, made: f64, came: f64) -> Option<u64> {
        delay
            .behind(MADE + made * 1_000.0, from + Duration::from_secs_f64(came))
            .map(|behind| behind.as_secs())
    }

    #[test]
    fn books_that_come_later_and_later_are_behind_and_catching_up_ends_it() {
        let (mut delay, from) = (Delay::default(), Instant::now());
        for (made, came, behind) in [
            (0.0, 0.2, None),
            (1.0, 1.1, None),
            (2.0, 4.5, None),
            (3.0, 7.5, Some(4)),
            (4.0, 30.0, Some(25)),
            (31.0, 31.4, None),
        ] {
            assert_eq!(judged(&mut delay, from, made, came), behind, "at {came}");
        }
    }

    #[test]
    fn a_clock_that_is_wrong_or_runs_apart_makes_no_book_late() {
        // The venue's clock an hour ahead, then an hour behind.
        for off in [3_600.0, -3_600.0] {
            let (mut delay, from) = (Delay::default(), Instant::now());
            assert_eq!(judged(&mut delay, from, off, 0.2), None);
            assert_eq!(judged(&mut delay, from, off + 60.0, 60.2), None);
            assert_eq!(judged(&mut delay, from, off + 61.0, 70.7), Some(9));
        }
        // Five seconds a day apart, a book a minute for three days.
        let (mut delay, from) = (Delay::default(), Instant::now());
        for minute in 0..3 * 24 * 60 {
            let made = f64::from(minute) * 60.0;
            let came = made * (1.0 + 5.0 / 86_400.0);
            assert_eq!(
                judged(&mut delay, from, made, came),
                None,
                "minute {minute}"
            );
        }
    }

    #[test]
    fn a_new_connection_is_judged_by_itself() {
        let (mut delay, from) = (Delay::default(), Instant::now());
        assert_eq!(judged(&mut delay, from, 0.0, 0.1), None);
        assert_eq!(judged(&mut delay, from, 1.0, 9.0), Some(7));
        delay.reset();
        assert_eq!(judged(&mut delay, from, 2.0, 10.0), None);
    }
}
