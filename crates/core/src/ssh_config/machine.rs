use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::fsutil;

/// More entries than this in a directory named by an `Include` glob is refused.
const MAX_DIR_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Missing,
    File,
    Dir,
    /// A device, a pipe, a path on another machine, or a path that cannot be inspected.
    Other,
}

/// The file system as the import sees it.
pub trait Files {
    /// Follows links. Never reaches another machine.
    fn kind(&self, path: &Path) -> FileKind;
    /// A regular file of at most `max` bytes, else `FileTooLarge`.
    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>>;
    fn list(&self, dir: &Path) -> io::Result<Vec<String>>;
}

/// The real file system.
#[derive(Debug, Clone, Copy)]
pub struct Disk;

fn not_local() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "not a local path")
}

impl Files for Disk {
    fn kind(&self, path: &Path) -> FileKind {
        if !fsutil::links_stay_local(path) {
            return FileKind::Other;
        }
        match fs::metadata(path) {
            Ok(m) if m.is_file() => FileKind::File,
            Ok(m) if m.is_dir() => FileKind::Dir,
            Ok(_) => FileKind::Other,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                FileKind::Missing
            }
            Err(_) => FileKind::Other,
        }
    }

    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
        if !fsutil::links_stay_local(path) {
            return Err(not_local());
        }
        fsutil::read_regular_capped(path, max, true).map(|bytes| bytes.to_vec())
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        if !fsutil::links_stay_local(dir) {
            return Err(not_local());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(dir)? {
            if out.len() >= MAX_DIR_ENTRIES {
                return Err(ErrorKind::FileTooLarge.into());
            }
            let name = entry?.file_name();
            out.push(name.into_string().map_err(|_| ErrorKind::InvalidData)?);
        }
        Ok(out)
    }
}

/// What the import takes from this computer.
pub struct Machine<'a> {
    pub home: PathBuf,
    /// The user name `ssh` falls back to.
    pub user: String,
    pub files: &'a dyn Files,
}

impl Machine<'static> {
    /// `None` without a home directory.
    pub fn system() -> Option<Self> {
        let user = if cfg!(windows) {
            // The ssh of Windows sends the account name in lower case.
            std::env::var("USERNAME").map(|u| u.to_lowercase())
        } else {
            std::env::var("USER").or_else(|_| std::env::var("LOGNAME"))
        };
        Some(Self {
            home: std::env::home_dir()?,
            user: user.unwrap_or_default(),
            files: &Disk,
        })
    }
}

impl Machine<'_> {
    /// A key path (`~/...` or absolute) as a file.
    pub(super) fn locate(&self, path: &str) -> PathBuf {
        match path.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => PathBuf::from(path),
        }
    }

    /// `path` for display: `~/...` when it is under the home directory.
    pub(super) fn show(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => {
                let rest = rest.to_string_lossy();
                format!("~/{}", rest.replace(std::path::MAIN_SEPARATOR, "/"))
            }
            Err(_) => path.to_string_lossy().into_owned(),
        }
    }
}
