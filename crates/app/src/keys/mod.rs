//! The SSH keys page and its actions: generate, import, rename, copy the public key, forget a
//! remembered passphrase, delete, deploy to a host. Private keys never leave this machine;
//! passphrases only travel to the core, which keeps them in the keychain.
//!
//! The shell shows [`KeysPage`] for `Route::Keys`. The host editor uses [`KeyStore`],
//! [`picker::pick`] and [`import::open`].

mod deploy;
mod generate;
pub mod import;
pub mod picker;
mod store;
mod validate;

use std::cell::Cell;
use std::rc::Rc;

use carapace_core::config::{KeyAlgorithm, KeyOrigin};
use carapace_core::error::CommandError;
use carapace_core::key_edit::{self, KeyView};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};

pub use store::KeyStore;
pub use validate::same_path;

use crate::backend::BackendExt;
use crate::i18n::{error_text, t, tf};
use crate::manage::form_dialog::{self, Closer};
use crate::manage::notify_error;
use crate::ui::EmptyState;

fn stopped() -> CommandError {
    CommandError::new("unknown", "the operation stopped before it finished")
}

/// Empties secret inputs once the current window update is over.
fn clear_inputs(window: gpui_kit::AnyWindowHandle, inputs: Vec<Entity<InputState>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            for input in &inputs {
                input.update(cx, |i, cx| i.set_value("", window, cx));
            }
        });
    })
    .detach();
}

fn notify(note: Notification, cx: &mut App) {
    if let Some(window) = cx.active_window() {
        let _ = window.update(cx, |_, window, cx| window.push_notification(note, cx));
    }
}

pub fn type_label(key: &KeyView) -> String {
    match key.key.algorithm {
        KeyAlgorithm::Ed25519 => "Ed25519".to_owned(),
        KeyAlgorithm::Rsa => format!("RSA {}", key.key.bits.unwrap_or(4096)),
    }
}

/// Runs `op` on the core runtime, then reloads the key list and calls `then`.
fn call<T: Send + 'static>(
    op: impl std::future::Future<Output = Result<T, CommandError>> + Send + 'static,
    then: impl FnOnce(Result<T, CommandError>, &mut App) + 'static,
    cx: &mut App,
) {
    let run = cx.backend().spawn(op);
    cx.spawn(async move |cx| {
        let result = run.await.unwrap_or_else(|| Err(stopped()));
        cx.update(|cx| {
            store::refresh(cx);
            then(result, cx);
        });
    })
    .detach();
}

pub fn generate(window: &mut Window, cx: &mut App) {
    generate::open(window, cx);
}

pub fn import(window: &mut Window, cx: &mut App) {
    import::open(t("keys.page.import", "Import key"), None, None, window, cx);
}

pub fn copy_public_key(key: &KeyView, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(key.key.public_key.clone()));
    notify(
        Notification::success(key.key.name.clone())
            .title(t("keys.actions.copied", "Public key copied")),
        cx,
    );
}

pub fn forget_passphrase(key: &KeyView, cx: &mut App) {
    let b = cx.backend();
    let (store, secrets, id) = (b.store.clone(), b.secrets.clone(), key.key.id.clone());
    let name = key.key.name.clone();
    call(
        async move { key_edit::forget_passphrase(&store, &secrets, &id) },
        move |result, cx| match result {
            Ok(()) => notify(
                Notification::success(tf(
                    "keys.actions.forgottenText",
                    "The passphrase of {name} is no longer saved.",
                    &[("name", &name)],
                ))
                .title(t("keys.actions.forgotten", "Passphrase forgotten")),
                cx,
            ),
            Err(e) => notify_error(
                t("keys.actions.notForgotten", "Passphrase not forgotten"),
                &e,
                cx,
            ),
        },
        cx,
    );
}

struct RenameForm {
    input: Entity<InputState>,
    names: Vec<String>,
    own: String,
    error: Option<SharedString>,
    busy: bool,
}

impl Render for RenameForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut name = field()
            .label(t("keys.fields.name", "Name"))
            .required(true)
            .child(Input::new(&self.input));
        if let Some(e) = &self.error {
            name = name.error(e.clone());
        }
        v_form().child(name)
    }
}

