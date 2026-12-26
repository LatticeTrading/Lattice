//! The watch over a shared socket's connection: when it is asked whether it
//! is still there, how long it may take to answer, and what becomes of it
//! when it does not (see [`super`] for the whole).
//!
//! **When it is asked.** Once nothing has arrived for
//! [`SocketConfig::silence`]. Topics that stream answer that by themselves,
//! so an ask means they stopped. A connection whose answer is all there is
//! to hear is quiet by nature: each such answer doubles the silence it is
//! allowed, up to [`SocketConfig::quiet_interval`], and data brings it back.
//! A connection that streams is still asked every
//! [`SocketConfig::keepalive_interval`].
//!
//! **How long it may take.** [`ANSWER_TIMES`] its slowest recent round trip
//! ([`Pace`]), within [`SocketConfig::answer_within`]. Any valid frame is
//! the answer: behind a backlog on a slow link the pong comes last, and the
//! frames ahead of it say as much.
//!
//! **Whose silence it is.** A frame that arrived while the engine was busy
//! waits unread, as does everything on a device asleep or in a throttled
//! browser tab. A timer that fires late says so, and the wait starts over
//! (at most [`LATE_WAITS`] times); one on time still gives what has arrived
//! [`SETTLE`] to be read before the connection is judged.
//!
//! **What becomes of it.** It is doubted: set aside, not dropped, while the
//! link works on another. It is taken back the moment it speaks, and let go
//! when the other opens or it closes.

use std::{rc::Weak, time::Duration};

use nsh_core::{
    prelude::*,
    time::{Instant, now},
    websocket::WebSocketData,
};

use super::{
    After, Core, Doubted, Failure, Link, SocketConfig, SocketProtocol, State, TopicPhase, set_phase,
};
use crate::data::net::task::TaskHandle;

/// How many of its slowest recent round trips an answer may take.
const ANSWER_TIMES: u32 = 4;
/// How long what has arrived is given to be read before a judgement.
const SETTLE: Duration = Duration::from_millis(100);
/// How late a timer fires on an engine that was busy or asleep meanwhile.
const LATE: Duration = Duration::from_millis(500);
/// How often a wait starts over for having ended late.
const LATE_WAITS: u32 = 3;
/// The least a handshake is given.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// How old an attempt to connect is when news of the network replaces it.
const YOUNG: Duration = Duration::from_secs(1);

/// A random factor from a half to one, for the waits between attempts. All
/// of the wait when the system has no random source.
pub(super) fn spread() -> f64 {
    let mut byte = [u8::MAX];
    match getrandom::getrandom(&mut byte) {
        Ok(()) => 0.5 + f64::from(byte[0]) / 510.0,
        Err(_) => 1.0,
    }
}

/// How long a server takes to answer, kept over its connections.
#[derive(Default)]
pub(super) struct Pace {
    /// The slowest recent round trip: a slower one at once, faster ones
    /// little by little.
    round_trip: Duration,
    /// How long the last handshake took.
    handshake: Option<Duration>,
}

impl Pace {
    /// A connection opened after a handshake of `took`, which is about three
    /// round trips (TCP, TLS, HTTP): what there is to go by until a ping is
    /// answered.
    pub(super) fn opened(&mut self, took: Duration) {
        self.handshake = Some(took);
        self.round_trip = took / 3;
    }

    /// A ping was answered after `round_trip`. One slower than answers are
    /// waited for at `most` (a pong behind a long backlog) counts as that.
    pub(super) fn answered(&mut self, round_trip: Duration, most: Duration) {
        let round_trip = round_trip.min(most / ANSWER_TIMES);
        self.round_trip = round_trip.max((self.round_trip * 7 + round_trip) / 8);
    }

    /// How long an answer may take.
    fn answer(&self, [least, most]: [Duration; 2]) -> Duration {
        (self.round_trip * ANSWER_TIMES).max(least).min(most)
    }

    /// How long reconnect attempt `attempt` may take: several times what the
    /// last handshake took, so an attempt the network swallowed soon makes
    /// room for the next. Every third is given more than the one before, for
    /// a link that has become slower since. `most` while nothing is known.
    pub(super) fn handshake(&self, attempt: usize, most: Duration) -> Duration {
        let Some(took) = self.handshake else {
            return most;
        };
        let quick = (took * 5).max(HANDSHAKE);
        let patience = match attempt % 3 {
            0 => u32::try_from(attempt / 3)
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            _ => 1,
        };
        quick.saturating_mul(patience).min(most)
    }
}

