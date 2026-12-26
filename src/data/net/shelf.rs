//! What is kept between two runs of the app, so a launch can show what the
//! last one knew while it asks again.
//!
//! A [`Shelf`] keeps bytes under a key, each with the time they were true
//! at. What may be kept is its callers' to decide, and the rule is strict:
//! only what cannot be taken for the market as it is now (what an API
//! offers, which markets there are, candles that closed long ago). No
//! price, statistic, book, trade, account or order goes on it, and whoever
//! shows something from it says that it is not live.
//!
//! - Nothing here may be needed: a shelf that cannot be read, or whose
//!   entry is damaged, another's, from another version, from the future or
//!   older than [`KEPT_FOR`], has nothing, and says so in the log only.
//! - It is read when a key is asked for, off the engine thread, and within
//!   [`READ_WITHIN`]: a disk that does not answer costs no more than that.
//!   What is large and in no hurry is read after the app's first frame, one
//!   entry after another ([`Shelf::read_later`]): on a slow machine what the
//!   first frame shows would wait for it otherwise.
//! - It is written [`FIRST_WRITE`] after there is something to keep, then
//!   every [`WRITE_EVERY`] at most, and when the app quits. What to write is
//!   made then ([`Shelf::keep`] takes how), so a key kept ten times is
//!   written once.
//! - It is a cache: on the desktops files in the system's cache directory
//!   (`shelf/disk.rs`), apart from the app's storage and its keys, on the
//!   web the page's `CacheStorage` (`shelf/web.rs`). Either holds so much
//!   and lets the oldest go first, and either may be emptied by the system
//!   at any time.

#[cfg(not(target_arch = "wasm32"))]
#[path = "shelf/disk.rs"]
mod place;
#[cfg(target_arch = "wasm32")]
#[path = "shelf/web.rs"]
mod place;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::Duration,
};

use nsh_core::{element::desktop, prelude::*, time::unix_ms};
use tokio::sync::Mutex;

use self::place::Place;
use super::task::{TaskHandle, deadline};

/// How old an entry may be and still be shown.
const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a read may take before the key is taken to have no entry.
const READ_WITHIN: Duration = Duration::from_millis(250);
/// The same for a read in no hurry.
const READ_LATER_WITHIN: Duration = Duration::from_secs(2);
/// How long [`first_frame`] waits for one at most: a window that does not
/// show has none.
const FRAME_WITHIN: Duration = Duration::from_secs(2);
/// How long after the first thing to keep the shelf is written (the launch
/// is over by then), and how long at least between two writes.
const FIRST_WRITE: Duration = Duration::from_secs(30);
const WRITE_EVERY: Duration = Duration::from_secs(5 * 60);

/// What an entry begins with: what it is and the version of its form.
const MARK: &str = "lattice-shelf 1";

/// What is to be kept: when it was true (Unix ms) and its bytes.
pub struct Keep {
    pub at_ms: f64,
    pub bytes: Vec<u8>,
}

/// Makes what a key keeps, when the shelf is written; `None`: nothing after
/// all, and what was kept stays.
type Make = Box<dyn FnOnce() -> Option<Keep>>;

/// What the app keeps between two runs. Cloning is cheap and shares it. The
/// default keeps nothing.
#[derive(Clone, Default)]
pub struct Shelf(Option<Rc<Inner>>);

struct Inner {
    place: Place,
    /// What to write next, by key.
    pending: RefCell<BTreeMap<String, Make>>,
    /// The task that writes it when it is due.
    writer: RefCell<Option<TaskHandle>>,
    written: Cell<bool>,
    /// Held by the read in no hurry that is under way.
    reading: Mutex<()>,
}

impl Shelf {
    /// The app's shelf, or one that keeps nothing where the app has no
    /// place for it. What is still to write is written when the app quits,
    /// while the current owner lives.
    pub fn open() -> Self {
        let Some(place) = Place::of_app() else {
            return Self::default();
        };
        let shelf = Self(Some(Rc::new(Inner {
            place,
            pending: RefCell::default(),
            writer: RefCell::new(None),
            written: Cell::new(false),
            reading: Mutex::default(),
        })));
        let quitting = shelf.clone();
        desktop::on_app_quit(move || {
            let shelf = quitting.clone();
            async move { shelf.write().await }
        });
        shelf
    }

