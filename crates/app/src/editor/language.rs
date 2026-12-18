//! The highlighting language of an editor tab, picked from the file's path and size.

use gpui_kit::SharedString;

use crate::i18n::t;

/// Larger files open as plain text; highlighting them would cost more than it helps.
pub const HIGHLIGHT_LIMIT: u64 = 1024 * 1024;

/// A language of the picker, or the file's own extension when the highlighter may know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Language {
    Plain,
    Shell,
    Yaml,
    Json,
    Ini,
    Nginx,
    Dockerfile,
    /// Lowercase extension, handed to the highlighter as is (`rs`, `py`, `toml`).
    Extension(String),
}

pub const PICKER: [Language; 7] = [
    Language::Plain,
    Language::Shell,
    Language::Yaml,
    Language::Json,
    Language::Ini,
    Language::Nginx,
    Language::Dockerfile,
];

const SHELL_NAMES: [&str; 6] = [
    ".bashrc",
    ".bash_profile",
    ".bash_aliases",
    ".profile",
    ".zshrc",
    ".zprofile",
];
const INI_EXTENSIONS: [&str; 10] = [
    "ini",
    "conf",
    "cfg",
    "cnf",
    "properties",
    "env",
    "service",
    "timer",
    "socket",
    "mount",
];

impl Language {
    /// The highlighter's name for it.
    pub fn token(&self) -> &str {
        match self {
            Self::Plain => "text",
            Self::Shell => "bash",
            Self::Yaml => "yaml",
            Self::Json => "json",
            Self::Ini => "ini",
            Self::Nginx => "nginx",
            Self::Dockerfile => "dockerfile",
            Self::Extension(ext) => ext,
        }
    }

    pub fn label(&self) -> SharedString {
        match self {
            Self::Plain => t("editor.languages.plain", "Plain text"),
            Self::Shell => "Shell".into(),
            Self::Yaml => "YAML".into(),
            Self::Json => "JSON".into(),
            Self::Ini => t("editor.languages.ini", "INI / properties"),
            Self::Nginx => "nginx".into(),
            Self::Dockerfile => "Dockerfile".into(),
            Self::Extension(ext) => format!(".{ext}").into(),
        }
    }
}

fn extension_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    }
}

/// First rule that matches the path, case-insensitive. `/` and `\` both separate segments.
pub fn detect(path: &str) -> Language {
    let lower = path.to_lowercase();
    let segments: Vec<&str> = lower.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let name = segments.last().copied().unwrap_or_default();
    let ext = extension_of(name);
    if name == "dockerfile"
        || name == "containerfile"
        || name.starts_with("dockerfile.")
        || ext == "dockerfile"
    {
        return Language::Dockerfile;
    }
    match ext {
        "json" => return Language::Json,
        "yml" | "yaml" => return Language::Yaml,
        "sh" | "bash" | "zsh" => return Language::Shell,
        _ => {}
    }
    if SHELL_NAMES.contains(&name) {
        return Language::Shell;
    }
    let in_nginx_dir = segments[..segments.len().saturating_sub(1)].contains(&"nginx");
    if name == "nginx.conf" || (in_nginx_dir && (ext == "conf" || ext.is_empty())) {
        return Language::Nginx;
    }
    if INI_EXTENSIONS.contains(&ext) || name == ".env" || name.starts_with(".env.") {
        return Language::Ini;
    }
    if !ext.is_empty() && ext.len() <= 12 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Language::Extension(ext.to_owned());
    }
    Language::Plain
}

/// The language a tab opens with: plain text over the highlighting limit.
pub fn initial(path: &str, size: u64) -> Language {
    if size > HIGHLIGHT_LIMIT {
        Language::Plain
    } else {
        detect(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_name_extension_and_folder() {
        let cases = [
            ("/srv/Dockerfile", Language::Dockerfile),
            ("/srv/dockerfile.prod", Language::Dockerfile),
            ("/a/b.JSON", Language::Json),
            ("/a/compose.yml", Language::Yaml),
            ("/home/u/.bashrc", Language::Shell),
            ("/x/run.sh", Language::Shell),
            ("/etc/nginx/sites/default", Language::Nginx),
            ("/etc/nginx/default", Language::Nginx),
            ("/etc/nginx.conf", Language::Nginx),
            ("/etc/app.conf", Language::Ini),
            ("/app/.env.local", Language::Ini),
            (r"C:\work\main.rs", Language::Extension("rs".into())),
            ("/a/README", Language::Plain),
            ("/a/odd.ext-with-dash", Language::Plain),
        ];
        for (path, language) in cases {
            assert_eq!(detect(path), language, "{path}");
        }
    }

    #[test]
    fn large_files_open_as_plain_text() {
        assert_eq!(initial("/a.json", HIGHLIGHT_LIMIT), Language::Json);
        assert_eq!(initial("/a.json", HIGHLIGHT_LIMIT + 1), Language::Plain);
    }
}
