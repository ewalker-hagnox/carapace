//! Removal of the temporary files that interrupted transfers left, as the journal knows them.
//! A file is deleted only when it still is the recorded one; in doubt it stays and its entry
//! goes.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::journal::{Leftover, LocalId, local_id, server_key};
use super::manager::Inner;
use super::side::blocking;
use crate::files::{EntryKind, FsError};
use crate::fsutil;
use crate::localfs;
use crate::sftp::Remote;

/// An instance that quits or is being replaced by an update can still hold the journal.
const OPEN_TRIES: u32 = 10;
const OPEN_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Outcome {
    Removed,
    /// Missing, or not the file the entry is about.
    NotOurs,
    /// Could not be decided now: the entry stays for another time.
    Later,
}

pub async fn local(inner: Arc<Inner>) {
    for n in 0..OPEN_TRIES {
        if n > 0 {
            tokio::time::sleep(OPEN_WAIT).await;
        }
        let journal = inner.journal.clone();
        if blocking(move || Ok(journal.open())).await.unwrap_or(true) {
            break;
        }
    }
    let mut removed = 0;
    for left in leftovers(&inner, None).await {
        let Some(_claim) = inner.claim(format!("local:{}", left.path)) else {
            continue;
        };
        let journal = inner.journal.clone();
        let outcome = blocking(move || {
            // A job may have finished with the name since the list was made.
            if !journal.holds(left.id) {
                return Ok(Outcome::Later);
            }
            let outcome = left.file.map_or(Outcome::NotOurs, |file| {
                remove_local(Path::new(&left.path), file)
            });
            if outcome != Outcome::Later {
                journal.done(left.id);
            }
            Ok(outcome)
        })
        .await;
        removed += u32::from(matches!(outcome, Ok(Outcome::Removed)));
    }
    finish(&inner, removed).await;
}

/// Checks the identity and deletes through one handle, so a file or link swapped in meanwhile is
/// not deleted.
fn remove_local(path: &Path, file: LocalId) -> Outcome {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !localfs::is_link(&m) => {}
        Ok(_) => return Outcome::NotOurs,
        Err(e) if e.kind() == ErrorKind::NotFound => return Outcome::NotOurs,
        Err(_) => return Outcome::Later,
    }
    let doomed = match fsutil::open_unread_for_delete(path) {
        Ok(Some(d)) => d,
        Ok(None) => return Outcome::NotOurs,
        Err(e) if e.kind() == ErrorKind::InvalidInput => return Outcome::NotOurs,
        Err(_) => return Outcome::Later,
    };
    if local_id(doomed.file()) != Some(file) {
        return Outcome::NotOurs;
    }
    match doomed.delete() {
        Ok(()) => Outcome::Removed,
        Err(e) if matches!(e.kind(), ErrorKind::InvalidInput | ErrorKind::NotFound) => {
            Outcome::NotOurs
        }
        Err(_) => Outcome::Later,
    }
}

pub async fn remote(inner: Arc<Inner>, remote: Arc<Remote>) {
    let Some(server) = server_key(remote.identity()) else {
        return;
    };
    let journal = inner.journal.clone();
    let _ = blocking(move || Ok(journal.open())).await;
    let mut removed = 0;
    for left in leftovers(&inner, Some(server)).await {
        let Some(_claim) = inner.claim(format!("remote:{}", left.path)) else {
            continue;
        };
        if !inner.journal.holds(left.id) {
            continue;
        }
        let outcome = remove_remote(&remote, &left.path).await;
        // The channel is gone; the next one goes on from here.
        if outcome == Outcome::Later {
            break;
        }
        removed += u32::from(outcome == Outcome::Removed);
        let journal = inner.journal.clone();
        let _ = blocking(move || {
            journal.done(left.id);
            Ok(())
        })
        .await;
    }
    finish(&inner, removed).await;
}

async fn remove_remote(remote: &Remote, path: &str) -> Outcome {
    let gone = |e: FsError| match e {
        FsError::Network | FsError::NotConnected | FsError::Timeout => Outcome::Later,
        _ => Outcome::NotOurs,
    };
    match remote.stat_link(path).await {
        Ok(Some(m)) if m.kind == EntryKind::File => {}
        Ok(_) => return Outcome::NotOurs,
        Err(e) => return gone(e),
    }
    match remote.remove_entry(path).await {
        Ok(()) => Outcome::Removed,
        Err(e) => gone(e),
    }
}

async fn leftovers(inner: &Inner, server: Option<String>) -> Vec<Leftover> {
    let journal = inner.journal.clone();
    blocking(move || Ok(journal.leftovers(server.as_deref())))
        .await
        .unwrap_or_default()
}

async fn finish(inner: &Inner, removed: u32) {
    let journal = inner.journal.clone();
    let _ = blocking(move || {
        journal.settle();
        Ok(())
    })
    .await;
    if removed > 0 {
        log::info!("temporary files of interrupted transfers removed: {removed}");
    }
}
