//! The built-in editor on local files: the same contract as the remote editor (LF text, line
//! ending and BOM reported, version token checked on save, links saved through their target).
//! File contents never reach errors or logs.

use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::ops::{fail, is_link};
use super::path::{display, resolve};
use crate::files::FsError;
use crate::fsutil;
use crate::sftp::text::{self, MAX_TEXT_BYTES};
use crate::sftp::{Saved, TextFile, Version, WriteText};

/// A blocking local call that never finished (the runtime went away).
pub fn interrupted() -> FsError {
    FsError::Other {
        code: "io",
        text: crate::text!(
            "errors.local.interrupted",
            "the file operation was interrupted"
        ),
    }
}

fn required() -> FsError {
    FsError::invalid(crate::text!(
        "errors.files.pathRequired",
        "path is required"
    ))
}

fn not_regular(path: &str) -> FsError {
    FsError::invalid(crate::text!(
        "errors.files.notRegular",
        "{path} is not a regular file",
        path = path
    ))
}

/// The opened path, and the file it reaches when it is a link.
struct Place {
    shown: String,
    real: PathBuf,
    real_shown: String,
    link: bool,
}

fn place(raw: &str) -> Result<Place, FsError> {
    let path = resolve(raw)?.ok_or_else(required)?;
    let shown = display(&path)?;
    let meta = fs::symlink_metadata(&path).map_err(|e| fail(e, &path))?;
    let link = is_link(&meta);
    let real = if link {
        let real = fsutil::canonical(&path).map_err(|e| fail(e, &path))?;
        if !fsutil::is_local_path(&real) {
            return Err(not_regular(&shown));
        }
        real
    } else {
        path
    };
    let real_shown = display(&real)?;
    Ok(Place {
        shown,
        real,
        real_shown,
        link,
    })
}

fn mtime(meta: &Metadata) -> Option<u32> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u32::try_from(d.as_secs()).ok())
}

fn read_capped(real: &Path, shown: &str) -> Result<(Vec<u8>, Metadata), FsError> {
    let file = fsutil::open_regular(real, true).map_err(|e| match e.kind() {
        ErrorKind::InvalidInput => not_regular(shown),
        _ => fail(e, Path::new(shown)),
    })?;
    let meta = file.metadata().map_err(|e| fail(e, Path::new(shown)))?;
    if meta.len() > MAX_TEXT_BYTES as u64 {
        return Err(FsError::TooLarge(shown.into()));
    }
    let mut data = Vec::new();
    io::Read::read_to_end(
        &mut io::Read::take(&file, MAX_TEXT_BYTES as u64 + 1),
        &mut data,
    )
    .map_err(|e| fail(e, Path::new(shown)))?;
    if data.len() > MAX_TEXT_BYTES {
        return Err(FsError::TooLarge(shown.into()));
    }
    Ok((data, meta))
}

pub fn read_text(raw: &str) -> Result<TextFile, FsError> {
    let p = place(raw)?;
    let (data, meta) = read_capped(&p.real, &p.shown)?;
    let decoded = text::decode(&data).ok_or_else(|| FsError::NotText(p.shown.clone()))?;
    Ok(TextFile {
        text: decoded.text,
        size: data.len() as u64,
        writable: !meta.permissions().readonly(),
        version: Version::of(&data, mtime(&meta), &p.real_shown).token(),
        line_ending: decoded.line_ending,
        bom: decoded.bom,
        target: p.link.then_some(p.real_shown),
    })
}

/// Fails unless the file still holds `expected`, read from the same place.
fn check_unchanged(p: &Place, expected: &str) -> Result<(), FsError> {
    let expected = Version::parse(expected).ok_or_else(|| {
        FsError::invalid(crate::text!(
            "errors.files.versionInvalid",
            "expectedVersion is invalid"
        ))
    })?;
    if expected.place != Version::place_of(&p.real_shown) {
        return Err(FsError::Retargeted(p.shown.clone()));
    }
    let (data, meta) = match read_capped(&p.real, &p.shown) {
        Ok(read) => read,
        Err(FsError::NotFound(_)) => return Err(FsError::Deleted(p.shown.clone())),
        Err(FsError::TooLarge(_)) => return Err(FsError::Changed(p.shown.clone())),
        Err(e) => return Err(e),
    };
    if Version::of(&data, mtime(&meta), &p.real_shown).hash != expected.hash {
        return Err(FsError::Changed(p.shown.clone()));
    }
    Ok(())
}

/// The place a save writes: the link's target when the opened path is a link, else the path
/// itself, which may not exist yet (a forced save after a delete).
fn save_place(raw: &str) -> Result<Place, FsError> {
    match place(raw) {
        Err(FsError::NotFound(_)) => {
            let path = resolve(raw)?.ok_or_else(required)?;
            let shown = display(&path)?;
            Ok(Place {
                real_shown: shown.clone(),
                shown,
                real: path,
                link: false,
            })
        }
        other => other,
    }
}

/// Gives the replacement the old file's mode (Unix); on Windows the temp was created owner-only
/// only when the old file was, and otherwise inherits the folder's permissions.
fn keep_mode(old: Option<&Metadata>) -> impl FnOnce(&File) -> io::Result<()> + '_ {
    move |temp| {
        #[cfg(unix)]
        if let Some(old) = old {
            use std::os::unix::fs::PermissionsExt;
            let mode = old.permissions().mode() & 0o777;
            temp.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = (old, temp);
        Ok(())
    }
}

fn owner_only(real: &Path) -> bool {
    #[cfg(windows)]
    {
        File::open(real)
            .and_then(|f| fsutil::readable_by_others(&f))
            .map_or(true, |others| !others)
    }
    #[cfg(not(windows))]
    {
        let _ = real;
        true
    }
}

pub fn write_text(req: WriteText<'_>) -> Result<Saved, FsError> {
    let p = save_place(req.path)?;
    if let Some(expected) = req.expected {
        check_unchanged(&p, expected)?;
    } else if let Some(target) = req.expected_target
        && target != p.real_shown
    {
        return Err(FsError::Retargeted(p.shown.clone()));
    }
    let old = match fs::metadata(&p.real) {
        Ok(meta) if !meta.is_file() => return Err(not_regular(&p.shown)),
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(fail(e, Path::new(&p.shown))),
    };
    if old.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(FsError::PermissionDenied(p.shown.clone()));
    }
    let data = text::encode(req.text, req.eol, req.bom);
    if data.len() > MAX_TEXT_BYTES {
        return Err(FsError::TooLarge(p.shown.clone()));
    }
    let (dir, name) = match (p.real.parent(), p.real.file_name().and_then(|n| n.to_str())) {
        (Some(dir), Some(name)) => (dir, name),
        _ => return Err(not_regular(&p.shown)),
    };
    let only_me = old.is_none() || owner_only(&p.real);
    fsutil::write_replace_with(dir, name, &data, only_me, keep_mode(old.as_ref()))
        .map_err(|e| fail(e, Path::new(&p.shown)))?;
    let written = fs::metadata(&p.real).map_err(|e| fail(e, Path::new(&p.shown)))?;
    Ok(Saved {
        version: Version::of(&data, mtime(&written), &p.real_shown).token(),
        size: data.len() as u64,
    })
}

#[cfg(test)]
mod tests;
