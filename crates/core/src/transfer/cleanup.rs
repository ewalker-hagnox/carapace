//! Removal of the temporary files that interrupted transfers left, as the journal knows them.
//! A file is deleted only when it still is the recorded one; in doubt it stays and its entry
//! goes. A remote file that is missing after a create without answer is looked for again when the
//! server's files are next opened.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use super::journal::{Leftover, LocalId, local_id, server_key, volume};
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
    /// Nothing is at the path of a remote file, or the server cannot look at it.
    Missing,
    /// Gone, or not the file the entry is about.
    NotOurs,
    /// Could not be decided now: the entry stays for another time.
    Later,
}

/// Runs `f` on a thread of its own. An offline network drive can block it for minutes, and a
/// runtime waits for its blocking pool when it shuts down, which would keep the app from quitting.
async fn detached<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("carapace-cleanup".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.await.ok()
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
        // A job may have finished with the name since the list was made.
        if !holds(&inner, left.id).await {
            continue;
        }
        let outcome = match left.file {
            Some(file) => detached(move || remove_local(Path::new(&left.path), file))
                .await
                .unwrap_or(Outcome::Later),
            None => Outcome::NotOurs,
        };
        if outcome != Outcome::Later {
            done(&inner, left.id).await;
        }
        removed += u32::from(outcome == Outcome::Removed);
    }
    finish(&inner, removed).await;
}

/// Checks the identity and deletes through one handle, so a file or link swapped in meanwhile is
/// not deleted.
fn remove_local(path: &Path, file: LocalId) -> Outcome {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !localfs::is_link(&m) => {}
        Ok(_) => return Outcome::NotOurs,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return missing(path, file);
        }
        Err(_) => return Outcome::Later,
    }
    let doomed = match fsutil::open_unread_for_delete(path) {
        Ok(Some(d)) => d,
        Ok(None) => return missing(path, file),
        Err(e) if e.kind() == ErrorKind::InvalidInput => return Outcome::NotOurs,
        Err(_) => return Outcome::Later,
    };
    match local_id(doomed.file()) {
        Some(id) if id == file => {}
        // Another disk took the place of the one the file is on.
        Some(id) if volume(id) != volume(file) => return Outcome::Later,
        _ => return Outcome::NotOurs,
    }
    match doomed.delete() {
        Ok(()) => Outcome::Removed,
        Err(e) if matches!(e.kind(), ErrorKind::InvalidInput | ErrorKind::NotFound) => {
            Outcome::NotOurs
        }
        Err(_) => Outcome::Later,
    }
}

/// A missing file is gone only if its folder is there, on the same volume: the drive can be
/// unplugged, or not mounted yet.
fn missing(path: &Path, file: LocalId) -> Outcome {
    let Some(parent) = path.parent() else {
        return Outcome::NotOurs;
    };
    match fsutil::open_dir(parent) {
        Ok(dir) if dir.id.volume() == volume(file) => Outcome::NotOurs,
        // Not a real folder any more.
        Err(e) if e.kind() == ErrorKind::InvalidInput => Outcome::NotOurs,
        Ok(_) | Err(_) => Outcome::Later,
    }
}

pub async fn remote(inner: Arc<Inner>, remote: Arc<Remote>) {
    let Some(server) = server_key(remote.identity()) else {
        return;
    };
    let journal = inner.journal.clone();
    let _ = blocking(move || Ok(journal.open())).await;
    // Before the pass: a job that releases a file after the pass went by it finds the channel.
    inner.reached(&server, &remote);
    drop(remote);
    on_server(inner, server).await;
}

/// Removes what nobody claims on `server`, over the channel last opened to it. A file still
/// claimed is left to its job, which calls this again once it released the file.
pub async fn on_server(inner: Arc<Inner>, server: String) {
    let mut removed = 0;
    while let Some(remote) = inner.channel(&server) {
        let mut ended = remote.ended();
        let passed = tokio::select! {
            passed = remote_pass(&inner, &remote, &server, &mut removed) => passed,
            // A request sent while the connection ends can miss its wake-up and wait for its
            // timeout, with the file claimed.
            _ = ended.wait_for(|e| e.is_some()) => false,
        };
        if passed {
            break;
        }
        // The pass of a newer channel may have gone by the file this one was holding.
        if inner
            .channel(&server)
            .is_none_or(|r| Arc::ptr_eq(&r, &remote))
        {
            break;
        }
    }
    finish(&inner, removed).await;
}

