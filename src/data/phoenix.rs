//! Phoenix's own API (the perpetuals exchange on Solana), asked by the app
//! itself.
//!
//! Its public market data comes from Ferris like the other exchanges'; what
//! one wallet holds there is asked of Phoenix from the user's machine, so
//! the requests count against the user's own rate limit. Everything read is
//! public: an address is all it takes, and no key or signature is held or
//! sent.
//!
//! - Replies are the JSON itself, and a refusal is `{ "error": … }`.
//! - Phoenix publishes no rate limit. Every request spends one from a
//!   [`RateBudget`] of [`REQUESTS_PER_MINUTE`] first and waits while the
//!   minute is spent; a `429` all the same spends what is left.
//! - Requests are shared and polled through one [`Queries`] hub, which
//!   reports to the status board as `phoenix.queries`.
//! - A wallet holds one account whose margin its positions share and a
//!   sub-account for each isolated one ([`state`]), each margined apart. One
//!   request tells of them all, their positions and their orders.
//! - Sizes are counted in a market's lots and an exit's prices in its
//!   ticks: how much each is comes from the markets ([`markets`]).
//! - [`accounts`] gives them to the app in the portfolio's shapes
//!   ([`AccountSource`](super::portfolio::AccountSource)), which is all the
//!   account widgets know of Phoenix.
//! - What is not reported: token balances, fees, trades and a history.

mod accounts;
mod markets;
mod state;

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::net::{
    ApiError, HttpClient, HttpOptions, Pace, Queries, RateBudget, SourceDetails, StatusBoard,
};

/// The production API.
pub const PRODUCTION_HTTP: &str = "https://perp-api.phoenix.trade";
/// The requests the app makes a minute at most. Phoenix publishes no
/// limit: this is what an account asked about every minute needs with room
/// for many more.
pub const REQUESTS_PER_MINUTE: u32 = 60;

/// Where Phoenix is, how long to wait for it and how much to ask of it.
#[derive(Clone, Debug)]
pub struct PhoenixConfig {
    /// The HTTP origin.
    pub http_base: String,
    /// The deadline for one request (headers and body).
    pub request_timeout: Duration,
    /// The requests the app makes a minute at most.
    pub requests_per_minute: u32,
}

impl PhoenixConfig {
    pub fn production() -> Self {
        Self {
            http_base: PRODUCTION_HTTP.to_owned(),
            request_timeout: Duration::from_secs(15),
            requests_per_minute: REQUESTS_PER_MINUTE,
        }
    }

    /// Production, unless the build set `LATTICE_PHOENIX_HTTP` (a local
    /// stand-in). Read at compile time, so it works in the web build too.
    pub fn from_build_env() -> Self {
        let mut config = Self::production();
        if let Some(http) = option_env!("LATTICE_PHOENIX_HTTP") {
            http.clone_into(&mut config.http_base);
        }
        config
    }
}

impl Default for PhoenixConfig {
    fn default() -> Self {
        Self::from_build_env()
    }
}

/// The Phoenix client. Cloning is cheap: every clone shares one HTTP
/// client, one budget and one query hub.
#[derive(Clone)]
pub struct Phoenix {
    api: Api,
    queries: Queries,
}

/// What sends the requests: the HTTP client, and the budget each spends
/// from. Kept apart from the query hub so that a query's fetch holds this
/// and not the hub that holds the query.
#[derive(Clone)]
struct Api {
    http: HttpClient,
    budget: RateBudget,
}

impl Api {
    /// Asks for `path` once the budget has room for it, which it waits for
    /// as long as `pace` says.
    async fn get<T: DeserializeOwned>(&self, path: &str, pace: &Pace) -> Result<T, ApiError> {
        self.budget.spend_at(1, pace).await?;
        match self.http.get(path).await {
            Err(error) if error.status == Some(429) => {
                // Something else spends the user's limit too: nothing more
                // goes out until a minute has passed.
                self.budget.exhaust();
                Err(ApiError::api(
                    Some(429),
                    "RATE_LIMITED",
                    "Phoenix's request limit for this connection was reached; \
                     requests resume within a minute",
                ))
            }
            reply => reply,
        }
    }
}

impl Phoenix {
    /// A client for `config` that reports to `status` as
    /// `phoenix.queries`. Nothing is asked until something watches an
    /// account.
    pub fn new(config: &PhoenixConfig, status: StatusBoard) -> Result<Self, ApiError> {
        let http = HttpClient::new(
            &config.http_base,
            HttpOptions {
                timeout: config.request_timeout,
                decode_error,
                ..HttpOptions::default()
            },
        )?;
        Ok(Self {
            api: Api {
                http,
                budget: RateBudget::new(config.requests_per_minute.max(1), Duration::from_secs(60)),
            },
            queries: Queries::new(status, "phoenix.queries", "Phoenix requests"),
        })
    }

    /// Its sources in full, as they stand now.
    pub fn sources(&self) -> Vec<SourceDetails> {
        vec![self.queries.details()]
    }

    /// Drops every query (the app is going away).
    pub(crate) fn shutdown(&self) {
        self.queries.shutdown();
    }
}

/// Reads Phoenix's error replies: `{ "error": "Invalid pubkey format" }`.
fn decode_error(status: u16, body: &[u8]) -> Option<(String, String)> {
    if status < 400 {
        return None;
    }
    let reply: Value = serde_json::from_slice(body).ok()?;
    let message = reply.get("error")?.as_str()?.trim();
    (!message.is_empty()).then(|| (format!("HTTP_{status}"), message.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_reads_as_its_message() {
        assert_eq!(
            decode_error(400, br#"{"error":"Invalid pubkey format"}"#),
            Some(("HTTP_400".to_owned(), "Invalid pubkey format".to_owned()))
        );
        for body in [&b""[..], b"[]", b"<html>Bad gateway</html>", b"{}"] {
            assert_eq!(decode_error(502, body), None);
        }
        assert_eq!(decode_error(200, br#"{"error":"fine"}"#), None);
    }
}
