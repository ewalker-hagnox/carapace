//! Notifications: what stays on screen, where it shows, and how code that holds no window
//! (background results, menu actions, global state) reaches the user.

use std::collections::HashSet;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Theme, WindowExt as _};
use gpui_kit::{
    Anchor, AnyWindowHandle, App, ElementId, EntityId, Global, KeyBinding, SharedString,
    Styled as _, TextOverflow, actions, px,
};

/// The lines a body keeps: the full reason is also in the page, the bar or the list it is about.
const MAX_LINES: usize = 6;

actions!(
    carapace,
    [
        /// Closes the newest notification.
        CloseNotice,
    ]
);

pub fn init(cx: &mut App) {
    // Without a context, as `NewTerminal`: it works in a terminal and in a dialog too.
    cx.bind_keys([KeyBinding::new(
        if cfg!(target_os = "macos") {
            "cmd-shift-x"
        } else {
            "ctrl-shift-x"
        },
        CloseNotice,
        None,
    )]);
    cx.on_action(|_: &CloseNotice, cx| close_newest(cx));
}

/// An error, shown until it is closed: Kit's 5 seconds are too short to read one.
pub fn error(message: impl Into<SharedString>) -> Notification {
    clamped(Notification::error(message).autohide(false))
}

/// Something to read, shown until it is closed.
pub fn info(message: impl Into<SharedString>) -> Notification {
    clamped(Notification::info(message).autohide(false))
}

/// A warning, shown until it is closed.
pub fn warning(message: impl Into<SharedString>) -> Notification {
    clamped(Notification::warning(message).autohide(false))
}

fn clamped(mut note: Notification) -> Notification {
    let text = note.text_style();
    text.line_clamp = Some(MAX_LINES);
    text.text_overflow = Some(TextOverflow::Truncate("…".into()));
    note
}

/// Bottom right, above the collapsed transfer bar of a files tab: the main actions are at the top
/// of every page.
pub fn place(theme: &mut Theme) {
    let settings = &mut theme.notification;
    settings.placement = Anchor::BottomRight;
    settings.margins.right = px(16.);
    settings.margins.bottom = px(48.);
}

/// The window to talk to the user in: the active one, else the app's window. No window is active
/// while the user is in another application, or on Windows while a system dialog is open.
pub fn any_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.active_window()
        .or_else(|| cx.windows().into_iter().next())
}

/// Shows `note` in [`any_window`], once the current update is over: a window cannot be updated
/// again from inside its own update, such as a menu item's click.
pub fn notify(note: Notification, cx: &mut App) {
    let note = clamped(note);
    cx.defer(move |cx| {
        let shown = any_window(cx)
            .map(|window| window.update(cx, |_, window, cx| window.push_notification(note, cx)));
        if !matches!(shown, Some(Ok(()))) {
            log::warn!("a notification had no window to show in");
        }
    });
}

/// Closes the notification made with `.id1::<T>(key)`, if it is still there, once the current
/// update is over.
pub fn close<T: 'static>(key: impl Into<ElementId>, cx: &mut App) {
    let key = key.into();
    cx.defer(move |cx| {
        if let Some(window) = any_window(cx) {
            let _ = window.update(cx, |_, window, cx| {
                window.remove_notification1::<T>(key, cx)
            });
        }
    });
}

/// Notifications closed with [`CloseNotice`]. Kit keeps them in its list while they fade out: a
/// second press in that time closes the next one.
#[derive(Default)]
struct Closing(HashSet<EntityId>);

impl Global for Closing {}

