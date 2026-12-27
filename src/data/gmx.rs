//! GMX's own API, asked by the app itself.
//!
//! As with the other exchanges that report accounts
//! ([`super::hyperliquid`]), what one address holds on GMX is asked of GMX
//! from the user's machine, so the requests count against the user's own
//! rate limit there. Everything read is public: an address is all it takes,
//! and no key or signature is held or sent.
//!
//! - One API a chain, each a host of its own: Arbitrum's is asked
//!   ([`PRODUCTION_HTTP`]), where nearly all of GMX trades. Replies are the
//!   JSON itself, and a refusal is `{ "message": … }`.
//! - GMX publishes no rate limit. Every request spends one from a
//!   [`RateBudget`] of [`REQUESTS_PER_MINUTE`] first and waits while the
//!   minute is spent; a `429` all the same spends what is left.
//! - Requests are shared and polled through one [`Queries`] hub, which
//!   reports to the status board as `gmx.queries`.
//! - Amounts are whole numbers as text: US dollars times 10^30
//!   ([`usd`]), a token's in its smallest unit. What a number is in is said
//!   where it is read.
//! - A market is an index token against a pool ([`markets`]): two pools may
//!   hold one token, so an instrument is called what GMX calls the market,
//!   its pool with it (`ETH/USD [WETH-USDC]`), in positions ([`positions`])
//!   and orders ([`orders`]) alike.
//! - [`accounts`] gives them to the app in the portfolio's shapes
//!   ([`AccountSource`](super::portfolio::AccountSource)), which is all the
//!   widgets know of GMX.
//! - What is not reported: token balances (they are the wallet's, not
//!   GMX's), the shares of its pools, its fees, its trades and a history.

mod accounts;
mod markets;
mod orders;
mod positions;

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::net::{
    ApiError, Figure, HttpClient, HttpOptions, Pace, Queries, RateBudget, SourceDetails,
    StatusBoard,
};

/// The production API of GMX on Arbitrum.
pub const PRODUCTION_HTTP: &str = "https://arbitrum.gmxapi.io";
/// The requests the app makes a minute at most. GMX publishes no limit:
/// this is what an account asked about every minute needs with room for
/// many more.
pub const REQUESTS_PER_MINUTE: u32 = 60;

/// Where GMX is, how long to wait for it and how much to ask of it.
#[derive(Clone, Debug)]
pub struct GmxConfig {
    /// The HTTP origin.
    pub http_base: String,
    /// The deadline for one request (headers and body).
    pub request_timeout: Duration,
    /// The requests the app makes a minute at most.
    pub requests_per_minute: u32,
}

impl GmxConfig {
    pub fn production() -> Self {
        Self {
            http_base: PRODUCTION_HTTP.to_owned(),
            request_timeout: Duration::from_secs(15),
            requests_per_minute: REQUESTS_PER_MINUTE,
        }
    }

    /// Production, unless the build set `LATTICE_GMX_HTTP` (GMX's second
    /// host, `https://arbitrum.gmxapi.ai`, or a local stand-in). Read at
    /// compile time, so it works in the web build too.
    pub fn from_build_env() -> Self {
        let mut config = Self::production();
        if let Some(http) = option_env!("LATTICE_GMX_HTTP") {
            http.clone_into(&mut config.http_base);
        }
        config
    }
}

impl Default for GmxConfig {
    fn default() -> Self {
        Self::from_build_env()
    }
}

/// The GMX client. Cloning is cheap: every clone shares one HTTP client,
/// one budget and one query hub.
#[derive(Clone)]
pub struct Gmx {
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
                    "GMX's request limit for this connection was reached; \
                     requests resume within a minute",
                ))
            }
            reply => reply,
        }
    }
}

impl Gmx {
    /// A client for `config` that reports to `status` as `gmx.queries`.
    /// Nothing is asked until something watches an account.
    pub fn new(config: &GmxConfig, status: StatusBoard) -> Result<Self, ApiError> {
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
            queries: Queries::new(status, "gmx.queries", "GMX requests"),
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

/// Reads GMX's error replies: `{ "message": "Invalid address: nope" }`.
fn decode_error(status: u16, body: &[u8]) -> Option<(String, String)> {
    if status < 400 {
        return None;
    }
    let reply: Value = serde_json::from_slice(body).ok()?;
    let message = reply.get("message")?.as_str()?.trim();
    (!message.is_empty()).then(|| (format!("HTTP_{status}"), message.to_owned()))
}

/// US dollars, which GMX writes times 10^30.
fn usd(figure: Figure) -> f64 {
    figure.0 / 1e30
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_reads_as_its_message() {
        assert_eq!(
            decode_error(400, br#"{"message":"Invalid address: nope"}"#),
            Some(("HTTP_400".to_owned(), "Invalid address: nope".to_owned()))
        );
        for body in [&b""[..], b"[]", b"<html>Bad gateway</html>", b"{}"] {
            assert_eq!(decode_error(502, body), None);
        }
        assert_eq!(decode_error(200, br#"{"message":"fine"}"#), None);
    }
}
