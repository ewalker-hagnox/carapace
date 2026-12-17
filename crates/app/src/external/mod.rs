//! Remote files open in an external editor: the list of edited files the screens show (kept
//! current from the core's events), the editor setting, the alerts that ask for attention, and
//! the dialogs the opener and the Edited files page share.
//!
//! Screens call [`open`] ("Open in external editor"), show [`EditedFilesPage`] and read
//! [`EditedFiles`]. [`init`] runs after `connect::init`.

pub mod actions;
mod opener;
mod page;
pub mod view;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use carapace_core::config::{EditorMode, ExternalEditor};
use carapace_core::error::CommandError;
use carapace_core::external::{EditEvent, EditedFile, State, setting};
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Task, Window};

pub use opener::open;
pub use page::EditedFilesPage;

use crate::backend::BackendExt;
use crate::i18n::{error_text, t, tf};
use crate::shell::workspace::{Route, Workspace};

/// The external editor setting as last read or saved.
struct EditorSetting(ExternalEditor);

impl Global for EditorSetting {}

pub fn editor_setting(cx: &App) -> ExternalEditor {
    cx.try_global::<EditorSetting>()
        .map(|s| s.0.clone())
        .unwrap_or_default()
}

/// Saves the setting (the app path is checked first); the pages refresh with the stored value.
pub fn save_setting(
    mode: EditorMode,
    app_path: Option<String>,
    notice_seen: bool,
    cx: &mut App,
) -> Task<Result<ExternalEditor, CommandError>> {
    let store = cx.backend().store.clone();
    let save = cx
        .backend()
        .blocking(move || setting::set_editor(&store, mode, app_path, notice_seen));
    cx.spawn(async move |cx| {
        let result = save
            .await
            .unwrap_or_else(|| Err(carapace_core::localfs::interrupted().into()));
        if let Ok(value) = &result {
            let value = value.clone();
            cx.update(|cx| {
                cx.set_global(EditorSetting(value));
                cx.refresh_windows();
            });
        }
        result
    })
}

/// The files open in an external editor, in the core's order (those needing attention first).
pub struct EditedFiles {
    pub files: Vec<EditedFile>,
    _events: Task<()>,
}

struct GlobalEdited(Entity<EditedFiles>);

impl Global for GlobalEdited {}

impl EditedFiles {
    pub fn global(cx: &App) -> Option<Entity<EditedFiles>> {
        cx.try_global::<GlobalEdited>().map(|g| g.0.clone())
    }

    pub fn find(&self, id: &str) -> Option<&EditedFile> {
        self.files.iter().find(|f| f.id == id)
    }

    /// The file of `path` on `host_id` under `environment_id`, if it is edited.
    pub fn find_by_path(
        &self,
        host_id: &str,
        environment_id: Option<&str>,
        path: &str,
    ) -> Option<&EditedFile> {
        self.files.iter().find(|f| {
            f.host_id == host_id
                && f.environment_id.as_deref() == environment_id
                && f.remote_path == path
        })
    }

    pub fn attention(&self) -> usize {
        self.files.iter().filter(|f| f.needs_attention).count()
    }

    /// Applies one core event; returns the file when it just entered a state needing the user.
    fn apply(&mut self, event: EditEvent, cx: &mut Context<Self>) -> Option<EditedFile> {
        let alert = match event {
            EditEvent::Updated { file } => {
                let before = self.find(&file.id).map(|f| f.state);
                let alert = (before != Some(file.state)
                    && matches!(file.state, State::Conflict | State::Failed | State::Waiting))
                .then(|| file.clone());
                match self.files.iter_mut().find(|f| f.id == file.id) {
                    Some(f) => *f = file,
                    None => self.files.push(file),
                }
                alert
            }
            EditEvent::Removed { id } => {
                self.files.retain(|f| f.id != id);
                None
            }
        };
        cx.notify();
        alert
    }

    /// Follows the core's events; the core keeps a single subscriber.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let (tx, mut rx) = mpsc::unbounded::<EditEvent>();
        self.files = cx
            .backend()
            .edits
            .subscribe(Arc::new(move |event| tx.unbounded_send(event).is_ok()));
        let recovered = self
            .files
            .iter()
            .filter(|f| f.state == State::Recovered)
            .count();
        self._events = cx.spawn(async move |this, cx| {
            if recovered > 0 {
                cx.update(|cx| alert_recovered(recovered, cx));
            }
            while let Some(event) = rx.next().await {
                let Ok(alert) = this.update(cx, |this, cx| this.apply(event, cx)) else {
                    break;
                };
                if let Some(file) = alert {
                    cx.update(|cx| alert_file(&file, cx));
                }
            }
        });
    }
}

pub fn init(cx: &mut App) {
    let setting = setting::editor_setting(&cx.backend().store).unwrap_or_else(|e| {
        log::warn!("external editor setting not read: {}", e.code);
        ExternalEditor::default()
    });
    cx.set_global(EditorSetting(setting));
    let edited = cx.new(|cx| {
        let mut edited = EditedFiles {
            files: Vec::new(),
            _events: Task::ready(()),
        };
        edited.follow(cx);
        edited
    });
    cx.set_global(GlobalEdited(edited));
    cx.on_app_quit(|cx| {
        let edits = cx.backend().edits.clone();
        async move { edits.shutdown() }
    })
    .detach();
}

