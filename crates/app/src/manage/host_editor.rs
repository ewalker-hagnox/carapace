//! The host editor, in a workspace tab: name, address, user, authentication and the collection
//! it sits in. Password and passphrase fields only take a secret variable reference (or nothing,
//! to be asked when connecting); the values themselves live in the keychain.

use std::sync::atomic::{AtomicUsize, Ordering};

use carapace_core::config::model::AuthMethod;
use carapace_core::config::{HostInput, Node};
use carapace_core::edit;
use carapace_core::error::CommandError;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, field, v_form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectItem, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _,
};

use super::{name_taken, not_saved, validate};
use crate::backend::BackendExt;
use crate::i18n::{error_text, t, tf};
use crate::model::AppModel;
use crate::shell::workspace::{TabInfo, TabItem, Workspace};
use crate::ui::DotStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthKind {
    #[default]
    Password,
    Key,
    Agent,
}

const AUTH_KINDS: [AuthKind; 3] = [AuthKind::Password, AuthKind::Key, AuthKind::Agent];

/// The form's values as typed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostDraft {
    pub name: String,
    pub hostname: String,
    pub port: String,
    pub username: String,
    pub auth: AuthKind,
    pub key_path: String,
    pub password: String,
    pub passphrase: String,
}

/// One message per invalid field.
#[derive(Debug, Default, PartialEq)]
pub struct DraftErrors {
    pub name: Option<SharedString>,
    pub hostname: Option<SharedString>,
    pub port: Option<SharedString>,
    pub username: Option<SharedString>,
    pub key_path: Option<SharedString>,
    pub password: Option<SharedString>,
    pub passphrase: Option<SharedString>,
}

impl DraftErrors {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn reference(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

impl HostDraft {
    pub fn check(&self) -> DraftErrors {
        let key = self.auth == AuthKind::Key;
        let password = self.auth == AuthKind::Password;
        DraftErrors {
            name: validate::name(&t("projectTree.hostDialog.fields.name", "Name"), &self.name)
                .err(),
            hostname: validate::hostname(&self.hostname).err(),
            port: validate::port(&self.port).err(),
            username: validate::username(&self.username).err(),
            key_path: key
                .then(|| validate::key_path(&self.key_path).err())
                .flatten(),
            password: password
                .then(|| {
                    validate::secret_reference(
                        &t("projectTree.hostDialog.fields.password", "Password"),
                        &self.password,
                    )
                    .err()
                })
                .flatten(),
            passphrase: key
                .then(|| {
                    validate::secret_reference(
                        &t("projectTree.hostDialog.fields.passphrase", "Passphrase"),
                        &self.passphrase,
                    )
                    .err()
                })
                .flatten(),
        }
    }

    pub fn to_input(&self) -> HostInput {
        let auth = match self.auth {
            AuthKind::Password => AuthMethod::Password {
                password: reference(&self.password),
            },
            AuthKind::Key => AuthMethod::Key {
                key_path: self.key_path.trim().to_owned(),
                passphrase: reference(&self.passphrase),
            },
            AuthKind::Agent => AuthMethod::Agent,
        };
        HostInput {
            name: self.name.trim().to_owned(),
            hostname: self.hostname.trim().to_owned(),
            port: self.port.trim().to_owned(),
            username: self.username.trim().to_owned(),
            auth,
        }
    }
}

#[derive(Clone)]
struct Location {
    /// Empty for the top level of the scope.
    id: String,
    title: SharedString,
}

impl SelectItem for Location {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &String {
        &self.id
    }
}

/// The top level, then every collection of the scope as "Parent / Child".
fn locations(model: &AppModel, project_id: Option<&str>) -> Vec<Location> {
    fn walk(
        model: &AppModel,
        project_id: Option<&str>,
        parent: Option<&str>,
        prefix: &str,
        out: &mut Vec<Location>,
    ) {
        for node in model.children(project_id, parent) {
            if let Node::Collection(c) = node {
                let title = if prefix.is_empty() {
                    c.name.clone()
                } else {
                    format!("{prefix} / {}", c.name)
                };
                out.push(Location {
                    id: c.id.clone(),
                    title: title.clone().into(),
                });
                walk(model, project_id, Some(&c.id), &title, out);
            }
        }
    }
    let scope = match project_id.and_then(|id| model.project(id)) {
        Some(p) => p.name.clone(),
        None => t("common.home", "Home").to_string(),
    };
    let mut out = vec![Location {
        id: String::new(),
        title: tf(
            "projectTree.topLevel",
            "{scope} (top level)",
            &[("scope", &scope)],
        ),
    }];
    walk(model, project_id, None, "", &mut out);
    out
}

pub struct HostEditor {
    /// `None` until the host exists.
    host_id: Option<String>,
    tab: SharedString,
    project_id: Option<String>,
    /// The collection the host is in when the editor opened.
    parent_id: Option<String>,
    name: Entity<InputState>,
    hostname: Entity<InputState>,
    port: Entity<InputState>,
    username: Entity<InputState>,
    key_path: Entity<InputState>,
    password: Entity<InputState>,
    passphrase: Entity<InputState>,
    auth: AuthKind,
    location: Entity<SelectState<Vec<Location>>>,
    title: SharedString,
    /// Field errors show once a save was tried.
    tried: bool,
    conflict: bool,
    error: Option<SharedString>,
    saving: bool,
    save_task: Task<()>,
    _watch: Vec<Subscription>,
}

fn text_input(
    value: String,
    placeholder: Option<SharedString>,
    window: &mut Window,
    cx: &mut Context<HostEditor>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let state = InputState::new(window, cx).default_value(value);
        match placeholder {
            Some(p) => state.placeholder(p),
            None => state,
        }
    })
}

