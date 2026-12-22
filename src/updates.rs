//! The app's own updates: whether a newer version is out, and taking it.
//!
//! - On the desktop ([`desktop`]) a check asks the newest GitHub Release's
//!   `latest.json`, signed with the update key (`nsh.json`'s `"updater"`),
//!   and NSH's updater downloads the release, replaces the installed app
//!   and starts it again. A version found is offered in the app's prompt
//!   (`crate::shell::update_prompt`): Ignore, Restart later, Install now.
//!   A check of the app's (at launch, then as often as Settings says)
//!   offers it once a run, and not once ignored; one the user asks for
//!   always does. With [`Updates::on_quit`] (the default) it also downloads
//!   by itself and installs as the app quits, unless it is ignored;
//!   without, nothing downloads before a press.
//! - On the web ([`web`]) there is nothing to install: the server already
//!   has the newest version, and a page left open runs the one it was
//!   loaded with until it is refreshed. A check says whether they differ.
//!   No prompt: the Everything Bar's button and Settings offer the refresh.
//!
//! The app never restarts or refreshes without a press.
//!
//! Only what `nsh package` made updates: `cargo run` and `nsh run` carry no
//! update configuration. An app the user cannot write to (a `.deb`, an
//! `.rpm`, the PKGBUILD's) is told of a version and opens its page.

#![cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "a page downloads and installs nothing")
)]

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_core::{
    element::Owner,
    platform::{HttpCache, HttpRequest},
    prelude::*,
    time::{Instant, now},
};

use crate::storage::{self, StoredUpdates};

#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(any(target_arch = "wasm32", test))]
mod page;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
use desktop as backend;
#[cfg(target_arch = "wasm32")]
use web as backend;

/// Whether the app is a web page, which a refresh updates.
pub(crate) const IN_PAGE: bool = cfg!(target_arch = "wasm32");

/// How often the schedule looks whether a check is due.
const TICK: Duration = Duration::from_secs(60);
/// How long a download's speed is measured over.
const RATE_WINDOW: Duration = Duration::from_millis(500);
/// The most a manifest, its signature or the web's page may be.
const SMALL_FILE: usize = 1 << 20;

/// Who asked for a check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The app, at launch or on the schedule.
    #[default]
    App,
    /// The user, in Settings.
    User,
}

/// How far an update is.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Step {
    /// Nothing checked yet, or what was found was ignored.
    #[default]
    Idle,
    Checking,
    /// The app is the newest version.
    Newest,
    /// The app does not update (a development build).
    Unavailable,
    /// A check, a download or an install failed: why.
    Failed(String),
    /// [`State::release`] is offered, and not downloading.
    Found,
    Downloading {
        received: u64,
        total: Option<u64>,
        /// Bytes a second; 0 until it is measured.
        rate: u64,
    },
    /// It takes a restart, or on the web a refresh. On the desktop it is
    /// downloaded and unpacked, and installs as the app quits.
    Ready,
    /// Being installed; the app starts again once it is.
    Installing,
}

/// A newer version a check found.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Release {
    /// The version that runs.
    pub current: String,
    /// Empty on the web, whose page does not say it.
    pub version: String,
    /// What changed, as Markdown.
    pub notes: Option<String>,
    /// The app installs it itself; else its page opens.
    pub installable: bool,
    /// The user ignored it before: only their own check finds it then, and
    /// it does not install by itself.
    pub ignored: bool,
}

/// What follows a download.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Then {
    /// It installs as the app quits.
    #[default]
    OnQuit,
    /// The app restarts in it.
    Relaunch,
}

/// An update, as the views show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct State {
    pub step: Step,
    /// The version found, while there is one.
    pub release: Option<Release>,
    /// The prompt shows over the app.
    pub prompt: bool,
    pub then: Then,
    /// Where the download's speed was last measured from.
    mark: Option<(Instant, u64)>,
}

impl State {
    /// The version found; empty while there is none, and on the web.
    pub(crate) fn version(&self) -> &str {
        self.release
            .as_ref()
            .map_or("", |release| release.version.as_str())
    }

