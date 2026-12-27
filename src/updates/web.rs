//! The web's updates: the page the server has now against the one that
//! runs, and a refresh between them.

use super::{Origin, Release, Step, Updates, page, small_file};

/// Nothing is kept between a check and the refresh.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Work;

pub(super) fn start(_updates: Updates) {}

pub(super) fn check(updates: Updates, _origin: Origin) {
    let Some((address, running)) = running() else {
        return updates.unfound(Step::Unavailable);
    };
    updates.run(async move {
        let served = small_file(address).await.and_then(|html| {
            page::build_of(&String::from_utf8_lossy(&html))
                .ok_or_else(|| "the server did not answer with Lattice's page".to_owned())
        });
        match served {
            Ok(served) if served == running => updates.unfound(Step::Newest),
            Ok(_) => updates.state.update(|state| {
                state.release = Some(Release::default());
                state.step = Step::Ready;
            }),
            Err(error) => updates.check_failed(error),
        }
    });
}

/// The page's address, and the build it runs; `None` for a page that does
/// not say it.
fn running() -> Option<(String, serde_json::Value)> {
    let window = web_sys::window()?;
    let address = window.location().href().ok()?;
    let address = address.split(['?', '#']).next()?.to_owned();
    let script = window.document()?.get_element_by_id(page::SCRIPT)?;
    Some((address, page::build(&script.text_content()?)?))
}

/// The page has nothing to download: the refresh does.
pub(super) fn download(_updates: Updates) {}

pub(super) fn drop_update(_updates: Updates) {}

/// Refreshes the page. The workspace, the settings and what the wallet
/// allowed are in the browser's storage, and are there again.
pub(super) fn apply(updates: Updates) {
    updates.settle(Step::Installing);
    let reloaded = web_sys::window().map(|window| window.location().reload());
    if !matches!(reloaded, Some(Ok(()))) {
        updates.settle(Step::Failed(
            "the browser did not refresh the page".to_owned(),
        ));
    }
}