/// `false` when the channel stopped answering midway.
async fn remote_pass(inner: &Inner, remote: &Remote, server: &str, removed: &mut u32) -> bool {
    for left in leftovers(inner, Some(server.to_owned())).await {
        let Some(_claim) = inner.claim(format!("remote:{}", left.path)) else {
            continue;
        };
        if !holds(inner, left.id).await {
            continue;
        }
        match remove_remote(remote, &left.path).await {
            // The next channel goes on from here.
            Outcome::Later => return false,
            Outcome::Missing => {
                missing_on_server(inner, left.id).await;
                continue;
            }
            Outcome::Removed => *removed += 1,
            Outcome::NotOurs => {}
        }
        done(inner, left.id).await;
    }
    true
}

async fn remove_remote(remote: &Remote, path: &str) -> Outcome {
    let or = |e: FsError, refused: Outcome| match e {
        FsError::Network | FsError::NotConnected | FsError::Timeout => Outcome::Later,
        _ => refused,
    };
    match remote.stat_link(path).await {
        Ok(Some(m)) if m.kind == EntryKind::File => {}
        Ok(None) => return Outcome::Missing,
        Ok(Some(_)) => return Outcome::NotOurs,
        Err(e) => return or(e, Outcome::Missing),
    }
    match remote.remove_entry(path).await {
        Ok(()) => Outcome::Removed,
        Err(e) => or(e, Outcome::NotOurs),
    }
}

async fn leftovers(inner: &Inner, server: Option<String>) -> Vec<Leftover> {
    let journal = inner.journal.clone();
    blocking(move || Ok(journal.leftovers(server.as_deref())))
        .await
        .unwrap_or_default()
}

async fn holds(inner: &Inner, id: u64) -> bool {
    let journal = inner.journal.clone();
    blocking(move || Ok(journal.holds(id)))
        .await
        .unwrap_or(false)
}

async fn done(inner: &Inner, id: u64) {
    let journal = inner.journal.clone();
    let _ = blocking(move || {
        journal.done(id);
        Ok(())
    })
    .await;
}

async fn missing_on_server(inner: &Inner, id: u64) {
    let journal = inner.journal.clone();
    let _ = blocking(move || {
        journal.missing(id);
        Ok(())
    })
    .await;
}

async fn finish(inner: &Inner, removed: u32) {
    inner.settle().await;
    if removed > 0 {
        log::info!("temporary files of interrupted transfers removed: {removed}");
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn a_blocked_cleanup_does_not_hold_the_runtime() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let (started, running) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        runtime.spawn(detached(move || {
            started.send(()).unwrap();
            let _ = blocked.recv_timeout(Duration::from_secs(20));
        }));
        running.recv().unwrap();
        let quit = Instant::now();
        drop(runtime);
        assert!(quit.elapsed() < Duration::from_secs(5));
        drop(release);
    }

    #[test]
    fn a_file_on_a_volume_that_is_away_is_for_later() {
        let dir = tempfile::tempdir().unwrap();
        let root = fsutil::canonical(dir.path()).unwrap();
        let path = root.join("f");
        fs::write(&path, b"x").unwrap();
        let id = local_id(&fs::File::open(&path).unwrap()).unwrap();
        let away = [id[0] ^ 1, id[1], id[2]];
        assert_eq!(remove_local(&path, away), Outcome::Later);
        assert_eq!(remove_local(&root.join("gone"), away), Outcome::Later);
        assert_eq!(remove_local(&root.join("gone"), id), Outcome::NotOurs);
        assert_eq!(remove_local(&root.join("no").join("f"), id), Outcome::Later);
        assert_eq!(remove_local(&path.join("f"), id), Outcome::NotOurs);
        assert!(path.exists());
        assert_eq!(remove_local(&path, id), Outcome::Removed);
        assert!(!path.exists());
    }
}
