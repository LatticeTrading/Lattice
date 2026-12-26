//! The shelf on the web: a response per entry in a cache of the page's
//! `CacheStorage`, under an address of its own that is never asked of the
//! server. The browser replaces an entry whole, and has the store only on a
//! page served securely (or from this machine); elsewhere nothing is kept.

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Cache, Request, Response};

/// The cache's name.
const CACHE: &str = "lattice-shelf";
/// How many entries there may be; the oldest go first.
const ROOM: usize = 60;

pub(super) struct Place;

impl Place {
    pub(super) fn of_app() -> Option<Self> {
        Some(Self)
    }

    pub(super) async fn read<T: 'static>(
        &self,
        name: String,
        decode: impl FnOnce(&[u8]) -> Option<T> + 'static,
    ) -> Option<T> {
        decode(&entry(&name).await.ok()??)
    }

    pub(super) async fn write(&self, name: String, mut entry: Vec<u8>) -> Result<(), String> {
        let put = async {
            let response = Response::new_with_opt_u8_array(Some(&mut entry))?;
            JsFuture::from(open().await?.put_with_str(&address(&name), &response)).await
        };
        put.await.map(drop).map_err(|error| format!("{error:?}"))
    }

    /// Lets the oldest entries go until there is room.
    pub(super) async fn trim(&self) {
        // Without the store there is nothing to trim.
        let _ = trim().await;
    }
}

/// Where `name`'s entry is: below the page, where the server has nothing.
fn address(name: &str) -> String {
    format!("/{CACHE}/{name}")
}

async fn open() -> Result<Cache, JsValue> {
    let window = web_sys::window().ok_or(JsValue::UNDEFINED)?;
    JsFuture::from(window.caches()?.open(CACHE))
        .await?
        .dyn_into()
}

async fn entry(name: &str) -> Result<Option<Vec<u8>>, JsValue> {
    let found = JsFuture::from(open().await?.match_with_str(&address(name))).await?;
    if found.is_undefined() {
        return Ok(None);
    }
    let bytes = JsFuture::from(found.dyn_into::<Response>()?.array_buffer()?).await?;
    Ok(Some(js_sys::Uint8Array::new(&bytes).to_vec()))
}

async fn trim() -> Result<(), JsValue> {
    let cache = open().await?;
    // In the order they were put, an entry put again last.
    let entries = js_sys::Array::from(&JsFuture::from(cache.keys()).await?);
    let extra = (entries.length() as usize).saturating_sub(ROOM);
    for entry in entries.iter().take(extra) {
        JsFuture::from(cache.delete_with_request(&entry.dyn_into::<Request>()?)).await?;
    }
    Ok(())
}
