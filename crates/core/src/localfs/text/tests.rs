use super::*;
use crate::sftp::{Eol, LineEnding};

fn path_of(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn save<'a>(path: &'a str, text: &'a str, expected: Option<&'a str>) -> WriteText<'a> {
    WriteText {
        path,
        text,
        expected,
        expected_target: None,
        eol: Eol::Lf,
        bom: false,
    }
}

#[test]
fn reads_text_with_its_line_ending_and_bom() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.conf");
    fs::write(&file, b"\xEF\xBB\xBFone\r\ntwo\r\n").unwrap();
    let read = read_text(&path_of(&file)).unwrap();
    assert_eq!(read.text, "one\ntwo\n");
    assert_eq!(read.line_ending, LineEnding::Crlf);
    assert!(read.bom);
    assert!(read.writable);
    assert_eq!(read.size, 13);
    assert_eq!(read.target, None);
}

#[test]
fn refuses_binary_large_missing_and_directories() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("b.bin");
    fs::write(&bin, b"a\0b").unwrap();
    assert_eq!(read_text(&path_of(&bin)).unwrap_err().code(), "not_text");
    let big = dir.path().join("big.txt");
    fs::write(&big, vec![b'a'; MAX_TEXT_BYTES + 1]).unwrap();
    assert_eq!(read_text(&path_of(&big)).unwrap_err().code(), "too_large");
    let gone = dir.path().join("gone.txt");
    assert_eq!(read_text(&path_of(&gone)).unwrap_err().code(), "not_found");
    assert_eq!(
        read_text(&path_of(dir.path())).unwrap_err().code(),
        "invalid_input"
    );
    assert_eq!(read_text("").unwrap_err().code(), "invalid_input");
    assert_eq!(
        read_text("relative.txt").unwrap_err().code(),
        "invalid_input"
    );
}

#[test]
fn saves_with_the_version_check_and_keeps_line_endings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.conf");
    fs::write(&file, b"one\r\n").unwrap();
    let path = path_of(&file);
    let read = read_text(&path).unwrap();
    let saved = write_text(WriteText {
        eol: Eol::Crlf,
        ..save(&path, "one\ntwo\n", Some(&read.version))
    })
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"one\r\ntwo\r\n");
    assert_eq!(saved.size, 10);
    assert_eq!(read_text(&path).unwrap().version, saved.version);

    // Saving again from the first read is a conflict: the file changed since.
    let err = write_text(save(&path, "x", Some(&read.version))).unwrap_err();
    assert_eq!(err, FsError::Changed(path.clone()));
    assert_eq!(fs::read(&file).unwrap(), b"one\r\ntwo\r\n");

    // Without a version the save overwrites.
    write_text(save(&path, "x", None)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"x");
    let leftovers: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "no temp file is left behind");
}

#[test]
fn a_deleted_file_is_a_conflict_until_forced() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    fs::write(&file, b"a").unwrap();
    let path = path_of(&file);
    let read = read_text(&path).unwrap();
    fs::remove_file(&file).unwrap();
    assert_eq!(
        write_text(save(&path, "b", Some(&read.version))).unwrap_err(),
        FsError::Deleted(path.clone())
    );
    write_text(save(&path, "b", None)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"b");
}

#[test]
fn an_invalid_version_is_invalid_input() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    fs::write(&file, b"a").unwrap();
    let err = write_text(save(&path_of(&file), "b", Some("v1:x"))).unwrap_err();
    assert_eq!(err.code(), "invalid_input");
}

#[test]
fn a_read_only_file_is_reported_and_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ro.txt");
    fs::write(&file, b"a").unwrap();
    let mut perms = fs::metadata(&file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&file, perms.clone()).unwrap();
    let path = path_of(&file);
    let read = read_text(&path).unwrap();
    assert!(!read.writable);
    assert_eq!(
        write_text(save(&path, "b", Some(&read.version)))
            .unwrap_err()
            .code(),
        "permission_denied"
    );
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&file, perms).unwrap();
}

#[cfg(unix)]
#[test]
fn a_save_keeps_the_mode_and_writes_through_a_link() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.conf");
    fs::write(&real, b"a").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.path().join("link.conf");
    symlink(&real, &link).unwrap();
    let path = path_of(&link);
    let read = read_text(&path).unwrap();
    let real_shown = path_of(&fsutil::canonical(&real).unwrap());
    assert_eq!(read.target.as_deref(), Some(real_shown.as_str()));
    write_text(save(&path, "b", Some(&read.version))).unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&real).unwrap(), b"b");
    assert_eq!(
        fs::metadata(&real).unwrap().permissions().mode() & 0o777,
        0o640
    );

    // The link now points elsewhere: the saved version names the old target.
    let other = dir.path().join("other.conf");
    fs::write(&other, b"b").unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&other, &link).unwrap();
    let again = read_text(&path_of(&real)).unwrap();
    let err = write_text(save(&path, "c", Some(&again.version))).unwrap_err();
    assert_eq!(err, FsError::Retargeted(path.clone()));
    let forced = WriteText {
        expected_target: Some(&real_shown),
        ..save(&path, "c", None)
    };
    assert_eq!(
        write_text(forced).unwrap_err(),
        FsError::Retargeted(path.clone())
    );
}

#[test]
fn interrupted_is_an_io_error() {
    assert_eq!(interrupted().code(), "io");
}
