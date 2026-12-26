//! The shelf on the desktops: a file per entry in a directory of the app's
//! cache directory, read and written on the runtime's blocking threads.
//!
//! A file is written beside the one it replaces and takes its place whole,
//! so a crash, a full disk or a second instance of the app never leaves
//! half of one: a reader finds the old entry or the new one. Two instances
//! write the same names, and the last one's stay.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use nsh_core::prelude::*;

/// What the files may take together; the oldest go first.
const ROOM: u64 = 16 << 20;
/// The longest file read: none this long was written here.
const LONGEST: u64 = 8 << 20;
/// How old a file still being written must be to be what a crash left.
const ABANDONED: Duration = Duration::from_secs(60 * 60);

const ENTRY: &str = "entry";
const UNFINISHED: &str = "part";

/// The directory the files are in.
pub(super) struct Place(PathBuf);

impl Place {
    /// The running app's; `None` when it keeps no caches on disk.
    pub(super) fn of_app() -> Option<Self> {
        nsh_core::cache_dir().map(|dir| Self(dir.join("shelf")))
    }

    /// What `decode` makes of `name`'s entry, on another thread.
    pub(super) async fn read<T: Send + 'static>(
        &self,
        name: String,
        decode: impl FnOnce(&[u8]) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let file = self.0.join(name).with_extension(ENTRY);
        blocking(move || {
            let short = fs::metadata(&file).ok()?.len() <= LONGEST;
            decode(&short.then(|| fs::read(&file).ok()).flatten()?)
        })
        .await
        .ok()?
    }

    pub(super) async fn write(&self, name: String, entry: Vec<u8>) -> io::Result<()> {
        let dir = self.0.clone();
        blocking(move || put(&dir, &name, &entry))
            .await
            .map_err(io::Error::other)?
    }

    /// Lets the oldest entries go until the rest fit.
    pub(super) async fn trim(&self) {
        let dir = self.0.clone();
        // A panic there costs this trim alone.
        let _ = blocking(move || trim(&dir, ROOM, SystemTime::now())).await;
    }
}

fn put(dir: &Path, name: &str, entry: &[u8]) -> io::Result<()> {
    static WRITTEN: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    // A name no other write has, this instance's or another's.
    let nth = WRITTEN.fetch_add(1, Ordering::Relaxed);
    let part = dir.join(format!("{name}-{}-{nth}.{UNFINISHED}", process::id()));
    let put = fs::write(&part, entry)
        .and_then(|()| fs::rename(&part, dir.join(name).with_extension(ENTRY)));
    if put.is_err() {
        // What a full disk took of it.
        let _ = fs::remove_file(&part);
    }
    put
}

fn trim(dir: &Path, room: u64, now: SystemTime) {
    let Ok(files) = fs::read_dir(dir) else {
        return;
    };
    let mut entries = Vec::new();
    for file in files.flatten() {
        let (path, Ok(data)) = (file.path(), file.metadata()) else {
            continue;
        };
        let written = data.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        match path.extension().and_then(|kind| kind.to_str()) {
            Some(ENTRY) => entries.push((written, data.len(), path)),
            Some(UNFINISHED) if now.duration_since(written).is_ok_and(|age| age > ABANDONED) => {
                let _ = fs::remove_file(path);
            }
            _ => {}
        }
    }
    entries.sort();
    let mut taken: u64 = entries.iter().map(|(_, length, _)| length).sum();
    for (_, length, path) in entries {
        if taken <= room {
            break;
        }
        let _ = fs::remove_file(path);
        taken -= length;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of a test's own, gone with it.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("lattice-{}-{test}", process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        /// The names in it, in order.
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .map(|files| {
                    let names = files.flatten().map(|file| file.file_name());
                    names
                        .map(|name| name.to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn aged(path: &Path, age: Duration) {
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    #[test]
    fn a_write_replaces_the_entry_whole_and_leaves_nothing_else() {
        let dir = Dir::new("put");
        put(&dir.0, "a", b"a longer one").unwrap();
        put(&dir.0, "a", b"second").unwrap();
        assert_eq!(fs::read(dir.0.join("a.entry")).unwrap(), b"second");
        assert_eq!(dir.names(), ["a.entry"]);
    }

    #[test]
    fn a_write_that_cannot_finish_keeps_the_old_entry_and_cleans_up() {
        let dir = Dir::new("fails");
        put(&dir.0, "a", b"kept").unwrap();
        // Nothing can take the place of a directory that holds something.
        fs::create_dir_all(dir.0.join("b.entry/full")).unwrap();
        assert!(put(&dir.0, "b", b"new").is_err());
        assert_eq!(dir.names(), ["a.entry", "b.entry"]);
        // Nor is there a directory where a file is.
        assert!(put(&dir.0.join("a.entry"), "c", b"new").is_err());
        assert_eq!(fs::read(dir.0.join("a.entry")).unwrap(), b"kept");
    }

    #[test]
    fn the_oldest_entries_go_first_and_only_until_the_rest_fit() {
        let dir = Dir::new("trim");
        for (name, minutes) in [("new", 1), ("oldest", 30), ("old", 20)] {
            put(&dir.0, name, &[0; 10]).unwrap();
            aged(
                &dir.0.join(name).with_extension(ENTRY),
                Duration::from_secs(minutes * 60),
            );
        }
        trim(&dir.0, 30, SystemTime::now());
        assert_eq!(dir.names().len(), 3);
        trim(&dir.0, 29, SystemTime::now());
        assert_eq!(dir.names(), ["new.entry", "old.entry"]);
    }

    #[test]
    fn what_a_crash_left_goes_but_not_what_is_being_written_or_is_not_ours() {
        let dir = Dir::new("crash");
        fs::create_dir_all(&dir.0).unwrap();
        for name in ["a-1-0.part", "b-2-0.part", "notes.txt"] {
            fs::write(dir.0.join(name), b"half").unwrap();
        }
        aged(&dir.0.join("a-1-0.part"), 2 * ABANDONED);
        aged(&dir.0.join("notes.txt"), 2 * ABANDONED);
        trim(&dir.0, 0, SystemTime::now());
        assert_eq!(dir.names(), ["b-2-0.part", "notes.txt"]);
    }
}