    /// What is kept under `key`, read by `decode` (off the engine thread
    /// where there are others) from when it was true (Unix ms) and its
    /// bytes. `None` for whatever is wrong with it.
    pub async fn read<T: Send + 'static>(
        &self,
        key: &str,
        decode: impl FnOnce(f64, &[u8]) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        self.read_within(READ_WITHIN, key, decode).await
    }

    /// [`Self::read`] for what is in no hurry: after the app's first frame,
    /// and one such read after another.
    pub async fn read_later<T: Send + 'static>(
        &self,
        key: &str,
        decode: impl FnOnce(f64, &[u8]) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let inner = self.0.as_ref()?;
        first_frame().await;
        let _turn = inner.reading.lock().await;
        self.read_within(READ_LATER_WITHIN, key, decode).await
    }

    async fn read_within<T: Send + 'static>(
        &self,
        limit: Duration,
        key: &str,
        decode: impl FnOnce(f64, &[u8]) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let inner = self.0.as_ref()?;
        let (asked, now) = (key.to_owned(), unix_ms());
        let read = inner.place.read(name(key), move |entry| {
            let (at_ms, bytes) = unwrapped(&asked, entry, now)?;
            decode(at_ms, bytes)
        });
        deadline(limit, read).await.flatten()
    }

    /// Keeps under `key` what `make` makes when the shelf is next written.
    /// Asked again before then, the last one counts.
    pub fn keep(&self, key: String, make: impl FnOnce() -> Option<Keep> + 'static) {
        let Some(inner) = &self.0 else {
            return;
        };
        inner.pending.borrow_mut().insert(key, Box::new(make));
        if inner.writer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(inner);
        let writer = TaskHandle::spawn(async move {
            loop {
                let Some(first) = weak.upgrade().map(|inner| !inner.written.get()) else {
                    return;
                };
                timer(if first { FIRST_WRITE } else { WRITE_EVERY }).await;
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let shelf = Self(Some(inner.clone()));
                shelf.write().await;
                if inner.pending.borrow().is_empty() {
                    // Its own handle, which is fine to drop from here.
                    let ended = inner.writer.borrow_mut().take();
                    drop(ended);
                    return;
                }
            }
        });
        *inner.writer.borrow_mut() = Some(writer);
    }

    /// Writes what is to be kept. A key that cannot be written keeps what it
    /// had.
    async fn write(&self) {
        let Some(inner) = &self.0 else {
            return;
        };
        inner.written.set(true);
        let mut wrote = false;
        // One at a time, between which the engine has its turns: what is not
        // written yet when the app quits meanwhile is still there to write.
        loop {
            let next = inner.pending.borrow_mut().pop_first();
            let Some((key, make)) = next else {
                break;
            };
            let Some(keep) = make() else {
                continue;
            };
            match inner.place.write(name(&key), wrapped(&key, &keep)).await {
                Ok(()) => wrote = true,
                Err(error) => log::debug!("Shelf: `{key}` is not kept: {error}"),
            }
        }
        if wrote {
            inner.place.trim().await;
        }
    }
}

/// Waits until the app has drawn what it had to draw when this was called:
/// at a launch, its first frame.
pub(super) async fn first_frame() {
    let drawn = async {
        // The first ends before the frame it is of is drawn.
        next_frame().await;
        next_frame().await;
    };
    deadline(FRAME_WITHIN, drawn).await;
}

/// The name `key`'s entry goes by in the place it is kept.
fn name(key: &str) -> String {
    format!("{:016x}", digest(key.as_bytes()))
}

