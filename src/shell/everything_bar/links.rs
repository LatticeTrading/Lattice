//! Links that lead to a shared layout: the Layout Manager's panel opens at
//! what they name ([`Manager::look_up`]) and waits, as for a code pasted in it.
//!
//! - On the desktop the system hands the app `lattice://layout/<id>`
//!   (`nsh.json`'s `schemes`), at launch or while it runs. The launch a link
//!   makes then goes to the app that runs, whose window asks to be in front.
//! - On the web the link is the page's own address: the site's Caddy sends
//!   `/l/<id>` on to `/?layout=<id>` (`Caddyfile`). Once the panel is left, the
//!   layout opened or not, the address goes back to what it was without it, so
//!   that a reload does not ask again.
//!
//! Anybody can make somebody press a link, so it does nothing else: only a
//! shared layout's id is read from it ([`layout_in`]), never a backup code, and
//! nothing opens without the press in the panel. Of several the last shows.

use nsh_core::{
    element::desktop::{current_window, on_reopen},
    platform::Os,
    prelude::*,
};
use url::{Url, form_urlencoded};

use super::{Face, Manager};
use crate::layout::shared::Asked;

/// The member of the page's query that names a shared layout.
const MEMBER: &str = "layout";

/// Has `manager` show what links lead to, those that came before the app
/// listened too. Called where the bar is made, inside its window.
pub(super) fn follow(manager: Manager) {
    let main = current_window();
    on_reopen(move || main.focus());
    // The address the page was at when it asked for the layout in the panel.
    let came_by = stored(None::<Url>);
    let lead = move |link: String| {
        let Ok(link) = Url::parse(&link) else { return };
        let id = layout_in(&link);
        if is_page(&link) {
            came_by.replace(id.is_some().then_some(link));
        }
        if let Some(id) = id {
            manager.look_up(id);
        }
    };
    spawn(async move {
        loop {
            lead(next_url_scheme_open().await);
        }
    });
    if os() != Os::Web {
        return;
    }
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

/// Whether `link` is the address of the page the app is, and no link of its
/// own scheme.
fn is_page(link: &Url) -> bool {
    matches!(link.scheme(), "http" | "https")
}

/// The shared layout `link` leads to, if it does.
fn layout_in(link: &Url) -> Option<String> {
    let asked = if is_page(link) {
        // Read as the site's, wherever the page is served.
        Asked::read(&format!("/?{}", link.query()?))
    } else {
        Asked::read(link.as_str())
    };
    match asked {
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
