//! The desktop's updates, by NSH's updater: it downloads the release's
//! archive, replaces the installed app and starts it again. Its prompt is
//! the app's: [`present`] takes the update in place of NSH's window.

use std::{fs, path::Path};

use nsh_core::{
    prelude::*,
    runtime::{UpdatePrompt, UpdatePromptOptions, prompt_for_update, set_update_presenter},
    time::now,
};

use super::{Kept, Origin, Release, Step, Then, Updates, small_file};
use crate::storage;

/// What NSH names the directory a process unpacks an update into, beside
/// the app's, before the process' id and a dot (`nsh_updater::install`).
const STAGED: &str = ".nsh-updater-staged-";

pub(super) type Work = Kept<Found>;

#[derive(Default)]
pub(super) struct Found {
    /// The update NSH found, to download and install.
    update: Option<UpdatePrompt>,
    /// Who asked for the check NSH is making.
    origin: Origin,
    /// The download, then the unpacking, on their way: Ignore ends them.
    download: Option<Spawned<()>>,
}

pub(super) fn start(updates: Updates) {
    set_update_presenter(move |found| {
        present(updates, found);
        true
    });
}

/// Takes the update NSH found: the app's prompt offers it.
fn present(updates: Updates, found: &UpdatePrompt) {
    let release = Release {
        current: found.current_version.clone(),
        version: found.version.clone(),
        notes: found.notes.clone(),
        installable: found.can_install,
        ignored: is_ignored(&found.version),
    };
    let work = updates.work.get_untracked().0;
    let origin = {
        let mut work = work.borrow_mut();
        work.update = Some(found.clone());
        work.origin
    };
    updates.state.update(|state| state.found(release, origin));
    updates.download_by_itself();
}

pub(super) fn check(updates: Updates, origin: Origin) {
    updates.run(async move {
        match look().await {
            Ok(Newest::Unconfigured) => updates.unfound(Step::Unavailable),
            Ok(Newest::Running) => updates.unfound(Step::Newest),
            Ok(Newest::Version(version)) if origin == Origin::App && is_ignored(&version) => {
                updates.unfound(Step::Idle);
            }
            Ok(Newest::Version(_)) => {
                updates.work.get_untracked().0.borrow_mut().origin = origin;
                // NSH finds it again, and hands it to `present`. Quiet:
                // what goes wrong is said here, not in an alert.
                prompt_for_update(UpdatePromptOptions::default().quiet(true)).await;
                let lost = updates
                    .state
                    .with_untracked(|state| state.step == Step::Checking);
                if lost {
                    updates.check_failed("the release could not be read".to_owned());
                }
            }
            Err(error) => updates.check_failed(error),
        }
    });
}

/// Downloads the update and unpacks it beside the app; or opens its page,
/// where the app does not install it itself.
pub(super) fn download(updates: Updates) {
    let work = updates.work.get_untracked().0;
    let Some(found) = work.borrow().update.clone() else {
        return;
    };
    if !found.can_install {
        updates.run(async move {
            found.open_url().await;
        });
        return;
    }
    updates.state.update(|state| {
        state.mark = None;
        state.progress(0, None, now());
    });
    let download = updates.run(async move {
        let progress = move |received, total| {
            updates
                .state
                .update(|state| state.progress(received, total, now()));
        };
        if let Err(error) = found.download(progress).await {
            return failed(updates, error);
        }
        // Unpacked now, so that quitting only renames it.
        if let Err(error) = found.install_on_quit().await {
            return failed(updates, error);
        }
        updates.settle(Step::Ready);
        if updates
            .state
            .with_untracked(|state| state.then == Then::Relaunch)
        {
            apply(updates);
        }
    });
    work.borrow_mut().download = Some(download);
}

