//! Path helpers for the panes. Remote paths are POSIX; local ones are POSIX or a Windows drive
//! path. The local `""` path is the list of roots (drives on Windows).

use gpui_kit::SharedString;

use crate::i18n::{t, tf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Local,
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

/// `C:` and the rest of the path after `C:\` (or `C:/`), when `path` starts with a drive.
fn drive(path: &str) -> Option<(&str, &str)> {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let rest = &path[2..];
        if rest.is_empty() {
            return Some((&path[..2], rest));
        }
        rest.strip_prefix(['\\', '/'])
            .map(|rest| (&path[..2], rest))
    } else {
        None
    }
}

pub fn roots_label() -> SharedString {
    t("files.pane.computer", "Computer")
}

pub fn crumbs(path: &str, side: Side) -> Vec<Crumb> {
    if side == Side::Local
        && let Some((letter, rest)) = drive(path)
    {
        let root = format!("{letter}\\");
        let mut result = vec![
            Crumb {
                label: roots_label().to_string(),
                path: String::new(),
            },
            Crumb {
                label: letter.to_owned(),
                path: root.clone(),
            },
        ];
        let mut current = root;
        for part in rest.split(['\\', '/']).filter(|p| !p.is_empty()) {
            if !current.ends_with('\\') {
                current.push('\\');
            }
            current.push_str(part);
            result.push(Crumb {
                label: part.to_owned(),
                path: current.clone(),
            });
        }
        return result;
    }
    if path.is_empty() {
        return if side == Side::Local {
            vec![Crumb {
                label: roots_label().to_string(),
                path: String::new(),
            }]
        } else {
            Vec::new()
        };
    }
    let mut result = vec![Crumb {
        label: "/".into(),
        path: "/".into(),
    }];
    let mut current = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        current.push('/');
        current.push_str(part);
        result.push(Crumb {
            label: part.to_owned(),
            path: current.clone(),
        });
    }
    result
}

/// `name` inside `dir`: `\` under a local drive, else `/`.
pub fn child_path(dir: &str, name: &str, side: Side) -> String {
    let separator = if side == Side::Local && drive(dir).is_some() {
        '\\'
    } else {
        '/'
    };
    if dir.ends_with(separator) {
        format!("{dir}{name}")
    } else {
        format!("{dir}{separator}{name}")
    }
}

/// The listing's parent, or the roots listing above a local drive root.
pub fn up_target(path: &str, parent: Option<&str>, side: Side) -> Option<String> {
    match parent {
        Some(parent) => Some(parent.to_owned()),
        None if side == Side::Local && drive(path).is_some() => Some(String::new()),
        None => None,
    }
}

/// The last component of a local or remote path.
pub fn file_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(path)
}

const MAX_NAME_BYTES: usize = 255;

/// The rules the backend applies, checked before asking it: 1..=255 bytes, no separator, not
/// `.` or `..`, no control characters. Platform rules (reserved Windows names) stay with the
/// backend, whose message is shown when it refuses.
pub fn validate_name(name: &str, side: Side) -> Result<(), SharedString> {
    if name.is_empty() {
        return Err(t("files.name.required", "Name is required"));
    }
    if name == "." || name == ".." {
        return Err(t("files.name.reserved", "This name is reserved"));
    }
    let separator = match side {
        Side::Local => name.contains(['/', '\\']),
        Side::Remote => name.contains('/'),
    };
    if separator {
        return Err(match side {
            Side::Local => t(
                "files.name.noSlashOrBackslash",
                "Name must not contain / or \\",
            ),
            Side::Remote => t("files.name.noSlash", "Name must not contain /"),
        });
    }
    if name.chars().any(char::is_control) {
        return Err(t(
            "files.name.noControl",
            "Name must not contain control characters",
        ));
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(tf(
            "files.name.tooLong",
            "Name must be at most {max} bytes",
            &[("max", &MAX_NAME_BYTES.to_string())],
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(crumbs: &[Crumb]) -> Vec<&str> {
        crumbs.iter().map(|c| c.path.as_str()).collect()
    }

    #[test]
    fn remote_crumbs_start_at_the_root() {
        let c = crumbs("/home/user/docs", Side::Remote);
        assert_eq!(paths(&c), ["/", "/home", "/home/user", "/home/user/docs"]);
        assert_eq!(c[2].label, "user");
        assert!(crumbs("", Side::Remote).is_empty());
        assert_eq!(paths(&crumbs("/", Side::Remote)), ["/"]);
    }

    #[test]
    fn local_drive_crumbs_start_at_the_roots_listing() {
        let c = crumbs("C:\\Users\\me", Side::Local);
        assert_eq!(paths(&c), ["", "C:\\", "C:\\Users", "C:\\Users\\me"]);
        assert_eq!(c[1].label, "C:");
        assert_eq!(paths(&crumbs("D:\\", Side::Local)), ["", "D:\\"]);
        assert_eq!(paths(&crumbs("", Side::Local)), [""]);
        assert_eq!(
            paths(&crumbs("/home/me", Side::Local)),
            ["/", "/home", "/home/me"]
        );
    }

    #[test]
    fn child_paths_use_the_side_separator() {
        assert_eq!(child_path("C:\\", "a", Side::Local), "C:\\a");
        assert_eq!(child_path("C:\\x", "a", Side::Local), "C:\\x\\a");
        assert_eq!(child_path("/", "a", Side::Remote), "/a");
        assert_eq!(child_path("/x", "a", Side::Remote), "/x/a");
        assert_eq!(child_path("/x", "a", Side::Local), "/x/a");
    }

    #[test]
    fn up_goes_to_the_roots_above_a_drive() {
        assert_eq!(up_target("C:\\", None, Side::Local), Some(String::new()));
        assert_eq!(up_target("/", None, Side::Remote), None);
        assert_eq!(up_target("/", None, Side::Local), None);
        assert_eq!(
            up_target("/a/b", Some("/a"), Side::Remote).as_deref(),
            Some("/a")
        );
    }

    #[test]
    fn names_follow_the_backend_rules() {
        assert!(validate_name("ok.txt", Side::Remote).is_ok());
        assert!(validate_name("", Side::Remote).is_err());
        assert!(validate_name("..", Side::Local).is_err());
        assert!(validate_name("a/b", Side::Remote).is_err());
        assert!(validate_name("a\\b", Side::Remote).is_ok());
        assert!(validate_name("a\\b", Side::Local).is_err());
        assert!(validate_name("a\u{7}", Side::Local).is_err());
        assert!(validate_name(&"é".repeat(128), Side::Remote).is_err());
        assert!(validate_name(&"e".repeat(255), Side::Remote).is_ok());
    }
}
