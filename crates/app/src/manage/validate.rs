//! Field checks of the edit forms, with the messages of the shared translation files. The core
//! checks again on save; these give the message next to the field before that.

use carapace_core::config::validate::{MAX_PLAIN_VALUE_CHARS, MAX_VARIABLES};
use carapace_core::secrets::MAX_SECRET_UTF16_UNITS;
use carapace_core::vars::{self, MAX_TEMPLATE_CHARS};
use gpui_kit::SharedString;

use crate::i18n::{t, tf};

pub const NAME_MAX: usize = 100;
pub const HOSTNAME_MAX: usize = 253;
pub const USERNAME_MAX: usize = 64;

pub type Check = Result<(), SharedString>;

fn required(label: &str) -> SharedString {
    tf(
        "projectTree.validation.required",
        "{label} is required",
        &[("label", label)],
    )
}

fn max_length(label: &str, max: usize) -> SharedString {
    tf(
        "projectTree.validation.maxLength",
        "{label} must be at most {max} characters",
        &[("label", label), ("max", &max.to_string())],
    )
}

/// Project, collection, host and environment names.
pub fn name(label: &str, value: &str) -> Check {
    if value.trim().is_empty() {
        return Err(required(label));
    }
    if value.chars().count() > NAME_MAX {
        return Err(max_length(label, NAME_MAX));
    }
    Ok(())
}

fn no_whitespace(label: &str, value: &str, max: usize) -> Check {
    if value.is_empty() {
        return Err(required(label));
    }
    if value.chars().count() > max {
        return Err(max_length(label, max));
    }
    if value.chars().any(char::is_whitespace) {
        return Err(tf(
            "projectTree.validation.noWhitespace",
            "{label} must not contain whitespace",
            &[("label", label)],
        ));
    }
    Ok(())
}

/// The first `${` that does not open a valid reference, up to its `}` (or the end); `$$` is a
/// literal `$`.
fn invalid_reference(value: &str) -> Option<&str> {
    let mut i = 0;
    while let Some(at) = value[i..].find('$').map(|p| p + i) {
        let rest = &value[at + 1..];
        if rest.starts_with('$') {
            i = at + 2;
        } else if let Some(inner) = rest.strip_prefix('{') {
            let Some(end) = inner.find('}') else {
                return Some(&value[at..]);
            };
            if !vars::is_valid_name(&inner[..end]) {
                return Some(&value[at..at + 2 + end + 1]);
            }
            i = at + 2 + end + 1;
        } else {
            i = at + 1;
        }
    }
    None
}

/// Fields with `${name}` references are checked after resolution; only their size is checked
/// here. A literal value goes through `literal`.
fn templated(label: &str, value: &str, literal: impl FnOnce(&str) -> Check) -> Check {
    if let Some(reference) = invalid_reference(value) {
        return Err(tf(
            "projectTree.validation.invalidReference",
            "\"{reference}\" is not a valid variable reference; write $$ for a literal $",
            &[("reference", reference)],
        ));
    }
    let has_references = vars::parse(value).is_ok_and(|s| vars::has_references(&s));
    if !has_references {
        return literal(value);
    }
    if value.chars().count() > MAX_TEMPLATE_CHARS {
        return Err(max_length(label, MAX_TEMPLATE_CHARS));
    }
    Ok(())
}

pub fn hostname(value: &str) -> Check {
    let label = t("projectTree.hostDialog.fields.hostname", "Hostname");
    let value = value.trim();
    templated(&label, value, |v| {
        no_whitespace(&label, v, HOSTNAME_MAX)?;
        if v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-'))
        {
            Ok(())
        } else {
            Err(t(
                "projectTree.validation.hostnameChars",
                "Hostname may only contain letters, digits, \".\", \"-\" and \":\"",
            ))
        }
    })
}

pub fn username(value: &str) -> Check {
    let label = t("projectTree.hostDialog.fields.username", "Username");
    templated(&label, value.trim(), |v| {
        no_whitespace(&label, v, USERNAME_MAX)
    })
}

/// Digits from 1 to 65535, or exactly one `${name}`.
pub fn port(value: &str) -> Check {
    let value = value.trim();
    if value.contains('$') {
        return match vars::single_reference(value) {
            Some(_) => Ok(()),
            None => Err(tf(
                "projectTree.validation.portTemplate",
                "Port must be digits or a single variable like {example}",
                &[("example", "${port}")],
            )),
        };
    }
    if value.is_empty() {
        return Err(t("projectTree.validation.portRequired", "Port is required"));
    }
    match value.parse::<u32>() {
        Ok(1..=65535) if value.chars().all(|c| c.is_ascii_digit()) => Ok(()),
        _ => Err(t(
            "projectTree.validation.portRange",
            "Port must be between 1 and 65535",
        )),
    }
}

pub fn key_path(value: &str) -> Check {
    let value = value.trim();
    if value.is_empty() {
        return Err(t(
            "projectTree.validation.keyPathRequired",
            "Key path is required",
        ));
    }
    if value.starts_with("\\\\") {
        return Err(t(
            "projectTree.validation.networkPath",
            "Network paths are not supported",
        ));
    }
    if value.to_lowercase().ends_with(".pub") {
        return Err(t(
            "projectTree.validation.publicKey",
            "This is a public key. Choose the file without .pub.",
        ));
    }
    let bytes = value.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    if value.starts_with('/') || value.starts_with("~/") || drive {
        Ok(())
    } else {
        Err(t(
            "projectTree.validation.absolutePath",
            "Use an absolute path or one starting with ~/",
        ))
    }
}

