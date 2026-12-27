//! Networking that every integration shares and none owns.
//!
//! An integration (Ferris today; an exchange or news API later) is built
//! from these parts, each usable on its own:
//!
//! - [`HttpClient`]: one API origin, JSON in and out, a deadline on every
//!   request and one [`ApiError`] model. It runs on NSH's `fetch`, so it is
//!   the platform's network stack on desktop and the browser's on the web.
//! - [`SharedSocket`]: one physical WebSocket for the API, multiplexed by
//!   topic and reference counted. The first subscriber to a topic subscribes
//!   on the server, later ones share it, the last one leaving unsubscribes
//!   (after a short grace, so a re-render does not churn), and the socket
//!   closes when no topic is left. It reconnects with capped backoff,
//!   resubscribes everything on reconnect, and asks a socket that falls
//!   silent, replacing one that does not answer. The API's wire format is a
//!   [`SocketProtocol`].
//! - [`Queries`]: shared, keyed requests. However many consumers watch a
//!   key, one request is in flight; a watched key is refetched on its
//!   interval and the value is kept for the next consumer.
//! - [`FeedHub`]: shared live feeds, one per key (a market's trades),
//!   started by the first lease and ended by the last; [`FeedHubs`] holds
//!   one hub per feed type.
//! - [`Shelf`]: what may be shown again at the next launch, kept on disk (in
//!   the browser's cache on the web): never anything that could be taken for
//!   the market as it is now.
//! - [`Line`]: how many of a client's requests that can wait are out at
//!   once, by what the line shows it carries.
//! - [`RateBudget`]: what an API lets one client ask of it in a window of
//!   time, spent before each request of an API the app asks directly (an
//!   exchange's own), so the user's limit there is kept by the user's app.
//!   How long a request may wait for it is its [`Urgency`]; what the user
//!   does never waits.
//! - [`StatusBoard`]: each socket and query hub reports its health there,
//!   which is what the connection indicator shows. What a source carries
//!   and for whom is read from the source itself when the connection panel
//!   asks ([`SharedSocket::details`], [`Queries::details`]): every
//!   subscription, watch and lease notes who made it ([`Consumer`]).
//!
//! Everything runs on the engine thread. A long-lived task (a socket's
//! driver, a poll loop) is owned by its service, never by whichever widget
//! happened to ask first, so a widget closing cannot end a stream another
//! widget still uses. Consumer code the plumbing calls (callbacks, fetches,
//! watcher signals) runs contained: its panic costs that consumer that one
//! call, not the shared socket or poll loop (desktop builds; on the web a
//! panic aborts the module, see `guard.rs`).

mod budget;
mod consumer;
mod error;
mod feed;
mod guard;
mod http;
mod json;
mod lanes;
mod line;
mod pace;
mod query;
mod shelf;
mod socket;
mod status;
mod task;

pub use budget::{Pace, RateBudget, Urgency};
pub use consumer::{Consumer, Held};
pub(crate) use error::sanitize;
pub use error::{ApiError, ErrorKind};
pub use feed::{FeedHub, FeedHubs, FeedLease, FeedNode};
pub use http::{ErrorDecoder, HttpClient, HttpOptions, Request};
pub use json::{Figure, canonical_json};
pub(crate) use lanes::Lanes;
pub use line::Line;
pub(crate) use pace::{Turns, backoff};
pub use query::{Kept, Queries, QuerySpec, QueryState, UNSERVED_RETRY, Watch, WeakQueries};
pub use shelf::{Keep, Shelf};
#[cfg(test)]
pub(crate) use socket::ScriptedSocket;
pub use socket::{
    Inbound, ReplacedBy, Route, SharedSocket, SocketConfig, SocketProtocol, Subscription,
    TopicPhase, WeakSocket,
};
pub use status::{
    Alias, Failure, Feed, FeedState, Health, Link, LinkState, SourceDetails, SourceStatus,
    StatusBoard, Subject, Transport, Unrouted,
};
pub(crate) use task::deadline;
pub(crate) use task::{TaskHandle, TaskSet};
