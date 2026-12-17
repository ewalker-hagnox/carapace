//! The update steps the interface calls, on the native release handle.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::SystemTime;

use super::native::{self, Release};
use super::{
    Begin, OpenWork, Prefs, Progress, UpdateError, UpdateInfo, UpdateState, Updates,
    is_plain_version, may_apply, release_notes_url,
};
use crate::analytics::iso_utc;
use crate::config::ConfigStore;
use crate::error::CommandError;

type Res<T> = Result<T, CommandError>;
pub type AppUpdates = Updates<Release>;

pub fn app_updates(version: &str) -> AppUpdates {
    Updates::new(version, native::kind_here())
}

pub fn prefs(store: &ConfigStore) -> Prefs {
    Prefs::of(store.settings().ok().as_ref())
}

fn now() -> String {
    iso_utc(SystemTime::now())
}

pub fn state(store: &ConfigStore, updates: &AppUpdates) -> UpdateState {
    updates.state(&prefs(store))
}

pub fn set_auto_check(
    store: &ConfigStore,
    updates: &AppUpdates,
    enabled: bool,
) -> Res<UpdateState> {
    let settings = store.set_update_auto_check(enabled)?;
    Ok(updates.state(&Prefs::of(Some(&settings))))
}

pub fn skip(store: &ConfigStore, updates: &AppUpdates, version: &str) -> Res<UpdateState> {
    if !is_plain_version(version) {
        return Err(UpdateError::InvalidVersion.into());
    }
    let settings = store.set_skipped_version(version)?;
    Ok(updates.state(&Prefs::of(Some(&settings))))
}

fn remote(current: &str) -> Result<Option<(UpdateInfo, Release)>, UpdateError> {
    Ok(native::check(current)?.map(|r| (r.info.clone(), r)))
}

/// Check now: ignores the skipped version and announces nothing. Blocking.
pub fn check(updates: &AppUpdates) -> Res<Option<UpdateInfo>> {
    let current = updates.current().to_owned();
    match remote(&current) {
        Ok(found) => Ok(updates.checked(found, now())),
        Err(e) => {
            log::warn!("update check failed: {}", e.code());
            Err(e.into())
        }
    }
}

/// The daily check, only while it is turned on; a found version not skipped is announced to
/// the subscriber. Blocking.
pub fn auto_check(store: &ConfigStore, updates: &AppUpdates) {
    if !prefs(store).auto_check {
        return;
    }
    let current = updates.current().to_owned();
    match remote(&current) {
        Ok(found) => {
            updates.checked(found, now());
            updates.notify(prefs(store).skipped.as_deref());
        }
        Err(e) => log::warn!("automatic update check failed: {}", e.code()),
    }
}

/// Downloads and verifies the update found. `cancel_download` stops it. Blocking.
pub fn download(updates: &AppUpdates, progress: &mut dyn FnMut(Progress)) -> Res<()> {
    let (release, generation, cancel) = match updates.begin_download()? {
        Begin::Done(size) => {
            progress(Progress {
                downloaded: size,
                total: Some(size),
            });
            return Ok(());
        }
        Begin::Start {
            handle,
            generation,
            cancel,
        } => (handle, generation, cancel),
    };
    let stopped = Cell::new(false);
    let cancel = RefCell::new(cancel);
    let cancelled = || {
        if !stopped.get() && cancel.borrow_mut().try_recv().is_ok() {
            stopped.set(true);
        }
        stopped.get()
    };
    let result = native::download(&release, &cancelled, progress);
    if let Err(e) = &result {
        log::warn!("update download failed: {}", e.code());
    }
    updates.finish_download(generation, result)?;
    Ok(())
}

/// Installs the downloaded update over the running executable and returns its path; the
/// caller relaunches it and quits. A refused signature drops the bytes; another failure keeps
/// them for a retry. Blocking.
pub fn install(updates: &AppUpdates, confirmed: bool, open: OpenWork) -> Res<PathBuf> {
    may_apply(confirmed, open)?;
    let (release, bytes) = updates.begin_install()?;
    match native::install(&release, &bytes) {
        Ok(exe) => Ok(exe),
        Err(e) => {
            log::warn!("update install failed: {}", e.code());
            let keep = (e != UpdateError::Signature).then_some(bytes);
            updates.install_failed(keep);
            Err(e.into())
        }
    }
}

/// Blocking.
pub fn open_release_notes(version: &str) -> Res<()> {
    let url = release_notes_url(version)?;
    open::that_detached(url).map_err(|_| UpdateError::Browser.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::InstallKind;

    fn store() -> (tempfile::TempDir, ConfigStore) {
        let dir = tempfile::tempdir().unwrap();
        let s = ConfigStore::new(dir.path().to_path_buf());
        (dir, s)
    }

    #[test]
    fn skip_validates_the_version_and_stores_it() {
        let (d, s) = store();
        let u = AppUpdates::new("0.2.0", InstallKind::InPlace);
        for bad in ["", "v0.3.0", "0.3.0+x", "../0.3.0", "0.3"] {
            let e = skip(&s, &u, bad).unwrap_err();
            assert_eq!(e.code, "invalid_input");
            assert_eq!(e.key, Some("errors.updates.invalidVersion"));
        }
        assert!(!d.path().join("settings.toml").exists());
        let state = skip(&s, &u, "0.3.0").unwrap();
        assert_eq!(state.skipped_version.as_deref(), Some("0.3.0"));
        assert!(state.auto_check);
        let text = std::fs::read_to_string(d.path().join("settings.toml")).unwrap();
        assert_eq!(text, "[updates]\nskipped_version = \"0.3.0\"\n");
        assert_eq!(prefs(&s).skipped.as_deref(), Some("0.3.0"));
    }

    #[test]
    fn auto_check_follows_the_stored_value() {
        let (_d, s) = store();
        let u = AppUpdates::new("0.2.0", InstallKind::DownloadOnly);
        assert!(prefs(&s).auto_check);
        assert!(!set_auto_check(&s, &u, false).unwrap().auto_check);
        assert!(!prefs(&s).auto_check);
        // Off: no request is made, nothing is recorded.
        auto_check(&s, &u);
        assert_eq!(state(&s, &u).last_check, None);
        assert!(set_auto_check(&s, &u, true).unwrap().auto_check);
    }

    #[test]
    fn a_settings_file_that_cannot_be_read_stops_the_automatic_check() {
        let (d, s) = store();
        std::fs::write(d.path().join("settings.toml"), "[updates").unwrap();
        assert_eq!(
            prefs(&s),
            Prefs {
                auto_check: false,
                skipped: None
            }
        );
    }

    #[test]
    fn download_and_install_refuse_where_updates_are_not_in_place() {
        let u = AppUpdates::new("0.2.0", InstallKind::DownloadOnly);
        assert_eq!(download(&u, &mut |_| {}).unwrap_err().code, "unsupported");
        assert_eq!(
            install(&u, true, OpenWork::default()).unwrap_err().code,
            "unsupported"
        );
        let u = AppUpdates::new("0.2.0", InstallKind::InPlace);
        assert_eq!(download(&u, &mut |_| {}).unwrap_err().code, "not_found");
        assert_eq!(
            install(&u, true, OpenWork::default()).unwrap_err().code,
            "nothing_downloaded"
        );
        let open = OpenWork {
            transfers: true,
            ..Default::default()
        };
        assert_eq!(install(&u, false, open).unwrap_err().code, "busy");
    }

    #[test]
    fn release_notes_need_a_plain_version() {
        assert_eq!(
            open_release_notes("../x").unwrap_err().code,
            "invalid_input"
        );
    }
}