pub fn rename(key: &KeyView, window: &mut Window, cx: &mut App) {
    let own = key.key.name.clone();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(own.clone()));
    let names = KeyStore::global(cx).read(cx).names();
    let form = cx.new(|cx| {
        cx.subscribe(&input, |f: &mut RenameForm, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e
                && f.error.take().is_some()
            {
                cx.notify();
            }
        })
        .detach();
        RenameForm {
            input: input.clone(),
            names,
            own,
            error: None,
            busy: false,
        }
    });
    let id = key.key.id.clone();
    let submit: form_dialog::Submit = {
        let form = form.clone();
        Rc::new(move |closer: &Closer, cx: &mut App| {
            let name = form.update(cx, |f, cx| {
                let value = f.input.read(cx).value().to_string();
                if f.busy {
                    return None;
                }
                if let Err(e) = validate::key_name(&value, &f.names, Some(&f.own)) {
                    f.error = Some(e);
                    cx.notify();
                    return None;
                }
                f.busy = true;
                Some(value.trim().to_owned())
            });
            let Some(name) = name else {
                return;
            };
            let b = cx.backend();
            let (store, secrets, id) = (b.store.clone(), b.secrets.clone(), id.clone());
            let (form, closer) = (form.clone(), closer.clone());
            call(
                async move { key_edit::rename(&store, &secrets, &id, &name) },
                move |result, cx| match result {
                    Ok(_) => closer.close(cx),
                    Err(e) => form.update(cx, |f, cx| {
                        f.busy = false;
                        f.error = Some(match e.code {
                            "already_exists" | "conflict" => t(
                                "keys.validation.nameTaken",
                                "A key with this name already exists",
                            ),
                            _ => error_text(&e),
                        });
                        cx.notify();
                    }),
                },
                cx,
            );
        })
    };
    let focus = input.focus_handle(cx);
    form_dialog::open(
        form_dialog::Spec {
            title: t("keys.actions.renameTitle", "Rename key"),
            submit_label: t("common.save", "Save"),
            danger: false,
        },
        form,
        focus,
        submit,
        window,
        cx,
    );
}

/// The checkbox is shown for generated keys only, ticked for the managed folder: a custom
/// folder is a shared place (~/.ssh) where other tools may rely on the file.
pub fn delete(key: &KeyView, window: &mut Window, cx: &mut App) {
    let key = key.clone();
    let generated = key.key.origin == KeyOrigin::Generated;
    let delete_files = Rc::new(Cell::new(key.key.managed));
    let file = validate::base_name(&key.key.path).to_owned();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let path = div()
            .font_family(mono)
            .text_sm()
            .child(key.key.path.clone());
        let body = if generated {
            let toggle = delete_files.clone();
            v_flex()
                .gap_1()
                .child(
                    Checkbox::new("key-delete-files")
                        .self_start()
                        .label(t("keys.delete.deleteFiles", "Also delete the key files"))
                        .checked(delete_files.get())
                        .on_click(move |checked, window, _| {
                            toggle.set(*checked);
                            window.refresh();
                        }),
                )
                .child(path)
                .child(div().text_sm().text_color(muted).child(format!(
                    "{} {}",
                    tf("keys.delete.pubFile", "and {file}.pub.", &[("file", &file)]),
                    if key.key.managed {
                        t(
                            "keys.delete.managedNote",
                            "Servers that trust this key can no longer be reached with it.",
                        )
                    } else {
                        t("keys.delete.sharedNote", "Other tools may use this key.")
                    }
                )))
        } else {
            v_flex()
                .gap_1()
                .child(div().text_sm().text_color(muted).child(t(
                    "keys.delete.importedNote",
                    "The file stays where it is: it was imported, not generated here.",
                )))
                .child(path)
        };
        let (id, chosen) = (key.key.id.clone(), delete_files.clone());
        alert
            .title(tf(
                "keys.actions.deleteTitle",
                "Delete key \"{name}\"?",
                &[("name", &key.key.name)],
            ))
            .description(t(
                "keys.delete.text",
                "The key is removed from the list and any saved passphrase is forgotten.",
            ))
            .child(div().mt_2().child(body))
            .show_cancel(true)
            .cancel_text(t("common.cancel", "Cancel"))
            .ok_text(t("common.delete", "Delete"))
            .ok_variant(ButtonVariant::Danger)
            .button_props(DialogButtonProps::default().on_ok(move |_, _, cx| {
                let files = generated && chosen.get();
                let b = cx.backend();
                let (store, secrets, id) = (b.store.clone(), b.secrets.clone(), id.clone());
                call(
                    async move { key_edit::delete(&store, &secrets, &id, files) },
                    |result, cx| {
                        if let Err(e) = result {
                            notify_error(t("keys.actions.notDeleted", "Key not deleted"), &e, cx);
                        }
                    },
                    cx,
                );
                true
            }))
    });
}