/// What the watch over one connection goes by.
#[derive(Default)]
pub(super) struct Watched {
    /// When a valid frame last arrived.
    pub(super) last_heard: Option<Instant>,
    /// Whether topics' data arrived since the connection was last asked.
    pub(super) streamed: bool,
    /// When the ping went out whose pong has not come yet.
    pub(super) pong_due: Option<Instant>,
    /// When it was last asked, or opened.
    asked: Option<Instant>,
    /// The silence it is allowed while nothing streams.
    silence: Duration,
}

impl Watched {
    /// A connection that opened at `at`.
    pub(super) fn opened(at: Instant, silence: Duration) -> Self {
        Self {
            last_heard: Some(at),
            asked: Some(at),
            silence,
            ..Self::default()
        }
    }

    /// When it is asked next.
    fn next(&self, config: &SocketConfig) -> Option<Instant> {
        let silence = if self.streamed {
            config.silence
        } else {
            self.silence
        };
        let silent = self.last_heard? + silence;
        Some(silent.min(self.asked? + config.keepalive_interval))
    }

    /// It is asked at `at`.
    fn ask(&mut self, at: Instant, config: &SocketConfig) {
        self.silence = if std::mem::take(&mut self.streamed) {
            config.silence
        } else {
            (self.silence * 2).min(config.quiet_interval)
        };
        self.asked = Some(at);
        self.pong_due = Some(at);
    }
}

impl<P: SocketProtocol> State<P> {
    /// The generation of the connection about to be made, now the current.
    pub(super) fn next_generation(&mut self) -> u64 {
        self.newest += 1;
        self.generation = self.newest;
        self.generation
    }

    /// Whether `generation` is the connection the link is at. A doubted one is
    /// not, though its number stands until the next attempt to connect.
    pub(super) fn is_current(&self, generation: u64) -> bool {
        let doubted = self.doubted.as_ref();
        self.generation == generation
            && doubted.is_none_or(|doubted| doubted.generation != generation)
    }

    /// Whether connection `generation` is the current one, and open.
    fn is_open(&self, generation: u64) -> bool {
        self.generation == generation && matches!(self.link, Link::Open { .. })
    }
}

impl<P: SocketProtocol> Core<P> {
    /// Watches over connection `generation` while it is open, asking it for
    /// the first time `at_once` or when its silence calls for it. `None` for
    /// a protocol without a ping.
    pub(super) fn watch(&self, generation: u64, mut at_once: bool) -> Option<TaskHandle> {
        self.protocol.ping_frame()?;
        let me = self.me.clone();
        Some(TaskHandle::spawn(async move {
            loop {
                while !std::mem::take(&mut at_once) {
                    let Some(due) = me.upgrade().and_then(|core| core.next_ask(generation)) else {
                        return;
                    };
                    if due <= now() {
                        break;
                    }
                    timer_until(due).await;
                }
                let Some((asked, limit)) = me.upgrade().and_then(|core| core.ask(generation))
                else {
                    return;
                };
                match answered(&me, generation, asked, limit).await {
                    Some(true) => {}
                    Some(false) => {
                        if let Some(core) = me.upgrade() {
                            core.doubt(generation);
                        }
                        return;
                    }
                    None => return,
                }
            }
        }))
    }

    /// When connection `generation` is asked next; `None` once it is over.
    fn next_ask(&self, generation: u64) -> Option<Instant> {
        let state = self.state.borrow();
        if !state.is_open(generation) {
            return None;
        }
        state.watched.next(&self.config)
    }

    /// Sends connection `generation` a ping: when, and how long its answer
    /// may take. `None` once the connection is over.
    fn ask(&self, generation: u64) -> Option<(Instant, Duration)> {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        if state.generation != generation {
            return None;
        }
        let Link::Open { socket, .. } = &mut state.link else {
            return None;
        };
        socket
            .send(WebSocketData::Text(self.protocol.ping_frame()?))
            .ok()?;
        let at = now();
        state.watched.ask(at, &self.config);
        Some((at, state.pace.answer(self.config.answer_within)))
    }

    /// Whether connection `generation` said anything since `asked`; `None`
    /// once it is over.
    fn heard_since(&self, generation: u64, asked: Instant) -> Option<bool> {
        let (heard, unreported) = {
            let state = self.state.borrow();
            if !state.is_open(generation) {
                return None;
            }
            (
                state.watched.last_heard.is_some_and(|at| at >= asked),
                state.unrouted.frames != state.reported_frames.get(),
            )
        };
        // Unrouted frames are counted silently; this is where a growing
        // count reaches the status at the latest.
        if unreported {
            self.publish();
        }
        Some(heard)
    }

