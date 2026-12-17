//! Embeds the translation files (`i18n/<lang>/<area>.json`) as a table of `(lang, area, json)`,
//! and on Windows the app icon, which the window and the taskbar load as resource 1.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

fn main() {
    embed_icon();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut table = String::from("&[\n");
    let mut langs: Vec<_> = fs::read_dir(&root)
        .expect("translations folder")
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    langs.sort_by_key(|e| e.file_name());
    for lang in langs {
        let name = lang.file_name().to_string_lossy().into_owned();
        add_dir(&mut table, &name, "", &lang.path());
        add_dir(&mut table, &name, "errors.", &lang.path().join("errors"));
    }
    table.push(']');
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("translations.rs");
    fs::write(out, table).expect("write translations table");
}

fn add_dir(table: &mut String, lang: &str, prefix: &str, dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    for path in files {
        println!("cargo:rerun-if-changed={}", path.display());
        let stem = path.file_stem().unwrap().to_string_lossy();
        let area = format!("{prefix}{}", camel(&stem));
        let full = path.canonicalize().unwrap();
        let _ = writeln!(
            table,
            "    ({lang:?}, {area:?}, include_str!({:?})),",
            full.display().to_string()
        );
    }
}

/// `credential-dialog` -> `credentialDialog`, the area name the frontend gives the file.
fn camel(stem: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in stem.chars() {
        if c == '-' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(windows)]
fn embed_icon() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=icons/icon.ico");
    winresource::WindowsResource::new()
        .set_icon_with_id("icons/icon.ico", "1")
        .compile()
        .expect("embed the app icon");
}

#[cfg(not(windows))]
fn embed_icon() {}
