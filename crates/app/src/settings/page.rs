//! The Settings page: appearance, language, keys and terminal preferences, built from GPUI
//! Kit's setting components.

use carapace_core::config::{
    DEFAULT_FONT_SIZE, FONT_SIZE_MAX, FONT_SIZE_MIN, KeyType, Language, SettingsPatch, ThemeMode,
};
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use gpui_kit::{App, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div};

use crate::i18n::{self, t, tf};
use crate::theme;

/// The language names, each written in its own language.
const LANGUAGES: [(Language, &str, &str); 6] = [
    (Language::En, "en", "English"),
    (Language::Fr, "fr", "Français"),
    (Language::De, "de", "Deutsch"),
    (Language::Es, "es", "Español"),
    (Language::PtBr, "pt-BR", "Português (Brasil)"),
    (Language::ZhCn, "zh-CN", "简体中文"),
];

pub fn page(_: &mut Window, _: &mut App) -> impl IntoElement {
    let settings = Settings::new("settings").page(
        SettingPage::new(t("settings.title", "Settings"))
            .description(t(
                "settings.subtitle",
                "Preferences of this app on this computer. Changes apply right away.",
            ))
            .default_open(true)
            .resettable(false)
            .groups([appearance(), keys(), terminal()]),
    );
    div().size_full().child(settings)
}

fn appearance() -> SettingGroup {
    SettingGroup::new().items([
        SettingItem::new(
            t("settings.theme.title", "Theme"),
            SettingField::dropdown(
                vec![
                    ("system".into(), t("settings.theme.system", "System")),
                    ("light".into(), t("settings.theme.light", "Light")),
                    ("dark".into(), t("settings.theme.dark", "Dark")),
                ],
                |cx| theme_name(theme::choice(cx)).into(),
                |value, cx| {
                    if let Some(choice) = theme_from(&value) {
                        theme::set(choice, None, cx);
                    }
                },
            ),
        )
        .id("theme")
        .description(t(
            "settings.theme.note",
            "System follows the light or dark setting of the operating system.",
        )),
        SettingItem::new(
            t("settings.language.title", "Language"),
            SettingField::dropdown(
                language_options(),
                |cx| {
                    let saved = super::get(cx).language.unwrap_or_default();
                    language_code(saved).into()
                },
                |value, cx| {
                    let language = language_from(&value);
                    i18n::set_language(language);
                    super::update(
                        SettingsPatch {
                            language: Some(language),
                            ..Default::default()
                        },
                        cx,
                    );
                    cx.refresh_windows();
                },
            ),
        )
        .id("language")
        .description(t(
            "settings.language.note",
            "System follows the language of the operating system.",
        )),
    ])
}

fn keys() -> SettingGroup {
    SettingGroup::new().item(
        SettingItem::new(
            t("settings.keyType.title", "Default key type"),
            SettingField::dropdown(
                vec![
                    ("ed25519".into(), "Ed25519".into()),
                    ("rsa4096".into(), "RSA 4096".into()),
                ],
                |cx| match super::get(cx).default_key_type.unwrap_or_default() {
                    KeyType::Ed25519 => "ed25519".into(),
                    KeyType::Rsa4096 => "rsa4096".into(),
                },
                |value, cx| {
                    let key_type = if value == "rsa4096" {
                        KeyType::Rsa4096
                    } else {
                        KeyType::Ed25519
                    };
                    super::update(
                        SettingsPatch {
                            default_key_type: Some(key_type),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ),
        )
        .id("key-type")
        .description(t(
            "settings.keyType.note",
            "Preselected when you generate a key. Ed25519 is recommended.",
        )),
    )
}

fn terminal() -> SettingGroup {
    let min = FONT_SIZE_MIN.to_string();
    let max = FONT_SIZE_MAX.to_string();
    SettingGroup::new().item(
        SettingItem::new(
            t("settings.fontSize.title", "Terminal font size"),
            SettingField::number_input(
                NumberFieldOptions {
                    min: f64::from(FONT_SIZE_MIN),
                    max: f64::from(FONT_SIZE_MAX),
                    step: 1.0,
                },
                |cx| {
                    f64::from(
                        super::get(cx)
                            .terminal_font_size
                            .unwrap_or(DEFAULT_FONT_SIZE),
                    )
                },
                |value, cx| {
                    let size = value
                        .round()
                        .clamp(f64::from(FONT_SIZE_MIN), f64::from(FONT_SIZE_MAX))
                        as u8;
                    super::update(
                        SettingsPatch {
                            terminal_font_size: Some(size),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ),
        )
        .id("font-size")
        .description(tf(
            "settings.fontSize.note",
            "From {min} to {max} px. Open terminals update immediately.",
            &[("min", &min), ("max", &max)],
        )),
    )
}

fn theme_name(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

fn theme_from(name: &str) -> Option<ThemeMode> {
    [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
        .into_iter()
        .find(|m| theme_name(*m) == name)
}

fn language_options() -> Vec<(SharedString, SharedString)> {
    let system = native_name(Language::System);
    let mut options = vec![(
        SharedString::from("system"),
        tf(
            "settings.language.system",
            "System ({name})",
            &[("name", system)],
        ),
    )];
    options.extend(
        LANGUAGES
            .iter()
            .map(|(_, code, name)| (SharedString::from(*code), SharedString::from(*name))),
    );
    options
}

/// The name of the language `language` resolves to on this computer.
fn native_name(language: Language) -> &'static str {
    let lang = carapace_core::native_text::resolve(language, sys_locale::get_locale().as_deref());
    LANGUAGES
        .iter()
        .find(|(l, _, _)| carapace_core::native_text::resolve(*l, None) == lang)
        .map_or("English", |(_, _, name)| name)
}

fn language_code(language: Language) -> &'static str {
    LANGUAGES
        .iter()
        .find(|(l, _, _)| *l == language)
        .map_or("system", |(_, code, _)| code)
}

fn language_from(code: &str) -> Language {
    LANGUAGES
        .iter()
        .find(|(_, c, _)| *c == code)
        .map_or(Language::System, |(l, _, _)| *l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_round_trip() {
        for (language, code, _) in LANGUAGES {
            assert_eq!(language_from(code), language);
            assert_eq!(language_code(language), code);
        }
        assert_eq!(language_from("system"), Language::System);
        assert_eq!(language_code(Language::System), "system");
    }

    #[test]
    fn theme_names_round_trip() {
        for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
            assert_eq!(theme_from(theme_name(mode)), Some(mode));
        }
        assert_eq!(theme_from("blue"), None);
    }
}
