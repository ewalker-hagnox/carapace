//! Takes the app home's lock at startup. A second Carapace on the same home says so in a
//! small window and leaves every file of it alone. When the first one was only closing, the
//! second starts as soon as the home frees.

use std::path::{Path, PathBuf};
use std::time::Duration;

use carapace_core::config;
use carapace_core::instance::{AFTER_UPDATE_ARG, Acquire, InstanceLock, acquire};
use carapace_core::updates::native;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};

use crate::i18n::{t, tf};
use crate::theme::ThemeChoice;

/// Covers a start right after a quit without showing a window.
const WAIT: Duration = Duration::from_secs(2);
/// After an update, the replaced process is still doing its exit work when the new one starts.
const WAIT_AFTER_UPDATE: Duration = Duration::from_secs(20);
/// How long the "already open" window watches for the home to free, then starts Carapace. Longer
/// than an exit takes: history, usage data, then the work still running.
const REOPEN_WITHIN: Duration = Duration::from_secs(10);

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
    let shown = path.clone();
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| AlreadyOpen::new(shown, window, cx))
    });
    let home = home.to_path_buf();
    cx.spawn(async move |cx| match opened.await {
        Ok(_) => cx.update(|cx| reopen_once_free(home, REOPEN_WITHIN, start_again, cx)),
        Err(e) => {
            log::error!("cannot open a window: {e:#}");
            crate::shell::native_message(&message(&path));
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// Calls `reopen` if `home` frees within `grace`. The lock is let go at once, for the process
/// `reopen` starts.
fn reopen_once_free(
    home: PathBuf,
    grace: Duration,
    reopen: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let freed = cx
        .background_executor()
        .spawn(async move { matches!(acquire(&home, grace), Acquire::Held(_)) });
    cx.spawn(async move |cx| {
        if freed.await {
            cx.update(reopen);
        }
    })
    .detach();
}

/// Starts Carapace again, as after an update, then leaves. The window stays when it cannot.
fn start_again(cx: &mut App) {
    if std::env::current_exe().is_ok_and(|exe| native::relaunch(&exe).is_ok()) {
        cx.quit();
    } else {
        log::warn!("cannot start Carapace again");
    }
}

fn title() -> SharedString {
    t("shell.alreadyOpen.title", "Carapace is already open")
}

fn text(path: &str) -> SharedString {
    tf(
        "shell.alreadyOpen.text",
        "Another Carapace is using the data in {path}. Switch to its window. If you see none, \
         it may still be closing: Carapace then opens by itself.",
        &[("path", path)],
    )
}

/// The whole notice, for the system dialog that stands in when no window opens.
fn message(path: &str) -> String {
    format!("{}\n\n{}", title(), text(path))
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
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, TestAppContext};

    use super::*;

    /// Retaking a lock just released: on Linux and macOS a process another test is starting holds
    /// a copy of the handle until it runs its own program.
    const RETAKE: Duration = Duration::from_secs(20);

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
        assert!(matches!(claim_home(home, RETAKE), Start::Run(Some(_))));
    }

    #[gpui_kit::test]
    fn carapace_starts_again_only_once_its_home_frees(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let started = Rc::new(Cell::new(0));
        let watch = |grace: Duration, cx: &mut TestAppContext| {
            let (home, count) = (home.clone(), started.clone());
            cx.update(|cx| {
                reopen_once_free(home, grace, move |_| count.set(count.get() + 1), cx);
            });
            cx.run_until_parked();
        };

        let holder = claim_home(home.clone(), Duration::ZERO);
        watch(Duration::ZERO, cx);
        assert_eq!(started.get(), 0, "started while the home was held");

        drop(holder);
        watch(RETAKE, cx);
        assert_eq!(started.get(), 1);
        // The watch let the lock go, for the process it starts.
        assert!(matches!(claim_home(home, RETAKE), Start::Run(Some(_))));
    }

    #[gpui_kit::test]
    fn the_message_names_the_data_folder(cx: &mut TestAppContext) {
        cx.update(|cx| gpui_kit::init(cx));
        let shown = message("/home/me/.carapace");
        assert!(shown.starts_with("Carapace is already open\n\n"), "{shown}");
        assert!(shown.contains("data in /home/me/.carapace."), "{shown}");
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
