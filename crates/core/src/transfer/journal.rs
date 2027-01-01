//! Journal of the temporary files transfers write, so that one left by a crash or a lost
//! connection can be told from a live temp of someone else and removed later (see `cleanup`).
//!
//! The file is a log in the app home: one JSON record per line, appended without a sync. What was
//! appended survives a crash of the app, which is the case that matters; after a power cut a lost
//! record only means that a file is not cleaned up. That keeps a job with thousands of small files
//! at three short appends per file, and the log is emptied when nothing is left in it.
//!
//! One process writes the file, through a lock on a sibling. A process that cannot take the lock
//! (another one is still closing, the file system has no locks) keeps its journal in memory: it
//! still cleans up after its own lost connections, not after its crash.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::names::is_part;
use crate::fsutil;
use crate::localfs;
use crate::sftp;
use crate::ssh::HostIdentity;

pub const FILE: &str = "transfers.jsonl";
const LOCK: &str = "transfers.lock";
/// Entries kept; the oldest go first.
pub const MAX_ENTRIES: usize = 500;
pub const MAX_AGE: Duration = Duration::from_secs(90 * 24 * 60 * 60);
/// How long a server may take to carry out a create it did not answer. Until then a missing file
/// can still appear.
pub const LATE: Duration = Duration::from_secs(24 * 60 * 60);
/// A larger file is not one of ours.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Log size past which the finished entries are dropped from it.
const COMPACT: u64 = 1024 * 1024;
/// How long a journal kept in memory waits before it tries the file again.
const RETRY: Duration = Duration::from_secs(5);

/// Identity of a local file: volume, file index (device and inode on Unix) and creation time,
/// as a freed inode can go to the next file created.
pub type LocalId = [u64; 3];

/// Volume part of a local identity.
pub fn volume(id: LocalId) -> u64 {
    id[0]
}

pub fn local_id(file: &File) -> Option<LocalId> {
    let (volume, index) = fsutil::file_id(file).ok()?.parts();
    let born = file
        .metadata()
        .and_then(|m| m.created())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_nanos()).ok())
        .unwrap_or(0);
    Some([volume, index, born])
}

