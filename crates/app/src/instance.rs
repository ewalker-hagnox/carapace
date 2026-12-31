//! Takes the app home's lock at startup. A second Carapace on the same home says so in a
//! small window and leaves every file of it alone.

use std::path::{Path, PathBuf};
use std::time::Duration;

use carapace_core::config;
use carapace_core::instance::{AFTER_UPDATE_ARG, Acquire, InstanceLock, acquire};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};

use crate::i18n::{t, tf};
use crate::theme::ThemeChoice;

/// Covers a start right after a quit: the process before may still be exiting.
const WAIT: Duration = Duration::from_secs(2);
/// After an update, the replaced process is still doing its exit work when the new one starts.
const WAIT_AFTER_UPDATE: Duration = Duration::from_secs(20);

pub enum Start {
    /// The lock, to keep until the process ends; `None` when none can be taken here.
    Run(Option<InstanceLock>),
    /// Another Carapace holds this home.
    AlreadyOpen(PathBuf),
}

/// Call before anything reads or writes the app home.
pub fn claim() -> Start {
    // Without a home there is nothing to lock: `Backend::start` says why.
    let Ok(home) = config::resolve_home() else {
        return Start::Run(None);
    };
    let after_update = std::env::args_os().any(|arg| arg == AFTER_UPDATE_ARG);
    claim_home(
        home,
        if after_update {
            WAIT_AFTER_UPDATE
        } else {
            WAIT
        },
    )
}

fn claim_home(home: PathBuf, wait: Duration) -> Start {
    match acquire(&home, wait) {
        Acquire::Held(lock) => Start::Run(Some(lock)),
        Acquire::AlreadyHeld => Start::AlreadyOpen(home),
        Acquire::Unavailable(e) => {
            log::warn!("no lock on the app home, starting without it: {e}");
            Start::Run(None)
        }
    }
}

/// Shows that Carapace is already open on `home`; returns once the window is closed.
pub fn say_already_open(home: &Path) {
    // Read without the store, which may migrate or move files aside.
    let settings = config::peek_settings(home).unwrap_or_default();
    let home = home.to_path_buf();
    gpui_kit::application()
        .with_assets(crate::assets::AppAssets)
        .with_quit_mode(gpui_kit::QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            crate::i18n::set_language(settings.language.unwrap_or_default());
            cx.set_global(ThemeChoice(settings.theme.unwrap_or_default()));
            crate::settings::remember(settings, cx);
            crate::theme::apply(None, cx);
            open_window(&home, cx);
        });
}

fn open_window(home: &Path, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(480.), px(260.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Carapace".into()),
            ..TitlebarOptions::default()
        }),
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let path: SharedString = home.display().to_string().into();
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| AlreadyOpen::new(path, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(e) = opened.await {
            log::error!("cannot open a window: {e:#}");
            crate::shell::native_message(&format!("{}\n\n{}", title(), text(&e.to_string())));
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

fn title() -> SharedString {
    t("shell.alreadyOpen.title", "Carapace is already open")
}

fn text(path: &str) -> SharedString {
    tf(
        "shell.alreadyOpen.text",
        "Another Carapace is using the data in {path}. Switch to its window. If you see none, \
         it may still be closing: try again in a moment.",
        &[("path", path)],
    )
}

struct AlreadyOpen {
    path: SharedString,
    focus: FocusHandle,
}

impl AlreadyOpen {
    fn new(path: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { path, focus }
    }
}

impl Render for AlreadyOpen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .track_focus(&self.focus)
            .on_key_down(|event: &KeyDownEvent, window, _| {
                if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                    window.remove_window();
                }
            })
            .size_full()
            .p_4()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().text_lg().font_semibold().child(title()))
            // Scrolls when a long path and translation do not fit: the button stays in view.
            .child(
                div()
                    .id("already-open-text")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_sm()
                    .child(text(&self.path)),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("already-open-close")
                        .primary()
                        .label(t("common.close", "Close"))
                        .on_click(|_, window, _| window.remove_window()),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, TestAppContext};

    use super::*;

    #[test]
    fn a_home_in_use_is_reported_and_a_free_one_is_locked() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let first = claim_home(home.clone(), Duration::ZERO);
        assert!(matches!(first, Start::Run(Some(_))));
        assert!(matches!(
            claim_home(home.clone(), Duration::ZERO),
            Start::AlreadyOpen(held) if held == home
        ));
        drop(first);
        assert!(matches!(
            claim_home(home, Duration::ZERO),
            Start::Run(Some(_))
        ));
    }

    #[test]
    fn a_home_that_cannot_be_locked_still_starts() {
        let dir = tempfile::tempdir().unwrap();
        let not_a_dir = dir.path().join("file");
        std::fs::write(&not_a_dir, b"").unwrap();
        assert!(matches!(
            claim_home(not_a_dir, Duration::ZERO),
            Start::Run(None)
        ));
    }

    fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let handle = cx.add_window(|window, cx| {
            let view = cx.new(|cx| AlreadyOpen::new("/home/me/.carapace".into(), window, cx));
            Root::new(view, window, cx)
        });
        cx.run_until_parked();
        handle.into()
    }

    #[gpui_kit::test]
    fn the_window_closes_from_its_button_and_from_the_keyboard(cx: &mut TestAppContext) {
        for key in [None, Some("escape"), Some("enter")] {
            let handle = window(cx);
            cx.update_window(handle, |_, window, cx| match key {
                Some(key) => window.press(key, cx),
                None => window.click("already-open-close", cx),
            })
            .unwrap();
            cx.run_until_parked();
            assert!(
                cx.update_window(handle, |_, _, _| ()).is_err(),
                "still open after {key:?}"
            );
        }
    }
}