pub fn deploy(key: &KeyView, window: &mut Window, cx: &mut App) {
    deploy::open(key.clone(), window, cx);
}

/// The row actions, for the "…" button of each key.
fn key_menu(menu: PopupMenu, key: &KeyView) -> PopupMenu {
    let item = |label: SharedString, icon: IconName| PopupMenuItem::new(label).icon(icon);
    let (copy, dep, ren, forget, del) = (
        key.clone(),
        key.clone(),
        key.clone(),
        key.clone(),
        key.clone(),
    );
    let mut menu = menu
        .item(
            item(t("keys.page.menu.copy", "Copy public key"), IconName::Copy)
                .on_click(move |_, _, cx| copy_public_key(&copy, cx)),
        )
        .item(
            item(
                t("keys.page.menu.deploy", "Deploy to host…"),
                IconName::Upload,
            )
            .on_click(move |_, window, cx| deploy(&dep, window, cx)),
        )
        .item(
            item(t("common.rename", "Rename"), IconName::Pencil)
                .on_click(move |_, window, cx| rename(&ren, window, cx)),
        );
    if key.has_passphrase {
        menu = menu.item(
            item(
                t("keys.page.menu.forget", "Forget passphrase"),
                IconName::LockOpen,
            )
            .on_click(move |_, _, cx| forget_passphrase(&forget, cx)),
        );
    }
    menu.separator().item(
        item(t("common.delete", "Delete"), IconName::Trash)
            .on_click(move |_, window, cx| delete(&del, window, cx)),
    )
}

fn action_buttons() -> [Button; 2] {
    [
        Button::new("keys-generate")
            .primary()
            .small()
            .icon(IconName::Plus)
            .label(t("keys.page.generate", "Generate key"))
            .on_click(|_, window, cx| generate(window, cx)),
        Button::new("keys-import")
            .small()
            .icon(IconName::FileInput)
            .label(t("keys.page.import", "Import key"))
            .on_click(|_, window, cx| import(window, cx)),
    ]
}

pub struct KeysPage {
    store: Entity<KeyStore>,
}