#[cfg(test)]
pub fn init_for_tests(cx: &mut App) -> Entity<EditedFiles> {
    cx.set_global(EditorSetting(ExternalEditor::default()));
    let edited = cx.new(|cx| {
        let mut edited = EditedFiles {
            files: Vec::new(),
            _events: Task::ready(()),
        };
        edited.follow(cx);
        edited
    });
    cx.set_global(GlobalEdited(edited.clone()));
    edited
}

/// "vps (Payments)", or "vps" at Home; `None` when the host no longer exists.
pub fn host_label(host_id: &str, cx: &App) -> Option<String> {
    let model = crate::model::AppModel::global(cx).read(cx);
    let host = model.host(host_id)?;
    Some(
        match host.project_id.as_deref().and_then(|p| model.project(p)) {
            Some(project) => format!("{} ({})", host.name, project.name),
            None => host.name.clone(),
        },
    )
}

/// The host's name for sentences, "the server" when it is gone.
pub fn host_name(host_id: &str, cx: &App) -> String {
    crate::model::AppModel::global(cx)
        .read(cx)
        .host(host_id)
        .map(|h| h.name.clone())
        .unwrap_or_else(|| t("externalEditor.view.theServer", "the server").to_string())
}

/// Shows the Edited files page, then runs `then` (a conflict's dialog, say).
pub fn review(id: Option<String>, window: &mut Window, cx: &mut App) {
    Workspace::global(cx).update(cx, |w, cx| w.navigate(Route::EditedFiles, cx));
    let file = id.and_then(|id| {
        EditedFiles::global(cx).and_then(|e| e.read(cx).find(&id).cloned())
    });
    if let Some(file) = file.filter(|f| f.state == State::Conflict) {
        actions::resolve(file, window, cx);
    }
}

fn push(note: Notification, cx: &mut App) {
    let Some(window) = cx.active_window() else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| window.push_notification(note, cx));
}

fn review_button(id: Option<String>) -> impl Fn(&mut Notification, &mut Window, &mut Context<Notification>) -> Button {
    move |_, _, _| {
        let id = id.clone();
        Button::new("edited-review")
            .primary()
            .label(t("externalEditor.alerts.review", "Review"))
            .on_click(move |_, window, cx| review(id.clone(), window, cx))
    }
}

fn alert_recovered(count: usize, cx: &mut App) {
    let note = Notification::warning(t(
        "externalEditor.alerts.recoveredText",
        "Carapace closed before the changes reached the server.",
    ))
    .title(tf(
        "externalEditor.alerts.recoveredTitle",
        "{count, plural, one {1 edited file was not uploaded} other {# edited files were not uploaded}}",
        &[("count", &count.to_string())],
    ))
    .action(review_button(None));
    push(note, cx);
}

fn alert_file(file: &EditedFile, cx: &mut App) {
    let host = host_name(&file.host_id, cx);
    let args = [("name", file.name.as_str()), ("host", host.as_str())];
    let (title, text) = match file.state {
        State::Conflict => (
            tf("externalEditor.alerts.conflictOne", "{name} changed on {host}", &args),
            t(
                "externalEditor.alerts.conflictTextOne",
                "Your last save was not uploaded.",
            ),
        ),
        State::Failed => (
            tf("externalEditor.alerts.failedOne", "{name} not uploaded", &args),
            tf(
                "externalEditor.alerts.failedText",
                "The uploads to {host} failed.",
                &args,
            ),
        ),
        _ => (
            tf(
                "externalEditor.alerts.waitingOne",
                "Changes to {name} are waiting for {host}",
                &args,
            ),
            t(
                "externalEditor.alerts.waitingText",
                "Reconnect to upload them.",
            ),
        ),
    };
    let note = if file.state == State::Waiting {
        Notification::info(text)
    } else {
        Notification::warning(text)
    }
    .title(title)
    .action(review_button(Some(file.id.clone())));
    push(note, cx);
}

/// A failure told to the user: `title` over the error's text.
pub fn notify_error(title: SharedString, err: &CommandError, cx: &mut App) {
    push(Notification::error(error_text(err)).title(title), cx);
}

/// A yes/no question; closing the dialog answers no.
pub fn confirm(
    title: SharedString,
    content: SharedString,
    yes: SharedString,
    danger: bool,
    window: &mut Window,
    cx: &mut App,
) -> oneshot::Receiver<bool> {
    let (tx, rx) = oneshot::channel();
    let answer = Rc::new(RefCell::new(Some(tx)));
    let settle = |answer: &Rc<RefCell<Option<oneshot::Sender<bool>>>>, value: bool| {
        if let Some(tx) = answer.borrow_mut().take() {
            let _ = tx.send(value);
        }
    };
    window.open_alert_dialog(cx, move |alert, _, _| {
        let (ok, cancel, closed) = (answer.clone(), answer.clone(), answer.clone());
        alert
            .confirm()
            .title(title.clone())
            .description(content.clone())
            .ok_text(yes.clone())
            .ok_variant(if danger {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Primary
            })
            .cancel_text(t("common.cancel", "Cancel"))
            .on_ok(move |_, _, _| {
                settle(&ok, true);
                true
            })
            .on_cancel(move |_, _, _| {
                settle(&cancel, false);
                true
            })
            .on_close(move |_, _, _| settle(&closed, false))
    });
    rx
}