    /// A check found `release`: the prompt offers it, but to a check of the
    /// app's only once a run.
    fn found(&mut self, release: Release, origin: Origin) {
        let told = self
            .release
            .as_ref()
            .is_some_and(|known| known.version == release.version);
        self.release = Some(release);
        self.step = Step::Found;
        self.prompt |= origin == Origin::User || !told;
    }

    /// A check ended at `step` with no version to offer: one an earlier
    /// check found is still offered.
    fn unfound(&mut self, step: Step) {
        self.step = if self.release.is_some() && step != Step::Newest {
            Step::Found
        } else {
            self.release = None;
            step
        };
    }

    /// The version found is one the app may install without a press.
    fn installs_itself(&self) -> bool {
        self.step == Step::Found
            && self
                .release
                .as_ref()
                .is_some_and(|release| release.installable && !release.ignored)
    }

    /// How far the download is `at` this time; its speed is measured over
    /// [`RATE_WINDOW`], and smoothed.
    fn progress(&mut self, received: u64, total: Option<u64>, at: Instant) {
        let before = match self.step {
            Step::Downloading { rate, .. } => rate,
            _ => 0,
        };
        let rate = match self.mark {
            Some((since, from)) if at.duration_since(since) >= RATE_WINDOW => {
                self.mark = Some((at, received));
                let fresh =
                    received.saturating_sub(from) as f64 / at.duration_since(since).as_secs_f64();
                if before == 0 {
                    fresh as u64
                } else {
                    (before as f64 * 0.7 + fresh * 0.3) as u64
                }
            }
            Some(_) => before,
            None => {
                self.mark = Some((at, received));
                0
            }
        };
        self.step = Step::Downloading {
            received,
            total,
            rate,
        };
    }

    /// Closes the prompt. An `Install now` that is still on its way becomes
    /// an install on quit: the user went back to trading, and the app does
    /// not restart under them.
    fn close(&mut self) {
        self.prompt = false;
        if self.step != Step::Installing {
            self.then = Then::OnQuit;
        }
    }
}

/// How often the app checks by itself: at launch, then every so many hours;
/// or never.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Interval {
    Off,
    #[default]
    Hourly,
    SixHours,
    TwelveHours,
    Daily,
}

impl Interval {
    pub(crate) const ALL: [Self; 5] = [
        Self::Off,
        Self::Hourly,
        Self::SixHours,
        Self::TwelveHours,
        Self::Daily,
    ];

    /// What Settings saves; 0: never.
    const fn hours(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Hourly => 1,
            Self::SixHours => 6,
            Self::TwelveHours => 12,
            Self::Daily => 24,
        }
    }

    fn from_hours(hours: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|interval| interval.hours() == hours)
    }

    /// The time between two checks; none where the app does not check.
    fn every(self) -> Option<Duration> {
        (self != Self::Off).then(|| Duration::from_secs(u64::from(self.hours()) * 3600))
    }
}

/// The app's updates, made by the shell. `Copy`: a handle of signals.
#[derive(Clone, Copy)]
pub(crate) struct Updates {
    /// The shell's owner: a download outlives the panel whose press began
    /// it.
    owner: Owner,
    pub state: Signal<State>,
    /// How often the app checks by itself.
    pub interval: Signal<Interval>,
    /// A version found downloads by itself and installs as the app quits.
    pub on_quit: Signal<bool>,
    /// When the last check began.
    checked: Signal<Option<Instant>>,
    /// What the backend works with, which no view shows.
    work: Signal<backend::Work>,
}

impl Updates {
    /// Makes the updates under the current owner (the shell), with the
    /// saved choices, and provides them to everything made under it from
    /// now on. Nothing is checked before [`Self::start`].
    pub(crate) fn provide() -> Self {
        let saved = storage::load_settings().updates;
        let updates = Self {
            owner: Owner::current(),
            state: signal(State::default()),
            interval: signal(
                saved
                    .every_hours
                    .and_then(Interval::from_hours)
                    .unwrap_or_default(),
            ),
            on_quit: signal(saved.on_quit.unwrap_or(true)),
            checked: signal(None),
            work: signal(backend::Work::default()),
        };
        provide_context(updates);
        updates
    }

