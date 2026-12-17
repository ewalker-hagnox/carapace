//! Checks of the key dialogs' fields as typed. The core checks everything again.

use carapace_core::keys::KeyType;
use gpui_kit::SharedString;

use crate::i18n::{t, tf};

pub const KEY_NAME_MAX: usize = 64;
pub const FILE_NAME_MAX: usize = 64;
pub const COMMENT_MAX: usize = 255;
pub const PASSPHRASE_MAX: usize = 1024;

type Check = Result<(), SharedString>;

pub fn default_name(kind: KeyType) -> &'static str {
    match kind {
        KeyType::Ed25519 => "id_ed25519",
        KeyType::Rsa4096 => "id_rsa",
    }
}

/// Unique among `names` ignoring case, except `own` (the key being renamed).
pub fn key_name(value: &str, names: &[String], own: Option<&str>) -> Check {
    let value = value.trim();
    if value.is_empty() {
        return Err(t("keys.validation.nameRequired", "Name is required"));
    }
    if value.chars().count() > KEY_NAME_MAX {
        return Err(tf(
            "keys.validation.nameMax",
            "Name must be at most {max} characters",
            &[("max", &KEY_NAME_MAX.to_string())],
        ));
    }
    let lower = value.to_lowercase();
    let own = own.map(str::to_lowercase);
    let taken = names
        .iter()
        .map(|n| n.to_lowercase())
        .any(|n| n == lower && Some(&n) != own.as_ref());
    if taken {
        return Err(t(
            "keys.validation.nameTaken",
            "A key with this name already exists",
        ));
    }
    Ok(())
}

fn file_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')
}

pub fn file_name(value: &str) -> Check {
    if value.is_empty() {
        return Err(t(
            "keys.validation.fileNameRequired",
            "File name is required",
        ));
    }
    if value.chars().count() > FILE_NAME_MAX {
        return Err(tf(
            "keys.validation.fileNameMax",
            "File name must be at most {max} characters",
            &[("max", &FILE_NAME_MAX.to_string())],
        ));
    }
    if value.starts_with('.') {
        return Err(t(
            "keys.validation.fileNameDot",
            "File name must not start with \".\"",
        ));
    }
    if !value.chars().all(file_name_char) {
        return Err(t(
            "keys.validation.fileNameChars",
            "File name may only contain letters, digits, \".\", \"_\" and \"-\"",
        ));
    }
    Ok(())
}

/// The file name a key name maps to; may still be invalid (empty).
pub fn file_name_for(name: &str) -> String {
    let mut out = String::new();
    let mut replaced = false;
    for c in name.trim().chars() {
        if file_name_char(c) {
            out.push(c);
            replaced = false;
        } else if !replaced {
            out.push('-');
            replaced = true;
        }
    }
    out.trim_start_matches('.')
        .chars()
        .take(FILE_NAME_MAX)
        .collect()
}

pub fn comment(value: &str) -> Check {
    if value.chars().count() > COMMENT_MAX {
        return Err(tf(
            "keys.validation.commentMax",
            "Comment must be at most {max} characters",
            &[("max", &COMMENT_MAX.to_string())],
        ));
    }
    if value.chars().any(|c| c < ' ' || c == '\u{7f}') {
        return Err(t(
            "keys.validation.commentLine",
            "Comment must be a single line",
        ));
    }
    Ok(())
}

/// Optional; never trimmed or echoed.
pub fn passphrase(value: &str) -> Check {
    if value.chars().count() > PASSPHRASE_MAX {
        return Err(tf(
            "keys.validation.passphraseMax",
            "Passphrase must be at most {max} characters",
            &[("max", &PASSPHRASE_MAX.to_string())],
        ));
    }
    Ok(())
}

pub fn confirm(value: &str, passphrase: &str) -> Check {
    if value == passphrase {
        Ok(())
    } else {
        Err(t("keys.validation.mismatch", "Passphrases do not match"))
    }
}

