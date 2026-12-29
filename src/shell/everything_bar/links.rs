//! Links that lead to a shared layout: the Layout Manager's panel opens at
//! what they name ([`Manager::look_up`]) and waits, as for a code pasted in it.
//!
//! The link is the page's own address: the site's Caddy sends `/l/<id>` on to
//! `/?layout=<id>` (`Caddyfile`). Once the panel is left, the layout opened or
//! not, the address goes back to what it was without it, so that a reload does
//! not ask again. Only the web has an address: on the desktop a link is pasted in
//! the Layout Manager.
//!
//! Anybody can make somebody press a link, so it does nothing else: only a
//! shared layout's id is read from it ([`layout_in`]), never a backup code, and
//! nothing opens without the press in the panel.

use nsh_core::{platform::Os, prelude::*};
use url::{Url, form_urlencoded};

use super::{Face, Manager};
use crate::layout::shared::Asked;

/// The member of the page's query that names a shared layout.
const MEMBER: &str = "layout";

/// Has `manager` show the layout the page's address names, now and as it
/// changes. Does nothing off the web.
pub(super) fn follow(manager: Manager) {
    if os() != Os::Web {
        return;
    }
    // The address the page was at when it asked for the layout in the panel.
    let came_by = stored(None::<Url>);
    let lead = move |address: String| {
        let Ok(address) = Url::parse(&address) else {
            return;
        };
        let id = layout_in(&address);
        came_by.replace(id.is_some().then_some(address));
        if let Some(id) = id {
            manager.look_up(id);
        }
    };
    // Forward to an entry of the panel, which is closed: NSH tells of it as of a
    // link that opens the app, not as of a change.
    spawn(async move {
        loop {
            lead(next_url_scheme_open().await);
        }
    });
    spawn(async move {
        if let Some(address) = app_url().await {
            lead(address);
        }
        loop {
            lead(next_app_url_change().await.url);
        }
    });
    effect(move || {
        if manager.open.get() && manager.face.get() == Face::Found {
            return;
        }
        if let Some(address) = came_by.replace(None)
            && let Err(error) = set_app_url(without_layout(address))
        {
            log::warn!("Lattice: the page's address keeps the layout it named: {error}");
        }
    });
}

/// The shared layout `address` names, if it does; read as the site's, wherever
/// the page is served.
fn layout_in(address: &Url) -> Option<String> {
    match Asked::read(&format!("/?{}", address.query()?)) {
        Ok(Asked::Layout(id)) => Some(id),
        Ok(Asked::Backup(_)) | Err(_) => None,
    }
}

/// `address` without the layout it names; what else it says stays as written.
fn without_layout(mut address: Url) -> String {
    let kept = address.query().map(|query| {
        query
            .split('&')
            .filter(|member| {
                form_urlencoded::parse(member.as_bytes()).all(|(name, _)| name != MEMBER)
            })
            .collect::<Vec<_>>()
            .join("&")
    });
    address.set_query(kept.as_deref().filter(|query| !query.is_empty()));
    address.into()
}

#[cfg(test)]
mod tests;