impl HostEditor {
    fn new(
        tab: SharedString,
        host_id: Option<String>,
        project_id: Option<String>,
        parent_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let model = AppModel::global(cx);
        let host = host_id
            .as_deref()
            .and_then(|id| model.read(cx).node(id))
            .and_then(Node::as_host)
            .cloned();
        let mut draft = HostDraft {
            port: "22".into(),
            ..HostDraft::default()
        };
        if let Some(h) = &host {
            draft.name = h.name.clone();
            draft.hostname = h.hostname.clone();
            draft.port = h.port.clone();
            draft.username = h.username.clone();
            match &h.auth {
                AuthMethod::Password { password } => {
                    draft.password = password.clone().unwrap_or_default();
                }
                AuthMethod::Key {
                    key_path,
                    passphrase,
                } => {
                    draft.auth = AuthKind::Key;
                    draft.key_path = key_path.clone();
                    draft.passphrase = passphrase.clone().unwrap_or_default();
                }
                AuthMethod::Agent => draft.auth = AuthKind::Agent,
            }
        }
        let ask = || Some(t("projectTree.hostDialog.ask", "Ask when connecting"));
        let name = text_input(draft.name, None, window, cx);
        name.update(cx, |input, cx| input.focus(window, cx));
        let hostname = text_input(draft.hostname, None, window, cx);
        let port = text_input(draft.port, None, window, cx);
        let username = text_input(draft.username, None, window, cx);
        let key_path = text_input(draft.key_path, None, window, cx);
        let password = text_input(draft.password, ask(), window, cx);
        let passphrase = text_input(draft.passphrase, ask(), window, cx);
        let (project_id, parent_id) = match &host {
            Some(h) => (h.project_id.clone(), h.parent_id.clone()),
            None => (project_id, parent_id),
        };
        let items = locations(model.read(cx), project_id.as_deref());
        let selected = items
            .iter()
            .position(|l| Some(l.id.as_str()) == parent_id.as_deref())
            .unwrap_or(0);
        let location =
            cx.new(|cx| SelectState::new(items, Some(IndexPath::new(selected)), window, cx));
        let watch = [
            &name,
            &hostname,
            &port,
            &username,
            &key_path,
            &password,
            &passphrase,
        ]
        .into_iter()
        .map(|input| {
            cx.subscribe(input, |this: &mut Self, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.conflict = false;
                    cx.notify();
                }
            })
        })
        .collect();
        Self {
            title: host.as_ref().map_or_else(
                || t("projectTree.actions.newHost", "New host"),
                |h| h.name.clone().into(),
            ),
            host_id,
            tab,
            project_id,
            parent_id,
            name,
            hostname,
            port,
            username,
            key_path,
            password,
            passphrase,
            auth: draft.auth,
            location,
            tried: false,
            conflict: false,
            error: None,
            saving: false,
            save_task: Task::ready(()),
            _watch: watch,
        }
    }

    fn draft(&self, cx: &App) -> HostDraft {
        let v = |i: &Entity<InputState>| i.read(cx).value().to_string();
        HostDraft {
            name: v(&self.name),
            hostname: v(&self.hostname),
            port: v(&self.port),
            username: v(&self.username),
            auth: self.auth,
            key_path: v(&self.key_path),
            password: v(&self.password),
            passphrase: v(&self.passphrase),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tried = true;
        let draft = self.draft(cx);
        if self.saving || !draft.check().is_empty() {
            cx.notify();
            return;
        }
        let input = draft.to_input();
        let parent = self
            .location
            .read(cx)
            .selected_value()
            .filter(|id| !id.is_empty())
            .cloned();
        let backend = cx.backend();
        let (store, secrets, ssh, analytics) = (
            backend.store.clone(),
            backend.secrets.clone(),
            backend.ssh.clone(),
            backend.analytics.clone(),
        );
        let (host_id, project_id, moved) = (
            self.host_id.clone(),
            self.project_id.clone(),
            parent != self.parent_id,
        );
        let save = backend.spawn(async move {
            match host_id {
                None => edit::create_host_in(
                    &store,
                    Some(&analytics),
                    project_id.as_deref(),
                    parent.as_deref(),
                    &input,
                )
                .map(|_| ()),
                Some(id) => {
                    edit::update_host(&store, &secrets, &id, &input)?;
                    if moved {
                        edit::move_node(
                            &store,
                            &secrets,
                            &ssh,
                            &id,
                            project_id.as_deref(),
                            parent.as_deref(),
                        )
                        .await?;
                    }
                    Ok(())
                }
            }
        });
        self.saving = true;
        self.error = None;
        cx.notify();
        self.save_task = cx.spawn_in(window, async move |this, cx| {
            let result = save.await.unwrap_or_else(|| {
                Err(CommandError::new(
                    "unknown",
                    "the save stopped before it finished",
                ))
            });
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        AppModel::global(cx).update(cx, |m, cx| m.reload(cx));
                        close_tab(&this.tab, cx);
                    }
                    Err(e) if matches!(e.code, "conflict" | "already_exists") => {
                        this.conflict = true;
                    }
                    Err(e) => this.error = Some(error_text(&e)),
                }
                cx.notify();
            });
        });
    }
}

