//! UI text. Every string goes through [`t`] with its key from the shared translation files
//! (`src/app/i18n/<lang>/<area>.json`) and its English text, so a lookup can be added without
//! touching call sites.

use gpui_kit::SharedString;

pub fn t(key: &'static str, english: &'static str) -> SharedString {
    let _ = key;
    SharedString::new_static(english)
}

/// [`t`] with `{name}` placeholders replaced by `args`.
pub fn tf(key: &'static str, english: &'static str, args: &[(&str, &str)]) -> SharedString {
    let mut text = t(key, english).to_string();
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text.into()
}
