use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use crate::external::reserved_stem;
use crate::fsutil;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Missing,
    File,
    Dir,
    /// The system does not let this user look at it.
    Denied,
    /// A device, a pipe, a path on another machine, or a path that cannot be inspected.
    Other,
}

/// The file system as the import sees it.
pub trait Files {
    /// Follows links. Never reaches another machine.
    fn kind(&self, path: &Path) -> FileKind;
    /// A regular file of at most `max` bytes, else `FileTooLarge`.
    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>>;
    /// Gives `entry` each name in `dir`, until it fails.
    fn list(&self, dir: &Path, entry: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()>;
}

/// The real file system.
#[derive(Debug, Clone, Copy)]
pub struct Disk;

fn not_local() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "not a local path")
}

fn is_local(path: &Path) -> bool {
    !(cfg!(windows) && names_device(path)) && fsutil::links_stay_local(path)
}

/// `~/.ssh/COM1` is a serial port on Windows; opening it can hang.
fn names_device(path: &Path) -> bool {
    path.components().any(|part| match part {
        Component::Normal(name) => name.to_str().is_some_and(reserved_stem),
        _ => false,
    })
}

impl Files for Disk {
    fn kind(&self, path: &Path) -> FileKind {
        if !is_local(path) {
            return FileKind::Other;
        }
        match fs::metadata(path) {
            Ok(m) if m.is_file() => FileKind::File,
            Ok(m) if m.is_dir() => FileKind::Dir,
            Ok(_) => FileKind::Other,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                FileKind::Missing
            }
            Err(e) if e.kind() == ErrorKind::PermissionDenied => FileKind::Denied,
            Err(_) => FileKind::Other,
        }
    }

    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
        if !is_local(path) {
            return Err(not_local());
        }
        fsutil::read_regular_capped(path, max, true).map(|bytes| bytes.to_vec())
    }

    fn list(&self, dir: &Path, entry: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()> {
        if !is_local(dir) {
            return Err(not_local());
        }
        for found in fs::read_dir(dir)? {
            let name = found?.file_name();
            entry(name.into_string().map_err(|_| ErrorKind::InvalidData)?)?;
        }
        Ok(())
    }
}

/// What the import takes from this computer.
pub struct Machine<'a> {
    pub home: PathBuf,
    /// The user name `ssh` falls back to.
    pub user: String,
    /// The config `ssh` reads after the one of the user. Its relative includes are next to it.
    pub system_config: Option<PathBuf>,
    pub files: &'a dyn Files,
}

fn system_config() -> PathBuf {
    if cfg!(windows) {
        let data = std::env::var_os("ProgramData").map(PathBuf::from);
        data.filter(|p| p.is_absolute())
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join("ssh")
            .join("ssh_config")
    } else {
        PathBuf::from("/etc/ssh/ssh_config")
    }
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
            system_config: Some(system_config()),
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
        super::visible(&match path.strip_prefix(&self.home) {
            Ok(rest) => {
                let rest = rest.to_string_lossy();
                format!("~/{}", rest.replace(std::path::MAIN_SEPARATOR, "/"))
            }
            Err(_) => path.to_string_lossy().into_owned(),
        })
    }
}