impl TabItem for HostEditor {
    fn tab_info(&self, _: &App) -> TabInfo {
        TabInfo {
            title: self.title.clone(),
            status: DotStatus::Idle,
            host_id: self.host_id.clone(),
        }
    }
}

fn labelled(
    label: SharedString,
    input: &Entity<InputState>,
    error: Option<SharedString>,
    show: bool,
) -> Field {
    let f = field().label(label).child(Input::new(input));
    match error {
        Some(e) if show => f.error(e),
        _ => f,
    }
}

impl Render for HostEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let errors = self.draft(cx).check();
        let show = self.tried;
        let this = cx.entity().downgrade();
        let (save, cancel) = (this.clone(), this.clone());
        let name_error = if self.conflict {
            Some(name_taken("host"))
        } else {
            errors.name
        };
        let auth_index = AUTH_KINDS.iter().position(|a| *a == self.auth);
        let mut form = v_form()
            .child(labelled(
                t("projectTree.hostDialog.fields.name", "Name"),
                &self.name,
                name_error,
                show || self.conflict,
            ))
            .child(labelled(
                t("projectTree.hostDialog.fields.hostname", "Hostname"),
                &self.hostname,
                errors.hostname,
                show,
            ))
            .child(labelled(
                t("projectTree.hostDialog.fields.port", "Port"),
                &self.port,
                errors.port,
                show,
            ))
            .child(labelled(
                t("projectTree.hostDialog.fields.username", "Username"),
                &self.username,
                errors.username,
                show,
            ))
            .child(
                field()
                    .label(t("projectTree.hostDialog.authentication", "Authentication"))
                    .child(
                        RadioGroup::horizontal("host-auth")
                            .child(
                                Radio::new("auth-password")
                                    .label(t("common.auth.password", "Password")),
                            )
                            .child(
                                Radio::new("auth-key")
                                    .label(t("common.auth.key", "Private key file")),
                            )
                            .child(
                                Radio::new("auth-agent").label(t("common.auth.agent", "SSH agent")),
                            )
                            .selected_index(auth_index)
                            .on_change(move |ix, _, cx| {
                                let _ = this.update(cx, |e, cx| {
                                    e.auth = AUTH_KINDS[*ix];
                                    cx.notify();
                                });
                            }),
                    ),
            );
        form = match self.auth {
            AuthKind::Password => form.child(
                labelled(
                    t("projectTree.hostDialog.fields.password", "Password"),
                    &self.password,
                    errors.password,
                    show,
                )
                .description(t(
                    "projectTree.hostDialog.passwordHint",
                    "Pick a secret variable (defined in Project variables or Global variables) or be asked when connecting.",
                )),
            ),
            AuthKind::Key => form
                .child(labelled(
                    t("projectTree.hostDialog.fields.keyPath", "Key path"),
                    &self.key_path,
                    errors.key_path,
                    show,
                ))
                .child(
                    labelled(
                        t("projectTree.hostDialog.fields.passphrase", "Passphrase"),
                        &self.passphrase,
                        errors.passphrase,
                        show,
                    )
                    .description(t(
                        "projectTree.hostDialog.passphraseHint",
                        "Only for an encrypted key. Pick a secret variable (defined in Project variables or Global variables) or be asked when needed.",
                    )),
                ),
            AuthKind::Agent => form,
        };
        form = form.child(
            field()
                .label(t("manage.hostEditor.location", "Location"))
                .child(Select::new(&self.location)),
        );
        div()
            .id("host-editor")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .p_6()
                    .gap_4()
                    .max_w(gpui_kit::rems(40.))
                    .child(div().text_xl().font_semibold().child(self.title.clone()))
                    .child(div().text_sm().text_color(muted).child(tf(
                        "projectTree.hostDialog.note",
                        "Fields accept variables such as {example}; write {escape} for a literal {dollar}.",
                        &[("example", "${host}"), ("escape", "$$"), ("dollar", "$")],
                    )))
                    .child(form)
                    .when_some(self.error.clone(), |d, e| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(danger)
                                .child(format!("{}: {e}", not_saved("host"))),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("host-save")
                                    .primary()
                                    .label(t("common.save", "Save"))
                                    .loading(self.saving)
                                    .on_click(move |_, window, cx| {
                                        let _ = save.update(cx, |e, cx| e.save(window, cx));
                                    }),
                            )
                            .child(
                                Button::new("host-cancel")
                                    .label(t("common.cancel", "Cancel"))
                                    .on_click(move |_, _, cx| {
                                        if let Some(e) = cancel.upgrade() {
                                            let tab = e.read(cx).tab.clone();
                                            close_tab(&tab, cx);
                                        }
                                    }),
                            ),
                    ),
            )
    }
}