/// Names a server by what the connection reached, never by a host id: a saved host can be edited
/// to point elsewhere. A digest, so the file holds no host or user name. `None` without a host
/// key, which would leave the address alone to tell servers apart.
pub fn server_key(identity: &HostIdentity) -> Option<String> {
    if identity.fingerprint.is_empty() || identity.endpoint.is_empty() {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(identity.fingerprint.as_bytes());
    hasher.update([0]);
    hasher.update(identity.endpoint.as_bytes());
    Some(sftp::hex(&hasher.finalize()))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// `server_key` of a remote file; absent for a local one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server: Option<String>,
    path: String,
    /// Seconds since the epoch.
    created: u64,
    /// The exclusive create succeeded, or got no answer: a file there is ours.
    #[serde(skip)]
    made: bool,
    #[serde(skip)]
    unanswered: bool,
    #[serde(skip)]
    file: Option<LocalId>,
}

impl Entry {
    fn expired(&self) -> bool {
        now().saturating_sub(self.created) > MAX_AGE.as_secs()
    }

    /// Whether a missing file can still come. Not with a clock set back since, which would
    /// keep the entry for as long.
    fn may_appear(&self) -> bool {
        self.unanswered
            && now()
                .checked_sub(self.created)
                .is_some_and(|age| age < LATE.as_secs())
    }

    fn same_path(&self, other: &Self) -> bool {
        self.path == other.path && self.server == other.server
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Record {
    /// Written before the file is created.
    Begin {
        id: u64,
        #[serde(flatten)]
        entry: Entry,
    },
    Made {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<LocalId>,
        /// 0.8 and older ignore it, and drop the entry after one look.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unanswered: bool,
    },
    /// The file was renamed into place or removed, or is not ours.
    Done { id: u64 },
}

/// A temporary file nobody finished, unless a job still claims it.
#[derive(Debug, Clone, PartialEq)]
pub struct Leftover {
    pub id: u64,
    pub path: String,
    pub file: Option<LocalId>,
}

/// Blocks on file I/O: called on the blocking pool.
pub struct Journal(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// `None` keeps the journal in memory (tests).
    home: Option<PathBuf>,
    /// Held as long as the process lives.
    lock: Option<File>,
    file: Option<File>,
    len: u64,
    /// The file holds records of finished entries.
    stale: bool,
    compact_at: u64,
    loaded: bool,
    tried: Option<Instant>,
    warned: bool,
    entries: BTreeMap<u64, Entry>,
    next: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether `path` is one a transfer could have written: absolute, normalized, with the random name
/// of a temporary file. That name is all that identifies a remote file.
fn valid(server: Option<&str>, path: &str) -> bool {
    match server {
        None => {
            matches!(localfs::resolve(path), Ok(Some(p)) if p.as_os_str() == path)
                && Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_part)
        }
        Some(_) => {
            matches!(sftp::normalize(path), Ok(Some(p)) if p == path)
                && is_part(sftp::file_name(path))
        }
    }
}

/// Lines that are not a record (a torn write, a damaged file) are skipped.
fn parse(data: &[u8]) -> Vec<Entry> {
    let mut entries = BTreeMap::new();
    for line in data.split(|b| *b == b'\n') {
        match serde_json::from_slice(line) {
            Ok(Record::Begin { id, entry }) => {
                entries.insert(id, entry);
            }
            Ok(Record::Made {
                id,
                file,
                unanswered,
            }) => {
                if let Some(entry) = entries.get_mut(&id) {
                    entry.made = true;
                    entry.file = file;
                    entry.unanswered = unanswered;
                }
            }
            Ok(Record::Done { id }) => {
                entries.remove(&id);
            }
            Err(_) => {}
        }
    }
    entries
        .into_values()
        .filter(|e| {
            e.made
                && (e.server.is_some() || e.file.is_some())
                && !e.expired()
                && valid(e.server.as_deref(), &e.path)
        })
        .collect()
}

fn encode(records: &[Record]) -> Vec<u8> {
    let mut out = Vec::new();
    for record in records {
        if let Ok(line) = serde_json::to_vec(record) {
            out.extend(line);
            out.push(b'\n');
        }
    }
    out
}

/// `None` while another instance holds the lock.
fn take_lock(home: &Path) -> io::Result<Option<File>> {
    let path = home.join(LOCK);
    match fsutil::create_owner_only(&path) {
        // Closed at once: on Windows that handle shares the file with nobody.
        Ok(created) => drop(created),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    // For writing: an exclusive lock needs it on NFS.
    let file = fsutil::open_regular_rw(&path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

impl Inner {
    fn warn(&mut self, what: &str, e: &io::Error) {
        if !std::mem::replace(&mut self.warned, true) {
            log::warn!(
                "the journal of interrupted transfers {what}: {:?}",
                e.kind()
            );
        }
    }

    /// Takes the file over if nobody has it. `false` when it is worth trying again: another
    /// instance has it.
    fn open(&mut self, force: bool) -> bool {
        let Some(home) = self.home.clone().filter(|_| self.file.is_none()) else {
            return true;
        };
        if !force && self.tried.is_some_and(|t| t.elapsed() < RETRY) {
            return self.lock.is_some();
        }
        self.tried = Some(Instant::now());
        if self.lock.is_none() {
            match take_lock(&home) {
                Ok(Some(lock)) => self.lock = Some(lock),
                Ok(None) => return false,
                // Nothing was saved in the home yet.
                Err(e) if e.kind() == ErrorKind::NotFound => return true,
                Err(e) => {
                    self.warn("cannot be locked", &e);
                    return false;
                }
            }
        }
        if !std::mem::replace(&mut self.loaded, true) {
            self.load(&home);
        }
        self.rewrite();
        true
    }

    fn load(&mut self, home: &Path) {
        let mut found = match fsutil::read_regular_capped(&home.join(FILE), MAX_BYTES, false) {
            Ok(data) => parse(&data),
            Err(e) if e.kind() == ErrorKind::NotFound => return,
            Err(e) => return self.warn("is ignored", &e),
        };
        found.retain(|e| !self.entries.values().any(|o| o.same_path(e)));
        let room = MAX_ENTRIES.saturating_sub(self.entries.len());
        for entry in found.split_off(found.len().saturating_sub(room)) {
            self.insert(entry);
        }
    }

    fn insert(&mut self, entry: Entry) -> u64 {
        self.next += 1;
        self.entries.insert(self.next, entry);
        self.next
    }

    /// Replaces the file by one holding only the current entries.
    fn rewrite(&mut self) {
        let Some(home) = self.home.clone() else {
            return;
        };
        self.file = None;
        let mut records = Vec::with_capacity(self.entries.len() * 2);
        for (id, entry) in &self.entries {
            records.push(Record::Begin {
                id: *id,
                entry: entry.clone(),
            });
            if entry.made {
                records.push(Record::Made {
                    id: *id,
                    file: entry.file,
                    unanswered: entry.unanswered,
                });
            }
        }
        let data = encode(&records);
        let opened = fsutil::write_replace(&home, FILE, &data).and_then(|path| {
            let mut file = OpenOptions::new().write(true).open(path)?;
            let len = file.seek(SeekFrom::End(0))?;
            Ok((file, len))
        });
        match opened {
            Ok((file, len)) => {
                self.file = Some(file);
                self.len = len;
                self.stale = false;
                self.compact_at = COMPACT.max(len.saturating_mul(2));
            }
            Err(e) => self.warn("cannot be written", &e),
        }
    }

    fn append(&mut self, records: &[Record]) {
        let Some(file) = &mut self.file else { return };
        let data = encode(records);
        if let Err(e) = file.write_all(&data) {
            // The next use writes the file again from memory.
            self.file = None;
            self.tried = Some(Instant::now());
            return self.warn("cannot be written", &e);
        }
        self.len += data.len() as u64;
        self.stale |= records.iter().any(|r| matches!(r, Record::Done { .. }));
        if self.len > self.compact_at {
            if self.entries.is_empty() {
                self.empty();
            } else {
                self.rewrite();
            }
        }
    }

    /// Drops the finished records, which name files the user transferred.
    fn empty(&mut self) {
        let Some(file) = &mut self.file else { return };
        match file.set_len(0).and_then(|()| file.rewind()) {
            Ok(()) => {
                self.len = 0;
                self.stale = false;
            }
            Err(e) => {
                self.file = None;
                self.warn("cannot be written", &e);
            }
        }
    }

    fn forget(&mut self, gone: impl Fn(&Entry) -> bool) -> Vec<Record> {
        let ids: Vec<u64> = self
            .entries
            .iter()
            .filter(|(_, e)| gone(e))
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .map(|id| {
                self.entries.remove(&id);
                Record::Done { id }
            })
            .collect()
    }
}

impl Journal {
    pub fn new(home: Option<&Path>) -> Self {
        Self(Mutex::new(Inner {
            home: home.map(Path::to_path_buf),
            ..Inner::default()
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads what earlier runs left. `false` while another instance owns the file.
    pub fn open(&self) -> bool {
        self.lock().open(true)
    }

    /// Records a file about to be created. `None` when it cannot be recorded, which never keeps
    /// the transfer from running.
    pub fn begin(&self, server: Option<&str>, path: &str) -> Option<u64> {
        if !valid(server, path) {
            return None;
        }
        let entry = Entry {
            server: server.map(str::to_owned),
            path: path.to_owned(),
            created: now(),
            made: false,
            unanswered: false,
            file: None,
        };
        let mut inner = self.lock();
        inner.open(false);
        // The path was free, so an older entry for it names a file that is gone.
        let mut records = inner.forget(|e| e.same_path(&entry));
        while inner.entries.len() >= MAX_ENTRIES {
            let Some((id, _)) = inner.entries.pop_first() else {
                break;
            };
            records.push(Record::Done { id });
        }
        let id = inner.insert(entry.clone());
        records.push(Record::Begin { id, entry });
        inner.append(&records);
        Some(id)
    }

    /// The exclusive create succeeded. `file` is the identity of a local file.
    pub fn made(&self, id: u64, file: Option<LocalId>) {
        self.record_made(id, file, false);
    }

    /// The server did not answer the exclusive create of a remote file: it may have made it, or
    /// make it later.
    pub fn maybe_made(&self, id: u64) {
        self.record_made(id, None, true);
    }

    fn record_made(&self, id: u64, file: Option<LocalId>, unanswered: bool) {
        let mut inner = self.lock();
        let Some(entry) = inner.entries.get_mut(&id) else {
            return;
        };
        entry.made = true;
        entry.file = file;
        entry.unanswered = unanswered;
        inner.append(&[Record::Made {
            id,
            file,
            unanswered,
        }]);
    }

    /// Nothing was found at the path. The entry goes, unless the file may still appear.
    pub fn missing(&self, id: u64) {
        let mut inner = self.lock();
        if inner.entries.get(&id).is_some_and(|e| !e.may_appear()) {
            inner.entries.remove(&id);
            inner.append(&[Record::Done { id }]);
        }
    }

    /// The file was renamed into place or removed, or turned out not to be ours.
    pub fn done(&self, id: u64) {
        let mut inner = self.lock();
        if inner.entries.remove(&id).is_some() {
            inner.append(&[Record::Done { id }]);
        }
    }

    pub fn holds(&self, id: u64) -> bool {
        self.lock().entries.contains_key(&id)
    }

    /// Files recorded for `server` (`None`: this machine), those of running jobs included.
    pub fn leftovers(&self, server: Option<&str>) -> Vec<Leftover> {
        let mut inner = self.lock();
        let expired = inner.forget(|e| e.made && e.expired());
        if !expired.is_empty() {
            inner.append(&expired);
        }
        inner
            .entries
            .iter()
            .filter(|(_, e)| e.made && e.server.as_deref() == server)
            .map(|(id, e)| Leftover {
                id: *id,
                path: e.path.clone(),
                file: e.file,
            })
            .collect()
    }

    /// Drops the finished entries from the file, whose paths are nobody's business any more. While
    /// others remain that takes a synced write, done only when `idle`: no file is being written.
    pub fn settle(&self, idle: bool) {
        let mut inner = self.lock();
        if inner.entries.is_empty() {
            if inner.len > 0 {
                inner.empty();
            }
        } else if idle && inner.stale && inner.file.is_some() {
            inner.rewrite();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(dir: &Path, name: &str) -> String {
        dir.join(format!(".{name}.0123abcd.carapace-part"))
            .to_string_lossy()
            .into_owned()
    }

    fn text(home: &Path) -> String {
        std::fs::read_to_string(home.join(FILE)).unwrap()
    }

    #[test]
    fn a_new_journal_finds_what_the_last_one_left() {
        let home = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(home.path()));
        let (kept, placed, pending) = (
            part(home.path(), "kept"),
            part(home.path(), "placed"),
            part(home.path(), "pending"),
        );
        let id = journal.begin(None, &kept).unwrap();
        journal.made(id, Some([1, u64::MAX, 3]));
        let id = journal.begin(None, &placed).unwrap();
        journal.made(id, Some([1, 5, 3]));
        journal.done(id);
        // Recorded, never created.
        journal.begin(None, &pending).unwrap();
        let id = journal
            .begin(Some("srv"), "/up/.f.0123abcd.carapace-part")
            .unwrap();
        journal.made(id, None);
        drop(journal);

        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        let found = journal.leftovers(None);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].path.as_str(), found[0].file),
            (kept.as_str(), Some([1, u64::MAX, 3]))
        );
        assert_eq!(journal.leftovers(Some("srv")).len(), 1);
        assert_eq!(journal.leftovers(Some("other")), []);
        assert!(!text(home.path()).contains("pending"));

        journal.done(found[0].id);
        journal.done(journal.leftovers(Some("srv"))[0].id);
        journal.settle(true);
        assert_eq!(text(home.path()), "");
    }

    #[test]
    fn only_paths_a_transfer_writes_are_recorded() {
        let journal = Journal::new(None);
        for path in [
            "/up/f",
            "/up/.f.0123abcd.carapace-old",
            "/up/.f.carapace-part",
            "/up/.f.1.carapace-part",
            "up/.f.0123abcd.carapace-part",
            "/up/../.f.0123abcd.carapace-part",
            "/up/.f.0123abcd.carapace-part/",
        ] {
            assert_eq!(journal.begin(Some("srv"), path), None, "{path}");
        }
        let long = format!("/{}/.f.0123abcd.carapace-part", "d".repeat(4096));
        assert_eq!(journal.begin(Some("srv"), &long), None);
        for path in [
            r"\\server\share\.f.0123abcd.carapace-part",
            "//server/share/.f.0123abcd.carapace-part",
            ".f.0123abcd.carapace-part",
        ] {
            assert_eq!(journal.begin(None, path), None, "{path}");
        }
    }

    #[test]
    fn damaged_and_oversized_files_are_rewritten() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(FILE);
        let created = now();
        let good = concat!(
            r#"{"op":"begin","id":7,"server":"srv","path":"/up/.f.0123abcd.carapace-part","created":CREATED}"#,
            "\n",
            r#"{"op":"made","id":7}"#,
            "\n",
            r#"{"op":"begin","id":8,"server":"srv","path":"/etc/passwd","created":CREATED}"#,
            "\n",
            r#"{"op":"made","id":8}"#,
        )
        .replace("CREATED", &created.to_string());
        let mut torn = b"\0\0\xff{]\n{\"op\":\"begin\",\"id\":1,\n".to_vec();
        torn.extend(good.as_bytes());
        std::fs::write(&path, &torn).unwrap();
        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        let found = journal.leftovers(Some("srv"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "/up/.f.0123abcd.carapace-part");
        assert!(!text(home.path()).contains("passwd"));
        drop(journal);

        let old = created - MAX_AGE.as_secs() - 60;
        std::fs::write(&path, good.replace(&created.to_string(), &old.to_string())).unwrap();
        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        assert_eq!(journal.leftovers(Some("srv")), []);
        drop(journal);

        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_BYTES + 1).unwrap();
        drop(file);
        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        assert!(
            journal
                .begin(Some("srv"), "/up/.g.0123abcd.carapace-part")
                .is_some()
        );
        assert!(text(home.path()).contains(".g."));
    }

    #[test]
    fn a_create_without_answer_is_looked_for_during_a_day() {
        let home = tempfile::tempdir().unwrap();
        let begin = |id: u64, name: &str, age: i64| {
            format!(
                r#"{{"op":"begin","id":{id},"server":"srv","path":"{}","created":{}}}"#,
                part_of(name),
                now().checked_add_signed(-age).unwrap()
            )
        };
        let day = i64::try_from(LATE.as_secs()).unwrap();
        // The last one has a field of a later version.
        let lines = [
            begin(1, "answered", 0),
            r#"{"op":"made","id":1}"#.into(),
            begin(2, "recent", day - 600),
            r#"{"op":"made","id":2,"unanswered":true}"#.into(),
            begin(3, "old", day + 600),
            r#"{"op":"made","id":3,"unanswered":true}"#.into(),
            begin(4, "ahead", -600),
            r#"{"op":"made","id":4,"unanswered":true}"#.into(),
            begin(5, "later", 0),
            r#"{"op":"made","id":5,"later":true}"#.into(),
        ];
        std::fs::write(home.path().join(FILE), lines.join("\n")).unwrap();
        // Through a second file, which the first journal writes.
        for _ in 0..2 {
            let journal = Journal::new(Some(home.path()));
            assert!(journal.open());
            assert_eq!(journal.leftovers(Some("srv")).len(), 5);
        }

        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        let id = journal.begin(Some("srv"), &part_of("new")).unwrap();
        journal.maybe_made(id);
        for _ in 0..2 {
            for left in journal.leftovers(Some("srv")) {
                journal.missing(left.id);
            }
            let paths: Vec<_> = journal
                .leftovers(Some("srv"))
                .into_iter()
                .map(|l| l.path)
                .collect();
            assert_eq!(paths, [part_of("recent"), part_of("new")]);
        }
        drop(journal);
        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        let left = journal.leftovers(Some("srv"));
        assert_eq!(left.len(), 2);
        // Found and removed.
        left.iter().for_each(|l| journal.done(l.id));
        journal.settle(true);
        assert_eq!(text(home.path()), "");
    }

    fn part_of(name: &str) -> String {
        format!("/up/.{name}.0123abcd.carapace-part")
    }

    #[test]
    fn a_journal_that_cannot_be_written_stays_in_memory() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(FILE)).unwrap();
        std::fs::write(home.path().join(FILE).join("x"), b"x").unwrap();
        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        let id = journal
            .begin(Some("srv"), "/up/.f.0123abcd.carapace-part")
            .unwrap();
        journal.made(id, None);
        assert_eq!(journal.leftovers(Some("srv")).len(), 1);
    }

    #[test]
    fn one_instance_owns_the_file() {
        let home = tempfile::tempdir().unwrap();
        let first = Journal::new(Some(home.path()));
        assert!(first.open());
        let id = first
            .begin(Some("srv"), "/up/.f.0123abcd.carapace-part")
            .unwrap();
        first.made(id, None);

        let second = Journal::new(Some(home.path()));
        assert!(!second.open());
        assert_eq!(second.leftovers(Some("srv")), []);
        let id = second
            .begin(Some("srv"), "/up/.g.0123abcd.carapace-part")
            .unwrap();
        second.made(id, None);
        assert_eq!(second.leftovers(Some("srv")).len(), 1);
        assert!(!text(home.path()).contains(".g."));

        // It takes the file over once the first one is gone, with both sets of entries.
        drop(first);
        assert!(second.open());
        assert_eq!(second.leftovers(Some("srv")).len(), 2);
        assert!(text(home.path()).contains(".g."));
    }

    #[test]
    fn entries_are_capped_and_superseded() {
        let journal = Journal::new(None);
        for n in 0..MAX_ENTRIES + 10 {
            let id = journal
                .begin(Some("srv"), &format!("/up/.{n}.0123abcd.carapace-part"))
                .unwrap();
            journal.made(id, None);
        }
        let found = journal.leftovers(Some("srv"));
        assert_eq!(found.len(), MAX_ENTRIES);
        assert_eq!(found[0].path, "/up/.10.0123abcd.carapace-part");
        let id = journal
            .begin(Some("srv"), "/up/.10.0123abcd.carapace-part")
            .unwrap();
        journal.made(id, None);
        let found = journal.leftovers(Some("srv"));
        assert_eq!(found.len(), MAX_ENTRIES);
        assert_eq!(found[MAX_ENTRIES - 1].id, id);
    }

    #[test]
    fn a_long_job_keeps_the_file_short() {
        let home = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(home.path()));
        let kept = journal
            .begin(Some("srv"), "/up/.k.0123abcd.carapace-part")
            .unwrap();
        journal.made(kept, None);
        let path = part(home.path(), &"n".repeat(150));
        for _ in 0..5000 {
            let id = journal.begin(None, &path).unwrap();
            journal.made(id, Some([1, 2, 3]));
            journal.done(id);
        }
        assert!(std::fs::metadata(home.path().join(FILE)).unwrap().len() <= COMPACT + 4096);
        assert!(journal.holds(kept));
        drop(journal);
        let journal = Journal::new(Some(home.path()));
        assert!(journal.open());
        assert_eq!(journal.leftovers(Some("srv")).len(), 1);
    }

    #[test]
    fn finished_paths_go_while_a_leftover_stays() {
        let home = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(home.path()));
        let left = journal.begin(Some("srv"), "/up/.f.0123abcd.carapace-part");
        journal.made(left.unwrap(), None);
        let path = part(home.path(), "secret");
        let id = journal.begin(None, &path).unwrap();
        journal.made(id, Some([1, 2, 3]));
        journal.done(id);
        journal.settle(false);
        assert!(text(home.path()).contains("secret"));
        journal.settle(true);
        let kept = text(home.path());
        assert!(!kept.contains("secret") && kept.contains(".f."), "{kept}");
        let id = journal.begin(Some("srv"), "/up/.g.0123abcd.carapace-part");
        assert!(id.is_some() && text(home.path()).starts_with(&kept));
    }

    #[test]
    fn servers_are_told_apart_by_key_address_and_user() {
        let of = |fingerprint: &str, endpoint: &str| {
            server_key(&HostIdentity {
                fingerprint: fingerprint.into(),
                endpoint: endpoint.into(),
            })
        };
        let key = of("SHA256:a", "h:22:u").unwrap();
        assert_eq!(of("SHA256:a", "h:22:u").unwrap(), key);
        for (f, e) in [
            ("SHA256:b", "h:22:u"),
            ("SHA256:a", "h:23:u"),
            ("SHA256:a", "h:22:v"),
        ] {
            assert_ne!(of(f, e).unwrap(), key);
        }
        assert_eq!(of("", "h:22:u"), None);
    }
}