fn close_newest(cx: &mut App) {
    cx.defer(|cx| {
        let Some(window) = any_window(cx) else {
            return;
        };
        let _ = window.update(cx, |_, window, cx| {
            let notes = window.notifications(cx);
            let closing = &mut cx.default_global::<Closing>().0;
            closing.retain(|id| notes.iter().any(|n| n.entity_id() == *id));
            let newest = notes.iter().rev().find(|n| closing.insert(n.entity_id()));
            if let Some(note) = newest {
                note.update(cx, |note, cx| note.dismiss(window, cx));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::base::Root;
    use gpui_kit::component::button::Button;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Empty, TestAppContext, size};

    use super::*;

    struct Subject;

    fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
            init(cx);
            Theme::update(cx, place);
        });
        cx.open_window(size(px(720.), px(480.)), |window, cx| {
            let view = cx.new(|_| Empty);
            Root::new(view, window, cx)
        })
        .into()
    }

    fn ids(window: AnyWindowHandle, cx: &mut TestAppContext) -> Vec<EntityId> {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let notes = window.notifications(cx);
            notes.iter().map(|n| n.entity_id()).collect()
        })
        .unwrap()
    }

    fn shown(window: AnyWindowHandle, cx: &mut TestAppContext) -> usize {
        ids(window, cx).len()
    }

    fn wait(seconds: u64, cx: &mut TestAppContext) {
        for _ in 0..seconds * 5 {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn a_notification_shows_without_an_active_window_and_from_a_window_update(
        cx: &mut TestAppContext,
    ) {
        let window = window(cx);
        cx.update(|cx| {
            assert!(cx.active_window().is_none());
            notify(Notification::success("one"), cx);
        });
        assert_eq!(shown(window, cx), 1);
        cx.update_window(window, |_, _, cx| notify(Notification::success("two"), cx))
            .unwrap();
        assert_eq!(shown(window, cx), 2);
    }

    #[gpui_kit::test]
    fn errors_warnings_and_actions_stay_the_rest_goes(cx: &mut TestAppContext) {
        let window = window(cx);
        cx.update(|cx| {
            notify(error("error"), cx);
            notify(warning("warning"), cx);
            let action = Notification::info("info").action(|_, _, _| Button::new("act"));
            notify(action, cx);
        });
        let staying = ids(window, cx);
        cx.update(|cx| {
            notify(Notification::info("info"), cx);
            notify(Notification::success("success"), cx);
        });
        wait(4, cx);
        assert_eq!(shown(window, cx), 5);
        wait(3, cx);
        assert_eq!(ids(window, cx), staying);
        wait(60, cx);
        assert_eq!(ids(window, cx), staying);
    }

    #[gpui_kit::test]
    fn a_key_has_one_notification_shown_hidden_or_closing(cx: &mut TestAppContext) {
        let window = window(cx);
        let tell = |cx: &mut TestAppContext| {
            cx.update(|cx| notify(error("subject").id1::<Subject>("a"), cx));
        };
        tell(cx);
        wait(1, cx);
        let first = ids(window, cx);
        tell(cx);
        let second = ids(window, cx);
        assert_eq!(second.len(), 1);
        assert_ne!(first, second);

        // Behind others, past the number Kit shows at once.
        let others = 12;
        cx.update(|cx| (0..others).for_each(|_| notify(error("other"), cx)));
        wait(1, cx);
        tell(cx);
        let third = ids(window, cx);
        assert_eq!(third.len(), others + 1);
        assert!(!third.contains(&second[0]));

        // The new one does not go with the one that was closing.
        cx.update(|cx| close::<Subject>("a", cx));
        cx.run_until_parked();
        tell(cx);
        wait(1, cx);
        assert_eq!(shown(window, cx), others + 1);

        cx.update(|cx| close::<Subject>("a", cx));
        cx.update(|cx| close::<Subject>("b", cx));
        wait(1, cx);
        assert_eq!(shown(window, cx), others);
    }

    #[gpui_kit::test]
    fn the_shortcut_closes_the_newest_even_twice_in_a_row(cx: &mut TestAppContext) {
        let window = window(cx);
        cx.update(|cx| ["one", "two", "three"].map(|text| notify(error(text), cx)));
        wait(1, cx);
        let before = ids(window, cx);
        let press = |cx: &mut TestAppContext| {
            let key = if cfg!(target_os = "macos") {
                "cmd-shift-x"
            } else {
                "ctrl-shift-x"
            };
            cx.update_window(window, |_, window, cx| window.press(key, cx))
                .unwrap();
            cx.run_until_parked();
        };
        press(cx);
        press(cx);
        wait(1, cx);
        assert_eq!(ids(window, cx), before[..1]);
        press(cx);
        press(cx);
        wait(1, cx);
        assert_eq!(shown(window, cx), 0);
        press(cx);
    }

    #[gpui_kit::test]
    fn a_long_error_is_cut_and_stays_in_a_narrow_window(cx: &mut TestAppContext) {
        let window = window(cx);
        let bounds = |text: String, cx: &mut TestAppContext| {
            cx.update(|cx| notify(error(text).title("Title").id1::<Subject>("a"), cx));
            wait(1, cx);
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.find("notification").bounds()
            })
            .unwrap()
        };
        let one = bounds("reason".into(), cx);
        assert_eq!((one.right(), one.bottom()), (px(704.), px(432.)));
        assert!(one.left() >= px(16.), "{one:?}");
        let long = bounds("a long reason ".repeat(200), cx);
        assert_eq!((long.right(), long.bottom()), (px(704.), px(432.)));
        let line = px(20.);
        assert_eq!(long.size.height, one.size.height + line * (MAX_LINES - 1));
    }

    /// An error built with Kit's own constructor would go after 5 seconds.
    #[test]
    fn errors_and_warnings_are_built_here_only() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let own = root.join("ui").join("notice.rs");
        let banned = [
            "Notification::error",
            "Notification::warning",
            "NotificationType::Error",
            "NotificationType::Warning",
        ];
        let mut stack = vec![root];
        let mut wrong = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path != own {
                    let source = std::fs::read_to_string(&path).unwrap();
                    if banned.iter().any(|b| source.contains(b)) {
                        wrong.push(path);
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "use ui::notice in {wrong:#?}");
    }
}