/// Empty means "ask when connecting"; anything else must be exactly one `${name}`.
pub fn secret_reference(label: &str, value: &str) -> Check {
    let value = value.trim();
    if value.is_empty() || vars::single_reference(value).is_some() {
        return Ok(());
    }
    Err(tf(
        "projectTree.validation.secretReference",
        "{label} must be a secret variable reference like {example}",
        &[("label", label), ("example", "${db_password}")],
    ))
}

/// A variable name, unique in its list regardless of case.
pub fn variable_name(value: &str, others: &[&str]) -> Check {
    if value.is_empty() {
        return Err(t("variables.validation.nameRequired", "Name is required"));
    }
    if !vars::is_valid_name(value) {
        return Err(t(
            "variables.validation.namePattern",
            "Use letters, digits, \"_\", \".\" or \"-\", starting with a letter or \"_\" (max 64)",
        ));
    }
    let lower = value.to_lowercase();
    if others.iter().any(|o| o.to_lowercase() == lower) {
        return Err(t(
            "variables.validation.duplicate",
            "This name is already used in this scope",
        ));
    }
    Ok(())
}

pub fn plain_value_len(chars: usize) -> Check {
    if chars > MAX_PLAIN_VALUE_CHARS {
        return Err(tf(
            "variables.validation.valueMax",
            "Value must be at most {max} characters",
            &[("max", &MAX_PLAIN_VALUE_CHARS.to_string())],
        ));
    }
    Ok(())
}

/// A newly typed secret value. Never trimmed or echoed: whitespace can be part of a password.
/// The limit counts UTF-16 units, as the Windows credential store does.
pub fn secret_value(units: usize) -> Check {
    if units > MAX_SECRET_UTF16_UNITS {
        let label = t("variables.validation.secretLabel", "Secret value");
        return Err(max_length(&label, MAX_SECRET_UTF16_UNITS));
    }
    Ok(())
}

pub fn variable_count(count: usize) -> bool {
    count <= MAX_VARIABLES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_required_and_bounded() {
        assert!(name("Name", " ").is_err());
        assert!(name("Name", &"a".repeat(NAME_MAX)).is_ok());
        assert_eq!(
            name("Name", &"a".repeat(NAME_MAX + 1)).unwrap_err(),
            "Name must be at most 100 characters"
        );
        assert_eq!(name("Name", "").unwrap_err(), "Name is required");
    }

    #[test]
    fn hostnames_accept_literals_and_templates() {
        assert!(hostname("db.example.com").is_ok());
        assert!(hostname("::1").is_ok());
        assert!(hostname("${host}.example").is_ok());
        assert!(hostname("db example").is_err());
        assert!(hostname("db_example").is_err());
        assert!(hostname("").is_err());
        assert_eq!(
            hostname("${host").unwrap_err(),
            "\"${host\" is not a valid variable reference; write $$ for a literal $"
        );
        assert!(hostname("${1bad}").is_err());
    }

    #[test]
    fn ports_are_numbers_in_range_or_one_reference() {
        for ok in ["22", "1", "65535", "${port}", " 2222 "] {
            assert!(port(ok).is_ok(), "{ok}");
        }
        assert_eq!(port("").unwrap_err(), "Port is required");
        for bad in ["0", "65536", "-1", "2a", "+22"] {
            assert_eq!(
                port(bad).unwrap_err(),
                "Port must be between 1 and 65535",
                "{bad}"
            );
        }
        assert!(port("${a}${b}").is_err());
        assert!(port("p${a}").is_err());
    }

    #[test]
    fn usernames_have_no_whitespace() {
        assert!(username("root").is_ok());
        assert!(username("${user}").is_ok());
        assert!(username("a b").is_err());
        assert!(username(&"u".repeat(USERNAME_MAX + 1)).is_err());
    }

    #[test]
    fn key_paths_are_absolute_private_keys() {
        for ok in [
            "/home/me/.ssh/id",
            "~/.ssh/id_ed25519",
            "C:\\keys\\id",
            "c:/keys/id",
        ] {
            assert!(key_path(ok).is_ok(), "{ok}");
        }
        assert!(key_path("").is_err());
        assert!(key_path("\\\\server\\share\\id").is_err());
        assert!(key_path("~/.ssh/id.PUB").is_err());
        assert!(key_path("id_rsa").is_err());
    }

    #[test]
    fn secret_fields_take_nothing_or_one_reference() {
        assert!(secret_reference("Password", "").is_ok());
        assert!(secret_reference("Password", "${db_password}").is_ok());
        assert_eq!(
            secret_reference("Password", "hunter2").unwrap_err(),
            "Password must be a secret variable reference like ${db_password}"
        );
        assert!(secret_reference("Password", "${a} ${b}").is_err());
    }

    #[test]
    fn variable_names_follow_the_pattern_and_are_unique() {
        assert!(variable_name("db.host-1", &[]).is_ok());
        assert!(variable_name("_x", &["y"]).is_ok());
        assert!(variable_name("", &[]).is_err());
        assert!(variable_name("1x", &[]).is_err());
        assert!(variable_name("a b", &[]).is_err());
        assert_eq!(
            variable_name("Host", &["host"]).unwrap_err(),
            "This name is already used in this scope"
        );
    }

    #[test]
    fn values_are_bounded() {
        assert!(plain_value_len(MAX_PLAIN_VALUE_CHARS).is_ok());
        assert!(plain_value_len(MAX_PLAIN_VALUE_CHARS + 1).is_err());
        assert!(secret_value(MAX_SECRET_UTF16_UNITS).is_ok());
        assert!(secret_value(MAX_SECRET_UTF16_UNITS + 1).is_err());
        assert!(variable_count(MAX_VARIABLES));
        assert!(!variable_count(MAX_VARIABLES + 1));
    }
}
