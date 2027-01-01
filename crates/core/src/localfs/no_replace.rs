use std::io;
use std::path::Path;

/// Renames `from` to `to`, failing with `AlreadyExists` instead of replacing an existing `to`,
/// atomically where the OS offers it.
#[cfg(windows)]
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let wide = |p: &Path| -> Vec<u16> { long(p).as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // No MOVEFILE_REPLACE_EXISTING (and no copy fallback): an existing target fails the call.
    // SAFETY: both buffers are NUL-terminated UTF-16 that outlive the call.
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// A drive path near the 260 characters Windows takes otherwise gets the `\\?\` prefix, as the
/// standard library does for its own calls. The prefix also turns off the clean-up Windows does
/// on a plain path (`/`, a dot at the end of a folder name), so that is done first.
#[cfg(windows)]
fn long(path: &Path) -> std::borrow::Cow<'_, Path> {
    use std::path::{Component, PathBuf, Prefix};
    const NEAR_MAX_PATH: usize = 240;

    let on_drive = |p: &Path| {
        matches!(
            p.components().next(),
            Some(Component::Prefix(c)) if matches!(c.kind(), Prefix::Disk(_))
        ) && p.is_absolute()
    };
    if path.as_os_str().len() < NEAR_MAX_PATH || !on_drive(path) {
        return path.into();
    }
    match std::path::absolute(path) {
        Ok(full) if on_drive(&full) => {
            let mut out = std::ffi::OsString::from(r"\\?\");
            out.push(full);
            PathBuf::from(out).into()
        }
        _ => path.into(),
    }
}

#[cfg(unix)]
fn c_path(p: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

#[cfg(target_os = "linux")]
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let (f, t) = (c_path(from)?, c_path(to)?);
    // SAFETY: both pointers are valid NUL-terminated strings for the duration of the call.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        // Kernel or filesystem without RENAME_NOREPLACE.
        Some(libc::EINVAL) | Some(libc::ENOSYS) => check_then_rename(from, to),
        _ => Err(err),
    }
}

#[cfg(target_os = "macos")]
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let (f, t) = (c_path(from)?, c_path(to)?);
    // SAFETY: both pointers are valid NUL-terminated strings for the duration of the call.
    let rc = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::ENOTSUP) | Some(libc::EINVAL) => check_then_rename(from, to),
        _ => Err(err),
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    check_then_rename(from, to)
}

/// Fallback with a race window between the check and the rename.
#[cfg(unix)]
fn check_then_rename(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

#[cfg(all(test, windows))]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn a_long_path_names_what_the_other_calls_name() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let long = "n".repeat(240 - root.len().min(200));
        for folder in ["dot.", "space ", "both. ", "plain"] {
            // With `/` too, which the prefix turns into a character of the name.
            let dir = PathBuf::from(format!("{root}/{folder}/{long}"));
            // Windows drops a space at the end of a path, not one inside it: such a folder can
            // only be created through the prefix, and is then reached by every call.
            let full = std::path::absolute(&dir).unwrap();
            fs::create_dir_all(format!(r"\\?\{}", full.display())).unwrap();
            let (from, to) = (dir.join("from"), dir.join("to"));
            assert!(from.as_os_str().len() > 240);
            fs::write(&from, b"new").unwrap();
            rename(&from, &to).unwrap();
            assert_eq!(fs::read(&to).unwrap(), b"new", "{folder:?}");
            assert!(!from.exists());

            fs::write(&from, b"other").unwrap();
            let e = rename(&from, &to).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{folder:?}");
            assert_eq!(fs::read(&to).unwrap(), b"new");
        }
    }
}