fn close_tab(tab: &SharedString, cx: &mut App) {
    Workspace::global(cx).update(cx, |w, cx| {
        if let Some(i) = w.tabs.iter().position(|t| &t.key == tab) {
            w.close(i, cx);
        }
    });
}

/// Each new-host editor gets its own tab.
static NEW_EDITORS: AtomicUsize = AtomicUsize::new(0);

pub fn open_new(
    project_id: Option<String>,
    parent_id: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let n = NEW_EDITORS.fetch_add(1, Ordering::Relaxed);
    let key = SharedString::from(format!("host-editor:new:{n}"));
    Workspace::global(cx).update(cx, |w, cx| {
        w.open(
            key.clone(),
            |cx| cx.new(|cx| HostEditor::new(key, None, project_id, parent_id, window, cx)),
            cx,
        )
    });
}

pub fn open_edit(host_id: String, window: &mut Window, cx: &mut App) {
    let key = SharedString::from(format!("host-editor:{host_id}"));
    Workspace::global(cx).update(cx, |w, cx| {
        w.open(
            key.clone(),
            |cx| cx.new(|cx| HostEditor::new(key, Some(host_id), None, None, window, cx)),
            cx,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> HostDraft {
        HostDraft {
            name: " db ".into(),
            hostname: "${host}".into(),
            port: "22".into(),
            username: "admin".into(),
            ..HostDraft::default()
        }
    }

    #[test]
    fn a_valid_draft_becomes_a_trimmed_host_input() {
        let d = draft();
        assert!(d.check().is_empty());
        let input = d.to_input();
        assert_eq!(input.name, "db");
        assert_eq!(input.auth, AuthMethod::Password { password: None });
    }

    #[test]
    fn password_and_passphrase_are_references_only() {
        let mut d = draft();
        d.password = "hunter2".into();
        assert!(d.check().password.is_some());
        d.password = "${db_pw}".into();
        assert!(d.check().is_empty());
        assert_eq!(
            d.to_input().auth,
            AuthMethod::Password {
                password: Some("${db_pw}".into())
            }
        );
        d.auth = AuthKind::Key;
        assert!(d.check().key_path.is_some(), "a key needs its path");
        d.key_path = "/keys/id".into();
        d.passphrase = "plain".into();
        assert!(d.check().passphrase.is_some());
        d.passphrase = String::new();
        assert!(d.check().is_empty());
        assert_eq!(
            d.to_input().auth,
            AuthMethod::Key {
                key_path: "/keys/id".into(),
                passphrase: None
            }
        );
    }

    #[test]
    fn fields_of_other_auth_kinds_are_not_checked() {
        let mut d = draft();
        d.auth = AuthKind::Agent;
        d.key_path = "relative".into();
        d.password = "plain".into();
        assert!(d.check().is_empty());
        assert_eq!(d.to_input().auth, AuthMethod::Agent);
    }

    #[test]
    fn every_field_reports_its_own_error() {
        let d = HostDraft {
            port: "0".into(),
            username: "a b".into(),
            ..HostDraft::default()
        };
        let e = d.check();
        assert!(e.name.is_some() && e.hostname.is_some());
        assert!(e.port.is_some() && e.username.is_some());
    }
}