impl KeysPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = KeyStore::global(cx);
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        store.update(cx, |s, cx| s.reload(cx));
        Self { store }
    }

    fn badges(key: &KeyView, cx: &App) -> impl IntoElement {
        let danger = cx.theme().danger;
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .flex_wrap()
            .when(key.key.encrypted, |d| {
                d.child(
                    Tag::info()
                        .small()
                        .child(t("keys.page.badges.encrypted", "Encrypted")),
                )
            })
            .when(key.has_passphrase, |d| {
                d.child(
                    Tag::success()
                        .small()
                        .child(t("keys.page.badges.passphraseSaved", "Passphrase saved")),
                )
            })
            .map(|d| {
                if key.key.origin == KeyOrigin::Imported {
                    d.child(
                        Tag::secondary()
                            .small()
                            .child(t("keys.page.badges.external", "External")),
                    )
                } else if !key.key.managed {
                    d.child(
                        Tag::secondary()
                            .small()
                            .child(t("keys.page.badges.customFolder", "Custom folder")),
                    )
                } else {
                    d
                }
            })
            .when_some(key.warning.as_ref(), |d, warning| {
                d.child(
                    // A full line of its own so a long warning wraps inside the cell.
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap_1()
                        .text_xs()
                        .text_color(danger)
                        .child(Icon::new(IconName::TriangleAlert).small().flex_none())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(error_text(&CommandError::new("warning", warning.clone()))),
                        ),
                )
            })
    }

    fn table(&self, cx: &App) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let head =
            |key: &'static str, english: &'static str| TableHead::new().child(t(key, english));
        let rows = self.store.read(cx).keys.iter().map(|key| {
            let id = key.key.id.clone();
            TableRow::new()
                .id(SharedString::from(format!("key-row-{id}")))
                .child(TableCell::new().child(div().font_semibold().child(key.key.name.clone())))
                .child(TableCell::new().child(type_label(key)))
                .child(
                    TableCell::new().child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .truncate()
                            .child(key.key.fingerprint.clone()),
                    ),
                )
                .child(
                    TableCell::new().child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .truncate()
                            .child(key.key.comment.clone()),
                    ),
                )
                .child(TableCell::new().child(Self::badges(key, cx)))
                .child(
                    TableCell::new().text_right().child(
                        Button::new(SharedString::from(format!("key-menu-{id}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Ellipsis)
                            .tooltip(tf(
                                "keys.page.rowMenu",
                                "Actions for {name}",
                                &[("name", &key.key.name)],
                            ))
                            .dropdown_menu(move |menu, _, cx| {
                                let found = KeyStore::global(cx)
                                    .read(cx)
                                    .keys
                                    .iter()
                                    .find(|k| k.key.id == id)
                                    .cloned();
                                match found {
                                    Some(key) => key_menu(menu, &key),
                                    None => menu,
                                }
                            }),
                    ),
                )
        });
        Table::new()
            .small()
            .accessibility_label(t("keys.page.title", "SSH keys"))
            .child(
                TableHeader::new().child(
                    TableRow::new()
                        .child(head("keys.page.columns.name", "Name"))
                        .child(head("keys.page.columns.type", "Type"))
                        .child(head("keys.page.columns.fingerprint", "Fingerprint"))
                        .child(head("keys.page.columns.comment", "Comment"))
                        .child(head("keys.page.columns.status", "Status"))
                        .child(
                            TableHead::new()
                                .text_right()
                                .child(t("keys.page.columns.actions", "Actions")),
                        ),
                ),
            )
            .child(TableBody::new().children(rows))
    }
}

impl Render for KeysPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let store = self.store.read(cx);
        let has_keys = !store.keys.is_empty();
        let body = if has_keys {
            self.table(cx).into_any_element()
        } else if store.loading && !store.loaded {
            div()
                .flex()
                .justify_center()
                .p_8()
                .child(Spinner::new())
                .into_any_element()
        } else if let Some(error) = &store.error {
            let reload = self.store.clone();
            EmptyState::new(t("keys.page.loadError", "SSH keys could not be loaded"))
                .icon(IconName::TriangleAlert)
                .description(error_text(error))
                .child(
                    Button::new("keys-retry")
                        .small()
                        .icon(IconName::RefreshCw)
                        .label(t("keys.page.retry", "Try again"))
                        .on_click(move |_, _, cx| reload.update(cx, |s, cx| s.reload(cx))),
                )
                .into_any_element()
        } else {
            EmptyState::new(t("keys.page.empty.title", "No SSH keys yet"))
                .icon(IconName::KeyRound)
                .description(t(
                    "keys.page.empty.text",
                    "Generate a new Ed25519 key, or import a private key you already have.",
                ))
                .children(action_buttons())
                .into_any_element()
        };
        div().id("keys-page").size_full().overflow_y_scrollbar().child(
            v_flex()
                .p_6()
                .gap_4()
                .child(
                    h_flex()
                        .gap_4()
                        .items_start()
                        .justify_between()
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_semibold()
                                        .child(t("keys.page.title", "SSH keys")),
                                )
                                .child(div().text_sm().text_color(muted).child(t(
                                    "keys.page.subtitle",
                                    "Generate or import private keys, then deploy their public key to a host. Private keys never leave this machine.",
                                ))),
                        )
                        .when(has_keys, |d| {
                            d.child(h_flex().gap_2().children(action_buttons()))
                        }),
                )
                .child(body),
        )
    }
}

#[cfg(test)]
mod tests;
