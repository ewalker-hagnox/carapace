use uuid::Uuid;

const TEMP_SUFFIX: &str = ".carapace-part";
/// Left by a replace on servers without `posix-rename` (see `sftp` `rename_replace`).
const BACKUP_SUFFIX: &str = ".carapace-old";

/// Longest file name, in bytes.
const MAX_NAME: usize = 255;
/// Hex digits of the random part of a temp name.
const TOKEN: usize = 8;

/// Sibling a file is written to before it is renamed onto `name`:
/// `.{name}.{random}.carapace-part`. The random part makes the path name one file only: nobody
/// else creates it, not even another copy to the same destination. A long name is cut, so that
/// every name a file can have fits.
pub fn temp_name(name: &str) -> String {
    let room = MAX_NAME - TEMP_SUFFIX.len() - TOKEN - 2;
    let end = (0..=room.min(name.len()))
        .rev()
        .find(|i| name.is_char_boundary(*i))
        .unwrap_or(0);
    let kept = &name[..end];
    let random = Uuid::new_v4().simple().to_string();
    format!(".{kept}.{}{TEMP_SUFFIX}", &random[..TOKEN])
}

/// Our own temporary and backup files, never transferred.
pub fn is_temp(name: &str) -> bool {
    name.starts_with('.') && (name.ends_with(TEMP_SUFFIX) || name.ends_with(BACKUP_SUFFIX))
}

/// Whether `name` is one `temp_name` gives. Backups are not, as one holds the replaced file, and
/// neither are the temporary files of other writers, whose names can be guessed.
pub fn is_part(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|n| n.strip_suffix(TEMP_SUFFIX))
        .and_then(|n| n.rsplit_once('.'))
        .is_some_and(|(name, random)| {
            !name.is_empty()
                && random.len() == TOKEN
                && random
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// `name (n).ext` for files, `name (n)` for directories. A leading dot is not an extension
/// separator (`.bashrc (1)`).
pub fn numbered(name: &str, n: u32, is_dir: bool) -> String {
    let split = if is_dir {
        None
    } else {
        name.rfind('.').filter(|&i| i > 0)
    };
    match split {
        Some(i) => format!("{} ({n}){}", &name[..i], &name[i..]),
        None => format!("{name} ({n})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_before_the_extension() {
        assert_eq!(numbered("a.txt", 1, false), "a (1).txt");
        assert_eq!(numbered("a.tar.gz", 2, false), "a.tar (2).gz");
        assert_eq!(numbered(".bashrc", 1, false), ".bashrc (1)");
        assert_eq!(numbered("noext", 3, false), "noext (3)");
        assert_eq!(numbered("my.dir", 1, true), "my.dir (1)");
    }

    #[test]
    fn temp_names_are_hidden_siblings() {
        let temp = temp_name("a.txt");
        assert!(temp.starts_with(".a.txt.") && temp.ends_with(".carapace-part"));
        assert_ne!(temp, temp_name("a.txt"));
        assert!(is_temp(&temp) && is_part(&temp));
        assert!(is_temp(".a.txt.carapace-part"));
        assert!(is_temp(".a.txt.carapace-old"));
        assert!(!is_temp("a.txt"));
        for name in [
            ".a.txt.carapace-part",
            ".a.txt.1.carapace-part",
            ".a.txt.0123abcd.carapace-old",
            ".a.txt.0123ABCD.carapace-part",
            ".a.txt.0123abcde.carapace-part",
            "..0123abcd.carapace-part",
            "a.txt.0123abcd.carapace-part",
        ] {
            assert!(!is_part(name), "{name}");
        }
    }

    #[test]
    fn temp_names_of_long_names_fit() {
        for name in [
            "x".repeat(255),
            "\u{e9}".repeat(127),
            "\u{1f600}".repeat(63),
        ] {
            let temp = temp_name(&name);
            assert!(
                temp.len() <= MAX_NAME && temp.len() > MAX_NAME - 4,
                "{temp}"
            );
            assert!(is_part(&temp));
        }
        assert_eq!(temp_name(&"x".repeat(200)).len(), 200 + 24);
    }
}