/// FNV-1a: the same in every version and on every machine, which names and
/// checks an entry (against damage, not against anyone).
fn digest(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// An entry: a line of what it is, when it was true, how long it is, its
/// digest and its key, then the bytes.
fn wrapped(key: &str, keep: &Keep) -> Vec<u8> {
    let bytes = &keep.bytes;
    let head = format!(
        "{MARK} {} {} {:016x} {key}\n",
        keep.at_ms,
        bytes.len(),
        digest(bytes)
    );
    let mut entry = Vec::with_capacity(head.len() + bytes.len());
    entry.extend_from_slice(head.as_bytes());
    entry.extend_from_slice(bytes);
    entry
}

/// When `key`'s `entry` was true and its bytes, at `now` (Unix ms); `None`
/// for one that is damaged, another key's, of another version, from the
/// future (the clock was set back) or too old.
fn unwrapped<'a>(key: &str, entry: &'a [u8], now: f64) -> Option<(f64, &'a [u8])> {
    let end = entry.iter().position(|byte| *byte == b'\n')?;
    let (head, bytes) = entry.split_at_checked(end)?;
    let bytes = bytes.get(1..)?;
    let head = std::str::from_utf8(head).ok()?;
    let mut said = head.strip_prefix(MARK)?.strip_prefix(' ')?.splitn(4, ' ');
    let at_ms: f64 = said.next()?.parse().ok()?;
    let length: usize = said.next()?.parse().ok()?;
    let sum = u64::from_str_radix(said.next()?, 16).ok()?;
    let whole = said.next()? == key && length == bytes.len() && sum == digest(bytes);
    let timely = (0.0..=KEPT_FOR.as_secs_f64() * 1_000.0).contains(&(now - at_ms));
    (whole && timely).then_some((at_ms, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_798_000_000_000.0;

    fn entry(key: &str, at_ms: f64, bytes: &[u8]) -> Vec<u8> {
        let bytes = bytes.to_vec();
        wrapped(key, &Keep { at_ms, bytes })
    }

    #[test]
    fn an_entry_reads_back_as_it_was_kept() {
        // A key and bytes with everything a line could trip over.
        let key = r#"fetchMarkets {"a": "b c"}"#;
        let bytes = b"\n1 2\0\xff\n";
        let kept = entry(key, NOW - 5.5, bytes);
        assert_eq!(unwrapped(key, &kept, NOW), Some((NOW - 5.5, &bytes[..])));
        let empty = entry(key, NOW, b"");
        assert_eq!(unwrapped(key, &empty, NOW), Some((NOW, &b""[..])));
    }

    #[test]
    fn a_damaged_or_foreign_entry_is_none() {
        let kept = entry("key", NOW, b"some bytes");
        // Cut off anywhere, as a crash while writing leaves it.
        for end in 0..kept.len() {
            assert_eq!(unwrapped("key", &kept[..end], NOW), None, "{end}");
        }
        // Any one bit of the bytes turned, or more of them than there were.
        let start = kept.len() - "some bytes".len();
        for at in start..kept.len() {
            let mut damaged = kept.clone();
            damaged[at] ^= 1;
            assert_eq!(unwrapped("key", &damaged, NOW), None, "{at}");
        }
        assert_eq!(unwrapped("key", &[&kept[..], b"x"].concat(), NOW), None);
        // Another key whose name is the same, and another version's form.
        assert_eq!(unwrapped("other", &kept, NOW), None);
        let newer = String::from_utf8(kept)
            .unwrap()
            .replacen("shelf 1", "shelf 2", 1);
        assert_eq!(unwrapped("key", newer.as_bytes(), NOW), None);
        assert_eq!(unwrapped("key", b"{\"json\": true}\n", NOW), None);
        assert_eq!(unwrapped("key", &[0xff; 64], NOW), None);
    }

    #[test]
    fn an_entry_too_old_or_from_the_future_is_none() {
        let month = KEPT_FOR.as_secs_f64() * 1_000.0;
        let kept = |at| unwrapped("key", &entry("key", at, b"x"), NOW).is_some();
        assert!(kept(NOW - month));
        assert!(!kept(NOW - month - 1.0));
        assert!(!kept(NOW + 1.0));
        assert!(!kept(f64::NAN));
    }
}
