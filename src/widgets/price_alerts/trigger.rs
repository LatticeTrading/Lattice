//! How an alert comes to fire: what it makes of each reading of its
//! market ([`Track::take`]), which is all there is to it, so it is checked
//! without a market or a clock (`tests.rs`).
//!
//! An alert fires on a crossing, once:
//!
//! - its first reading only says where it starts. Short of its level it is
//!   armed. Already past it, it has nothing to cross: it waits for the
//!   market to come back (`Past`), and tells nobody;
//! - armed, the first reading at its level or past it fires it
//!   (`Triggered`);
//! - fired (or past from the start), it does not fire again while the
//!   market stays there. It is armed again once the market is back short of
//!   the level by a margin, so that a price resting on its level does not
//!   fire with every tick: [`REARM_BAND`] of the level for a price, half of
//!   the move for a move; a funding rate, which is said seldom, only has to
//!   be short of its level.
//!
//! A move is measured against what the session itself has read
//! ([`Window`]): a rise from the lowest price it read in the window, a
//! fall from the highest. Nothing is asked of the past, so a window is only
//! as long as the alert has been running; a move that happened before it
//! was armed is not one it tells of.
//!
//! A reading with nothing in it (no price yet, a stream that stopped)
//! changes nothing: the alert keeps where it was.

use std::collections::VecDeque;

use super::settings::{Condition, Kind};

/// How far back short of its level, as a share of it, a price has to be
/// for its alert to be armed again.
pub(super) const REARM_BAND: f64 = 0.001;
/// How many spans of time a window is kept as: each keeps the lowest and
/// the highest price read in it, so a day of ticks is a few hundred
/// figures.
const BUCKETS: f64 = 240.0;

/// What an alert's market reads now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Reading {
    pub price: Option<f64>,
    /// Its funding rate, in percent per eight hours.
    pub funding: Option<f64>,
}

/// Where an alert is on its way to firing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// It has read nothing yet.
    Waiting,
    Armed,
    /// Past its level since its first reading: it has not fired.
    Past,
    /// It fired, and the market has not come back since.
    Triggered,
}

/// How far a reading is from firing its alert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gap {
    /// What the price has to move by to be at its level, as a share of
    /// the price: above zero for a level over it.
    Price(f64),
    /// What the funding rate has to move by, in points of a percent.
    Funding(f64),
}

/// A reading against its alert's condition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Gauge {
    /// At the level or past it.
    pub past: bool,
    /// Short of it by enough to arm the alert again.
    pub clear: bool,
    pub gap: Gap,
    /// What a move is measured from: the window's lowest price for a rise,
    /// its highest for a fall.
    pub from: Option<f64>,
}

/// One span of a window: the lowest and the highest price read in it.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    start_ms: f64,
    low: f64,
    high: f64,
}

/// The prices read over the last while, as their lows and highs.
#[derive(Debug)]
pub(super) struct Window {
    span_ms: f64,
    buckets: VecDeque<Bucket>,
}

impl Window {
    pub fn new(span_ms: f64) -> Self {
        Self {
            span_ms,
            buckets: VecDeque::new(),
        }
    }

    /// Takes `price`, read at `now_ms`, and lets go of what is older than
    /// the window.
    pub fn push(&mut self, price: f64, now_ms: f64) {
        let width = self.span_ms / BUCKETS;
        while self
            .buckets
            .front()
            .is_some_and(|bucket| bucket.start_ms + width <= now_ms - self.span_ms)
        {
            self.buckets.pop_front();
        }
        match self.buckets.back_mut() {
            Some(bucket) if (bucket.start_ms..bucket.start_ms + width).contains(&now_ms) => {
                bucket.low = bucket.low.min(price);
                bucket.high = bucket.high.max(price);
            }
            _ => self.buckets.push_back(Bucket {
                start_ms: now_ms,
                low: price,
                high: price,
            }),
        }
    }

    /// The lowest price it holds.
    pub fn low(&self) -> Option<f64> {
        self.buckets
            .iter()
            .map(|bucket| bucket.low)
            .reduce(f64::min)
    }

    /// The highest price it holds.
    pub fn high(&self) -> Option<f64> {
        self.buckets
            .iter()
            .map(|bucket| bucket.high)
            .reduce(f64::max)
    }
}

/// One alert on its way to firing: where it is, and for a move the prices
/// it has read.
#[derive(Debug)]
pub(super) struct Track {
    phase: Phase,
    window: Option<Window>,
    /// What its last reading came to; none while that had nothing for it.
    gauge: Option<Gauge>,
}

impl Track {
    /// An alert of `condition` that has read nothing.
    pub fn new(condition: &Condition) -> Self {
        Self {
            phase: Phase::Waiting,
            window: condition.span().map(|span| Window::new(span.ms())),
            gauge: None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// What its last reading came to.
    pub fn gauge(&self) -> Option<Gauge> {
        self.gauge
    }

    /// Takes `reading`, made at `now_ms`, of the market `condition` is
    /// set on. True when the alert fires on it: it was armed, and this is
    /// the reading that crossed its level.
    pub fn take(&mut self, condition: &Condition, reading: Reading, now_ms: f64) -> bool {
        self.gauge = self.measure(condition, reading, now_ms);
        let Some(gauge) = self.gauge else {
            return false;
        };
        match self.phase {
            Phase::Waiting => {
                self.phase = if gauge.past {
                    Phase::Past
                } else {
                    Phase::Armed
                };
                false
            }
            Phase::Armed if gauge.past => {
                self.phase = Phase::Triggered;
                true
            }
            Phase::Past | Phase::Triggered if gauge.clear => {
                self.phase = Phase::Armed;
                false
            }
            Phase::Armed | Phase::Past | Phase::Triggered => false,
        }
    }

    /// `reading` against `condition`; none when it has no figure for it.
    fn measure(&mut self, condition: &Condition, reading: Reading, now_ms: f64) -> Option<Gauge> {
        let (kind, level) = (condition.kind(), condition.level());
        let upward = kind.is_upward();
        let figure = |figure: Option<f64>| figure.filter(|figure| figure.is_finite());
        match kind {
            Kind::Above | Kind::Below => {
                let price = figure(reading.price).filter(|price| *price > 0.0)?;
                let band = if upward { -REARM_BAND } else { REARM_BAND };
                Some(crossing(upward, price, level, level * (1.0 + band), None))
            }
            Kind::Rise | Kind::Fall => {
                let price = figure(reading.price).filter(|price| *price > 0.0)?;
                let window = self.window.as_mut()?;
                window.push(price, now_ms);
                let from = if upward { window.low() } else { window.high() }?;
                let share = if upward { level } else { -level } / 100.0;
                Some(crossing(
                    upward,
                    price,
                    from * (1.0 + share),
                    from * (1.0 + share / 2.0),
                    Some(from),
                ))
            }
            Kind::FundingAbove | Kind::FundingBelow => {
                let rate = figure(reading.funding)?;
                let past = if upward { rate >= level } else { rate <= level };
                Some(Gauge {
                    past,
                    clear: !past,
                    gap: Gap::Funding(level - rate),
                    from: None,
                })
            }
        }
    }
}

/// `price` against the `target` it has to go up to (or down to), which it
/// is clear of again at `cleared`.
fn crossing(upward: bool, price: f64, target: f64, cleared: f64, from: Option<f64>) -> Gauge {
    let (past, clear) = if upward {
        (price >= target, price < cleared)
    } else {
        (price <= target, price > cleared)
    };
    Gauge {
        past,
        clear,
        gap: Gap::Price((target - price) / price),
        from,
    }
}