    /// The updates the shell provided, or `None` outside the shell (a
    /// component rendered on its own, as some tests do).
    pub(crate) fn try_get() -> Option<Self> {
        use_context::<Self>()
    }

    /// Starts the updates, once: a check at launch unless the user turned
    /// checks off, and the schedule.
    pub(crate) fn start(self) {
        backend::start(self);
        if self.interval.get_untracked() != Interval::Off {
            self.check(Origin::App);
        }
        self.run(async move {
            loop {
                timer(TICK).await;
                let checked = self.checked.get_untracked();
                let due = self.interval.get_untracked().every().is_some_and(|every| {
                    checked.is_none_or(|checked| now().duration_since(checked) >= every)
                });
                if due {
                    self.check(Origin::App);
                }
            }
        });
    }

    // ----- what the user can do -----------------------------------------

    /// Checks for a newer version. An update on its way stands, and so does
    /// the prompt while it is open.
    pub(crate) fn check(self, origin: Origin) {
        let stands = self.state.with_untracked(|state| {
            state.prompt
                || matches!(
                    state.step,
                    Step::Checking | Step::Downloading { .. } | Step::Ready | Step::Installing
                )
        });
        if stands {
            return;
        }
        self.checked.set(Some(now()));
        self.settle(Step::Checking);
        backend::check(self, origin);
    }

    /// Opens the prompt for the version found.
    pub(crate) fn show(self) {
        self.state
            .update(|state| state.prompt = state.release.is_some());
    }

    /// Closes the prompt and answers nothing: the Everything Bar and
    /// Settings still offer the version.
    pub(crate) fn close(self) {
        self.state.update(State::close);
    }

    /// Has the update install as the app quits, downloading it first.
    pub(crate) fn later(self) {
        self.close();
        self.download();
    }

    /// Restarts the app in the update, or refreshes the page: at once where
    /// it is ready, else once it is downloaded.
    pub(crate) fn install_now(self) {
        if self.state.with_untracked(|state| state.step == Step::Ready) {
            backend::apply(self);
        } else {
            self.state.update(|state| state.then = Then::Relaunch);
            self.download();
        }
    }

    /// Ignores the version offered: checks of the app's no longer offer it,
    /// and what is here of it does not install.
    pub(crate) fn ignore(self) {
        let version = self
            .state
            .with_untracked(|state| Some(state.release.as_ref()?.version.clone()));
        save(|updates| updates.ignored = version);
        backend::drop_update(self);
        self.state.set(State::default());
    }

    /// Downloads the update found, again after it failed, or opens its
    /// page, where the app does not install it itself.
    pub(crate) fn download(self) {
        let offered = self.state.with_untracked(|state| {
            state.release.is_some() && matches!(state.step, Step::Found | Step::Failed(_))
        });
        if offered {
            backend::download(self);
        }
    }

    /// Keeps how often the app checks; a check that is now due starts at
    /// the schedule's next look.
    pub(crate) fn choose_interval(self, interval: Interval) {
        self.interval.set(interval);
        save(|updates| updates.every_hours = Some(interval.hours()));
    }

    /// Keeps whether a version found installs as the app quits; turned on,
    /// that goes for one already offered.
    pub(crate) fn choose_on_quit(self, on_quit: bool) {
        self.on_quit.set(on_quit);
        save(|updates| updates.on_quit = Some(on_quit));
        self.download_by_itself();
    }

    // ----- what the backend answers --------------------------------------

    fn download_by_itself(self) {
        if self.on_quit.get_untracked() && self.state.with_untracked(State::installs_itself) {
            self.download();
        }
    }

    fn settle(self, step: Step) {
        self.state.update(|state| state.step = step);
    }

    fn unfound(self, step: Step) {
        self.state.update(|state| state.unfound(step));
    }

    fn check_failed(self, error: String) {
        log::warn!("Lattice: the check for updates failed: {error}");
        self.unfound(Step::Failed(error));
    }

    fn run(self, task: impl Future<Output = ()> + 'static) -> Spawned<()> {
        self.owner.run(|| spawn(task))
    }
}