fn is_absolute(value: &str) -> bool {
    let b = value.as_bytes();
    value.starts_with('/')
        || value.starts_with("~/")
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

pub fn key_file_path(value: &str) -> Check {
    let value = value.trim();
    if value.is_empty() {
        return Err(t("keys.validation.pathRequired", "Path is required"));
    }
    if value.starts_with("\\\\") {
        return Err(t(
            "keys.validation.networkPath",
            "Network paths are not supported",
        ));
    }
    if !is_absolute(value) {
        return Err(t(
            "keys.validation.pathAbsolute",
            "Use an absolute path or one starting with ~/",
        ));
    }
    Ok(())
}

pub fn key_folder(value: &str) -> Check {
    let value = value.trim();
    if value.is_empty() {
        return Err(t(
            "keys.validation.folderRequired",
            "Choose a folder for the key.",
        ));
    }
    if !is_absolute(value) || value.starts_with("\\\\") {
        return Err(t(
            "keys.validation.folderAbsolute",
            "Use a full path, or one starting with ~/.",
        ));
    }
    Ok(())
}

/// The last component of a path typed with either separator.
pub fn base_name(path: &str) -> &str {
    path.trim().rsplit(['/', '\\']).next().unwrap_or_default()
}

/// Case-insensitive for Windows paths, which contain a backslash; trailing separators ignored.
pub fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_owned();
    if a.contains('\\') || b.contains('\\') {
        norm(a).to_lowercase() == norm(b).to_lowercase()
    } else {
        norm(a) == norm(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_ignoring_case_except_the_renamed_key() {
        let names = vec!["Work".to_owned(), "Deploy".to_owned()];
        assert!(key_name(" ", &names, None).is_err());
        assert!(key_name(&"x".repeat(65), &names, None).is_err());
        assert!(key_name("work", &names, None).is_err());
        assert!(key_name("WORK", &names, Some("Work")).is_ok());
        assert!(key_name("deploy", &names, Some("Work")).is_err());
        assert!(key_name("Other", &names, None).is_ok());
    }

    #[test]
    fn file_names_follow_the_core_rules() {
        assert!(file_name("").is_err());
        assert!(file_name(".hidden").is_err());
        assert!(file_name("a b").is_err());
        assert!(file_name(&"a".repeat(65)).is_err());
        assert!(file_name("id_ed25519-work.2").is_ok());
        assert_eq!(file_name_for(" My key!! v2 "), "My-key-v2");
        assert_eq!(file_name_for("..dots"), "dots");
        assert_eq!(file_name_for(""), "");
    }

    #[test]
    fn comments_are_one_bounded_line() {
        assert!(comment("").is_ok());
        assert!(comment("user@host").is_ok());
        assert!(comment("a\nb").is_err());
        assert!(comment(&"c".repeat(256)).is_err());
    }

    #[test]
    fn passphrases_are_bounded_and_must_match() {
        assert!(passphrase(&"p".repeat(1024)).is_ok());
        assert!(passphrase(&"p".repeat(1025)).is_err());
        assert!(confirm("a", "a").is_ok());
        assert!(confirm("a", "b").is_err());
    }

    #[test]
    fn paths_are_absolute_and_local() {
        assert!(key_file_path("").is_err());
        assert!(key_file_path("relative/id").is_err());
        assert!(key_file_path("\\\\server\\share\\id").is_err());
        assert!(key_file_path("~/.ssh/id_ed25519").is_ok());
        assert!(key_file_path("C:\\Users\\me\\id").is_ok());
        assert!(key_file_path("/home/me/id").is_ok());
        assert!(key_folder("\\\\server\\share").is_err());
        assert!(key_folder("keys").is_err());
        assert!(key_folder("D:/keys").is_ok());
    }

    #[test]
    fn base_names_and_path_comparison() {
        assert_eq!(base_name("C:\\a\\id_rsa"), "id_rsa");
        assert_eq!(base_name("~/.ssh/id_ed25519 "), "id_ed25519");
        assert!(same_path("C:\\Keys\\", "c:\\keys"));
        assert!(!same_path("/home/A", "/home/a"));
        assert!(same_path("/home/a/", "/home/a"));
    }
}
