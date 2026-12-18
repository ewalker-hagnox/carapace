//! Terminal tabs: a shell on a host's connection, emulated and drawn natively.

mod element;
mod emulator;
mod keys;
mod palette;
mod paste;
mod view;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::ShowContextMenu;
use gpui_kit::{App, AppContext as _, Global, KeyBinding, NoAction, SharedString, Window, actions};

use crate::backend::BackendExt as _;
use crate::shell::workspace::Workspace;
pub use view::TerminalView;

actions!(
    terminal,
    [
        /// Copies the terminal selection.
        Copy,
        /// Pastes the clipboard into the shell.
        Paste,
        /// Selects the whole scrollback.
        SelectAll,
        /// Clears the scrollback; the screen stays.
        ClearScrollback,
    ]
);

const CONTEXT: &str = "Terminal";

/// "Terminal N" numbers per host: they grow and are never reused.
#[derive(Default)]
struct Counters(HashMap<String, usize>);

impl Global for Counters {}

/// The monospace family picked at start: the first installed of the platform's usual ones.
struct MonoFont(SharedString);

impl Global for MonoFont {}

pub fn init(cx: &mut App) {
    cx.set_global(Counters::default());
    let installed = cx.text_system().all_font_names();
    let preferred: &[&str] = if cfg!(target_os = "windows") {
        &["Cascadia Mono", "Consolas"]
    } else if cfg!(target_os = "macos") {
        &["Menlo", "SF Mono", "Monaco"]
    } else {
        &["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"]
    };
    let family = preferred
        .iter()
        .find(|name| installed.iter().any(|f| f == *name))
        .map(|name| SharedString::new_static(name))
        .unwrap_or_else(|| cx.theme().mono_font_family.clone());
    cx.set_global(MonoFont(family));

    let mut bindings = if cfg!(target_os = "macos") {
        vec![
            KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
            KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
            KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-shift-c", Copy, Some(CONTEXT)),
            KeyBinding::new("ctrl-shift-v", Paste, Some(CONTEXT)),
            KeyBinding::new("ctrl-shift-a", SelectAll, Some(CONTEXT)),
        ]
    };
    bindings.extend([
        KeyBinding::new("shift-insert", Paste, Some(CONTEXT)),
        // Ctrl+W (delete word), Ctrl+K and Shift+F10 belong to the shell inside a terminal.
        KeyBinding::new("ctrl-w", NoAction, Some(CONTEXT)),
        KeyBinding::new("ctrl-k", NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-f10", NoAction, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-w", crate::shell::CloseTab, Some(CONTEXT)),
        KeyBinding::new("menu", ShowContextMenu, Some(CONTEXT)),
    ]);
    cx.bind_keys(bindings);
}

pub(crate) fn mono_font(cx: &App) -> SharedString {
    cx.try_global::<MonoFont>()
        .map(|f| f.0.clone())
        .unwrap_or_else(|| cx.theme().mono_font_family.clone())
}

fn next_number(host_id: &str, cx: &mut App) -> usize {
    let counters = cx.default_global::<Counters>();
    let n = counters.0.entry(host_id.to_owned()).or_default();
    *n += 1;
    *n
}

/// Opens a new terminal tab on `host_id` (connecting first when needed).
/// Brings the host's most recent terminal tab to the front. `false` when it has none.
pub fn focus_existing(host_id: &str, window: &mut Window, cx: &mut App) -> bool {
    let prefix = format!("terminal:{host_id}:");
    let workspace = Workspace::global(cx);
    let Some(index) = workspace
        .read(cx)
        .tabs
        .iter()
        .rposition(|tab| tab.key.starts_with(&prefix))
    else {
        return false;
    };
    workspace.update(cx, |w, cx| w.activate(index, cx));
    if let Ok(view) = workspace.read(cx).tabs[index]
        .view
        .clone()
        .downcast::<TerminalView>()
    {
        view.update(cx, |v, cx| window.focus(&v.focus, cx));
    }
    true
}

/// Always a new terminal tab, numbered per host.
pub fn open(host_id: String, window: &mut Window, cx: &mut App) {
    let number = next_number(&host_id, cx);
    let key = format!("terminal:{host_id}:{number}");
    let workspace = Workspace::global(cx);
    let mut created = None;
    workspace.update(cx, |w, cx| {
        w.open(
            key,
            |cx| {
                let terminals = cx.backend().terminals.clone();
                let view = cx.new(|cx| TerminalView::new(host_id, number, terminals, cx));
                created = Some(view.clone());
                view
            },
            cx,
        )
    });
    if let Some(view) = created {
        view.update(cx, |v, cx| {
            v.start(window, cx);
            window.focus(&v.focus, cx);
        });
    }
}
