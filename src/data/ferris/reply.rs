//! What the services Ferris proxies (DefiLlama, Ethos, the Fear & Greed
//! Index, Bitcoin's network) read their replies with.
//!
//! Each reply is read member by member from a [`Value`], so a figure of the
//! wrong type is no figure rather than a failed reply. Every reply also
//! says of itself where it is from (`sourceUrl`), when Ferris got it
//! (`fetchedAt`) and whether Ferris is serving its last good copy
//! (`stale`): [`Credit`] where a view shows all three, [`stale`] and
//! [`Site::source_url`] where it shows less.

use serde_json::Value;

/// The finite number `value` holds as `name`.
pub(super) fn number(value: &Value, name: &str) -> Option<f64> {
    value
        .get(name)?
        .as_f64()
        .filter(|number| number.is_finite())
}

/// The text `value` holds as `name`, when it says anything.
pub(super) fn string(value: &Value, name: &str) -> Option<String> {
    let text = value.get(name)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `text` as one part of a request's path or query: everything but letters,
/// digits and `-._~` percent-encoded (`trade[xyz]`, a userkey's colons).
pub(super) fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `reply` is Ferris's last good copy: its source did not answer.
pub(super) fn stale(reply: &Value) -> bool {
    reply.get("stale").and_then(Value::as_bool).unwrap_or(false)
}

/// The site a service's data is credited to, whose pages are the only
/// ones a press opens: what a press opens outside the app is never taken
/// from a reply unchecked.
pub(super) struct Site {
    /// What every page a press opens is, or is under at a `/`:
    /// `https://mempool.space` takes `https://mempool.space/mining` and not
    /// `https://mempool.space.evil.example`; `https://alternative.me/`
    /// takes only what is under it.
    pub within: &'static str,
    /// Where a view sends its reader when a reply names no page of its own.
    pub home: &'static str,
}

impl Site {
    /// `page` while it is a page of the site.
    pub(super) fn page<'a>(&self, page: &'a str) -> Option<&'a str> {
        let under = page.strip_prefix(self.within).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with('/') || self.within.ends_with('/')
        });
        (under && !page.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(page)
    }

    /// The page `reply` is credited to: its `sourceUrl` while that is a
    /// page of the site, else [`Self::home`].
    pub(super) fn source_url(&self, reply: &Value) -> String {
        reply
            .get("sourceUrl")
            .and_then(Value::as_str)
            .and_then(|page| self.page(page))
            .unwrap_or(self.home)
            .to_owned()
    }
}

/// What a reply says of itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Credit {
    /// When Ferris got it from its source, in Unix milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// Ferris is serving its last good copy: its source did not answer.
    pub stale: bool,
    /// The page of the source's site the reply is credited to.
    pub source_url: String,
}

impl Credit {
    /// What `reply`, from `site`, says of itself.
    pub(super) fn read(reply: &Value, site: &Site) -> Self {
        Self {
            fetched_at_ms: number(reply, "fetchedAt"),
            stale: stale(reply),
            source_url: site.source_url(reply),
        }
    }
}