/// Installs the update; the app quits as the user's quit does and starts
/// again in the new version.
pub(super) fn apply(updates: Updates) {
    let Some(found) = updates.work.get_untracked().0.borrow().update.clone() else {
        return;
    };
    updates.settle(Step::Installing);
    updates.run(async move {
        if let Err(error) = found.install_and_restart().await {
            failed(updates, error);
        }
    });
}

/// Drops the update found and what is here of it.
pub(super) fn drop_update(updates: Updates) {
    let work = updates.work.get_untracked().0;
    let download = {
        let mut work = work.borrow_mut();
        work.update = None;
        work.download.take()
    };
    if let Some(download) = download {
        download.cancel();
    }
    if let Ok(executable) = std::env::current_exe() {
        unstage(&executable);
    }
}

fn failed(updates: Updates, error: String) {
    log::warn!("Lattice: the update failed: {error}");
    updates.settle(Step::Failed(error));
}

fn is_ignored(version: &str) -> bool {
    storage::load_settings().updates.ignored.as_deref() == Some(version)
}

/// Removes what this process unpacked to install as it quits. NSH has no
/// call that takes such an install back; without what it unpacked it fails,
/// which leaves the app as it was.
fn unstage(executable: &Path) {
    let mine = format!("{STAGED}{}.", std::process::id());
    // Beside the app's directory, or on macOS its `.app`.
    for beside in executable.ancestors().skip(2).take(3) {
        for entry in fs::read_dir(beside).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&mine)
                && let Err(error) = fs::remove_dir_all(entry.path())
            {
                log::warn!("Lattice: the ignored version stays: {error}");
            }
        }
    }
}

/// What the newest release is to the app that runs.
enum Newest {
    /// The app carries no update configuration: a development build.
    Unconfigured,
    Running,
    /// Newer, this one.
    Version(String),
}

/// Asks the release's manifest for a newer version, as NSH's updater does.
/// The app asks first because NSH does not tell a failed check from none
/// found.
async fn look() -> Result<Newest, String> {
    let config = match fetch("asset:/nsh-updater.json").await {
        Ok(response) if response.ok() => response.body,
        Ok(_) | Err(_) => return Ok(Newest::Unconfigured),
    };
    let config = nsh_updater::Config::parse(&config).map_err(|error| error.to_string())?;
    let manifest = small_file(config.manifest_url()).await?;
    let signature = match config.signature_url() {
        Some(url) => Some(small_file(url).await?),
        None => None,
    };
    let available = config
        .check(&manifest, signature.as_deref(), &nsh_updater::platform())
        .map_err(|error| error.to_string())?;
    Ok(available.map_or(Newest::Running, |available| {
        Newest::Version(available.version)
    }))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn an_ignored_update_that_was_unpacked_leaves_the_app_as_it_was() {
        let directory =
            std::env::temp_dir().join(format!("lattice-updates-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        let app = |parent: &str, says: &str| {
            let root = directory.join(parent).join("app");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("Lattice"), says).unwrap();
            fs::set_permissions(root.join("Lattice"), fs::Permissions::from_mode(0o755)).unwrap();
            root
        };
        let installed = app("opt", "old");
        app("new", "new");
        let archive = directory.join("new.tar.gz");
        let packed = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(directory.join("new"))
            .arg("app")
            .status()
            .unwrap();
        assert!(packed.success());

        let executable = installed.join("Lattice");
        let installation =
            nsh_updater::install::Installation::directory(&installed, &executable).unwrap();
        let staged = installation.stage(&archive).unwrap();
        unstage(&executable);
        assert!(staged.finish().is_err());
        assert_eq!(fs::read_to_string(&executable).unwrap(), "old");
        let beside = fs::read_dir(directory.join("opt")).unwrap();
        assert_eq!(beside.count(), 1, "nothing is left beside the app");

        // Unpacked and not ignored, it installs.
        installation.stage(&archive).unwrap().finish().unwrap();
        assert_eq!(fs::read_to_string(&executable).unwrap(), "new");
        let _ = fs::remove_dir_all(directory);
    }
}
