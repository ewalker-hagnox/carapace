//! The built-in editor: remote (SFTP) and local text files in workspace tabs, one tab per file.
//!
//! Screens call [`open_remote`] and [`open_local`]; the tab strip and Ctrl+W close tabs through
//! [`close_tab`], which asks before dropping unsaved changes.

pub mod choice;
pub mod language;
mod tab;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AppContext as _, Entity, KeyBinding, SharedString, Window, actions};

pub use tab::{EditorTab, FileRef, MAX_EDIT_BYTES, OpenFailed};


use crate::files::listing::format_size;
use crate::i18n::{t, tf};
use crate::shell::workspace::Workspace;
use choice::{Choice, ChoiceKind};

actions!(
    editor,
    [
        /// Saves the file of the editor tab.
        Save,
        /// Wraps long lines, or stops wrapping them.
        ToggleWrap,
    ]
);

const CONTEXT: &str = "EditorTab";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            Save,
            Some(CONTEXT),
        ),
        KeyBinding::new("alt-z", ToggleWrap, Some(CONTEXT)),
    ]);
}

fn not_opened(message: SharedString, window: &mut Window, cx: &mut App) {
    window.push_notification(
        Notification::error(message).title(t("editor.docs.notOpened", "File not opened")),
        cx,
    );
}

/// The open editor tab of `file`, if any.
pub fn find(file: &FileRef, cx: &App) -> Option<Entity<EditorTab>> {
    let key = file.key();
    Workspace::global(cx)
        .read(cx)
        .tabs
        .iter()
        .find(|tab| tab.key.as_ref() == key)
        .and_then(|tab| tab.view.clone().downcast::<EditorTab>().ok())
}

/// Every editor tab with unsaved changes: its name and where the file is.
pub fn modified(cx: &App) -> Vec<String> {
    Workspace::global(cx)
        .read(cx)
        .tabs
        .iter()
        .filter_map(|tab| tab.view.clone().downcast::<EditorTab>().ok())
        .filter(|tab| tab.read(cx).is_dirty())
        .map(|tab| {
            let tab = tab.read(cx);
            format!("{} ({})", tab.name(), tab.host_name(cx))
        })
        .collect()
}

/// Focuses the tab of `file`, or opens one; `size` comes from the listing.
pub fn open(file: FileRef, size: Option<u64>, window: &mut Window, cx: &mut App) {
    let workspace = Workspace::global(cx);
    if find(&file, cx).is_none()
        && let Some(size) = size.filter(|s| *s > MAX_EDIT_BYTES)
    {
        let message = tf(
            "editor.docs.tooLargeSize",
            "{name} is too large to edit here ({size}, max 5 MiB). Download it instead.",
            &[("name", &file.name()), ("size", &format_size(size))],
        );
        not_opened(message, window, cx);
        return;
    }
    let key = file.key();
    workspace.update(cx, |w, cx| {
        w.open(
            key.clone(),
            |cx| {
                let tab = cx.new(|cx| EditorTab::new(file, window, cx));
                let workspace = cx.entity().downgrade();
                cx.subscribe_in(&tab, window, move |_, _, failed: &OpenFailed, window, cx| {
                    not_opened(failed.0.clone(), window, cx);
                    let key = key.clone();
                    let _ = workspace.update(cx, |w, cx| {
                        if let Some(i) = w.tabs.iter().position(|t| t.key.as_ref() == key) {
                            w.close(i, cx);
                        }
                    });
                })
                .detach();
                tab
            },
            cx,
        )
    });
}

pub fn open_remote(
    host_id: String,
    environment_id: Option<String>,
    connection_id: String,
    path: String,
    size: Option<u64>,
    window: &mut Window,
    cx: &mut App,
) {
    let file = FileRef::Remote {
        host_id,
        environment_id,
        connection_id,
        path,
    };
    open(file, size, window, cx);
}

pub fn open_local(path: String, size: Option<u64>, window: &mut Window, cx: &mut App) {
    open(FileRef::Local { path }, size, window, cx);
}

/// Closes tab `index`; an editor with unsaved changes asks first (Save, Don't save, Cancel).
pub fn close_tab(workspace: &Entity<Workspace>, index: usize, window: &mut Window, cx: &mut App) {
    let editor = workspace
        .read(cx)
        .tabs
        .get(index)
        .and_then(|t| t.view.clone().downcast::<EditorTab>().ok())
        .filter(|tab| tab.read(cx).is_dirty());
    let Some(editor) = editor else {
        workspace.update(cx, |w, cx| w.close(index, cx));
        return;
    };
    let key = workspace.read(cx).tabs[index].key.clone();
    let name = editor.read(cx).name().to_owned();
    let answer = choice::ask(ChoiceKind::Unsaved, &name, "", window, cx);
    let workspace = workspace.downgrade();
    window
        .spawn(cx, async move |cx| {
            let choice = answer.await.unwrap_or_default();
            let close = move |cx: &mut gpui_kit::AsyncWindowContext| {
                let _ = workspace.update(cx, |w, cx| {
                    if let Some(i) = w.tabs.iter().position(|t| t.key == key) {
                        w.close(i, cx);
                    }
                });
            };
            match choice {
                Choice::Discard => close(cx),
                Choice::Save => {
                    let Ok(save) = editor.update_in(cx, |tab, window, cx| tab.save_then(window, cx))
                    else {
                        return;
                    };
                    if save.await {
                        close(cx);
                    }
                }
                _ => {}
            }
        })
        .detach();
}

#[cfg(test)]
mod tests;