    /// Connection `generation` did not answer in time: its topics are told,
    /// and it is set aside while the link works on another.
    fn doubt(&self, generation: u64) {
        let mut after = After {
            status: true,
            ..After::default()
        };
        {
            let mut state = self.state.borrow_mut();
            let state = &mut *state;
            if !state.is_open(generation) {
                return;
            }
            let Link::Open { socket, .. } = std::mem::replace(&mut state.link, Link::Idle) else {
                return;
            };
            state.doubted = Some(Doubted {
                generation,
                socket,
                last_heard: state.watched.last_heard,
            });
            for topic in state.topics.values_mut() {
                if matches!(topic.phase, TopicPhase::Subscribed | TopicPhase::Live) {
                    set_phase(topic, TopicPhase::Silent, &mut after);
                }
            }
            log::debug!("{}: no answer; opening another connection", self.label);
            state.last_failure = Some(Failure::now(
                "KEEPALIVE_TIMEOUT",
                "the connection stopped answering",
            ));
            state.attempt = 0;
            self.reconnect(state);
        }
        self.finish(after);
    }

    /// The doubted connection spoke: when it is `generation`, it is the
    /// current one again, and what was to replace it is let go. Whether it
    /// was.
    pub(super) fn believe(&self, generation: u64) -> bool {
        let mut after = After {
            status: true,
            ..After::default()
        };
        {
            let mut state = self.state.borrow_mut();
            let state = &mut *state;
            let Some(doubted) = state
                .doubted
                .take_if(|doubted| doubted.generation == generation)
            else {
                return false;
            };
            state.generation = generation;
            state.watched = Watched::opened(now(), self.config.silence);
            // Drops the attempt under way.
            state.link = Link::Open {
                socket: doubted.socket,
                _watch: self.watch(generation, false),
            };
            state.attempt = 0;
            state.failures = 0;
            state.proven = true;
            state.retry_at = None;
            for topic in state.topics.values_mut() {
                if let Some(phase) = topic.before_silence {
                    set_phase(topic, phase, &mut after);
                }
            }
        }
        self.finish(after);
        true
    }

    /// The doubted connection closed, when it is `generation`: its topics
    /// wait for the one being opened.
    pub(super) fn doubted_closed(&self, generation: u64) {
        let mut after = After {
            status: true,
            ..After::default()
        };
        {
            let mut state = self.state.borrow_mut();
            let state = &mut *state;
            if state
                .doubted
                .take_if(|doubted| doubted.generation == generation)
                .is_none()
            {
                return;
            }
            state.latency = None;
            for topic in state.topics.values_mut() {
                set_phase(topic, TopicPhase::Connecting, &mut after);
            }
        }
        self.finish(after);
    }

    /// Checks the connection each time the device wakes from sleep or comes
    /// by a network, as far as the platform says ([`wake_count`],
    /// [`network`]). Ends with the current owner.
    pub(super) fn follow_device(&self) {
        let me = self.me.clone();
        let device = computed(|| (wake_count(), network().kind));
        let known = std::cell::Cell::new(None);
        effect(move || {
            let device = device.get();
            if known.replace(Some(device)).is_none() || !untracked(network).online() {
                return;
            }
            if let Some(core) = me.upgrade() {
                untracked(|| core.check());
            }
        });
    }

    /// Asks an open connection at once, and makes the next attempt to
    /// connect now, the backoff starting over.
    fn check(&self) {
        let mut after = After {
            status: true,
            ..After::default()
        };
        {
            let mut state = self.state.borrow_mut();
            let state = &mut *state;
            let generation = state.generation;
            let young = state
                .attempted_at
                .is_some_and(|at| now().saturating_duration_since(at) < YOUNG);
            match &mut state.link {
                Link::Open { _watch: watch, .. } => *watch = self.watch(generation, true),
                Link::Retrying { .. } => {
                    state.attempt = 0;
                    self.connect(state, &mut after);
                }
                Link::Connecting { .. } if !young => {
                    state.attempt = 0;
                    self.connect(state, &mut after);
                }
                Link::Idle | Link::Connecting { .. } => {}
            }
        }
        self.finish(after);
    }
}

/// Whether connection `generation` answered what it was asked at `asked`
/// within `limit`, as far as the engine was there to hear it; `None` once
/// the connection is over.
async fn answered<P: SocketProtocol>(
    me: &Weak<Core<P>>,
    generation: u64,
    asked: Instant,
    limit: Duration,
) -> Option<bool> {
    let heard = || me.upgrade()?.heard_since(generation, asked);
    for _ in 0..=LATE_WAITS {
        let due = now() + limit;
        timer_until(due).await;
        if heard()? {
            return Some(true);
        }
        timer(SETTLE).await;
        if heard()? {
            return Some(true);
        }
        if now() <= due + SETTLE + LATE {
            break;
        }
    }
    Some(false)
}