/// A cell the backend keeps what it works with in. There is one, made with
/// the updates: their signal of it never changes.
struct Kept<T>(Rc<RefCell<T>>);

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Default> Default for Kept<T> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

impl<T> PartialEq for Kept<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Changes what is saved of the user's choices.
fn save(change: impl FnOnce(&mut StoredUpdates)) {
    let mut settings = storage::load_settings();
    change(&mut settings.updates);
    if let Err(error) = storage::save_settings(&settings) {
        log::warn!("Lattice: unable to save settings: {error}");
    }
}

/// A small file, whole and fresh.
async fn small_file(url: String) -> Result<Vec<u8>, String> {
    let response = fetch(HttpRequest::get(url.as_str()).cache(HttpCache::NoStore))
        .await
        .map_err(|error| format!("{url}: {error}"))?;
    if !response.ok() {
        return Err(format!("{url}: HTTP {}", response.status()));
    }
    if response.body.len() > SMALL_FILE {
        return Err(format!("{url}: over 1 MiB"));
    }
    Ok(response.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release {
            version: version.to_owned(),
            installable: true,
            ..Release::default()
        }
    }

    #[test]
    fn a_version_is_offered_once_a_run_and_whenever_the_user_asks() {
        let mut state = State::default();
        state.found(release("1.1.0"), Origin::App);
        assert!(state.prompt);
        state.close();
        state.found(release("1.1.0"), Origin::App);
        assert!(!state.prompt, "closed, and the same version again");
        assert_eq!(state.step, Step::Found, "Settings still opens it");
        state.found(release("1.1.0"), Origin::User);
        assert!(state.prompt);
        state.close();
        state.found(release("1.2.0"), Origin::App);
        assert!(state.prompt, "a newer one");
    }

    #[test]
    fn a_version_installs_itself_unless_ignored_or_not_the_apps_to_install() {
        let found = |release| {
            let mut state = State::default();
            state.found(release, Origin::User);
            state.installs_itself()
        };
        assert!(found(release("1.1.0")));
        assert!(!found(Release {
            ignored: true,
            ..release("1.1.0")
        }));
        assert!(!found(Release {
            installable: false,
            ..release("1.1.0")
        }));
    }

    #[test]
    fn a_check_that_fails_keeps_what_an_earlier_one_found() {
        let failed = || Step::Failed("offline".to_owned());
        let mut state = State::default();
        state.unfound(failed());
        assert_eq!(state.step, failed());
        state.found(release("1.1.0"), Origin::App);
        state.unfound(failed());
        assert_eq!(state.step, Step::Found);
        // The release was taken back.
        state.unfound(Step::Newest);
        assert_eq!((state.step, state.release), (Step::Newest, None));
    }

    #[test]
    fn closing_the_prompt_takes_the_restart_back_but_not_the_install() {
        let mut state = State::default();
        state.found(release("1.1.0"), Origin::User);
        state.then = Then::Relaunch;
        state.progress(1, Some(2), now());
        state.close();
        assert_eq!(state.then, Then::OnQuit);
        assert!(matches!(state.step, Step::Downloading { .. }));
    }

    #[test]
    fn a_downloads_speed_is_measured_over_a_while() {
        let start = now();
        let mut state = State::default();
        let mut rate = |received, after| {
            state.progress(received, None, start + Duration::from_millis(after));
            match state.step {
                Step::Downloading { rate, .. } => rate,
                _ => unreachable!(),
            }
        };
        assert_eq!(rate(0, 0), 0);
        assert_eq!(rate(500, 100), 0, "too soon to tell");
        assert_eq!(rate(1_000, 1_000), 1_000);
        assert_eq!(rate(1_100, 1_100), 1_000, "it stands between two looks");
        assert_eq!(rate(3_000, 2_000), 1_300, "smoothed");
    }

    #[test]
    fn an_interval_is_saved_by_its_hours() {
        for interval in Interval::ALL {
            assert_eq!(Interval::from_hours(interval.hours()), Some(interval));
        }
        assert_eq!(Interval::from_hours(5), None);
        assert_eq!(Interval::Off.every(), None);
        assert_eq!(Interval::Daily.every(), Some(Duration::from_secs(86_400)));
    }
}
