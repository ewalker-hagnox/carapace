//! The prompts of a connect: unknown host key, changed host key, password or passphrase.
//! Each opens a modal dialog and answers once through a channel. Closing a dialog any other
//! way than its explicit action (Escape, Enter, the close button, the backdrop, the window
//! going away) is the safe answer: reject, keep the stored key, no secret.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use carapace_core::ssh::Credential;
use futures::channel::oneshot;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::dialog::{DialogAction, DialogFooter, DialogId};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div,
};
use secrecy::SecretString;

use super::prompts::SecretPrompt;
use crate::i18n::{t, tf};

/// An open prompt: its dialog, and the answer once given.
pub struct Pending<T> {
    pub dialog: DialogId,
    pub answer: oneshot::Receiver<T>,
}

type Answer<T> = Rc<RefCell<Option<oneshot::Sender<T>>>>;

fn answer_channel<T>() -> (Answer<T>, oneshot::Receiver<T>) {
    let (tx, rx) = oneshot::channel();
    (Rc::new(RefCell::new(Some(tx))), rx)
}

/// Only the first answer counts.
fn settle<T>(answer: &Answer<T>, value: T) {
    if let Some(tx) = answer.borrow_mut().take() {
        let _ = tx.send(value);
    }
}

/// A button that closes the dialog with the safe answer.
fn dismiss<T: Default + 'static>(
    id: &'static str,
    label: SharedString,
    answer: &Answer<T>,
) -> Button {
    let answer = answer.clone();
    Button::new(id).label(label).on_click(move |_, window, cx| {
        settle(&answer, T::default());
        window.close_dialog(cx);
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyQuestion {
    pub hostname: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedKey {
    pub hostname: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub known: Vec<String>,
}

fn mono(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .child(text.into())
        .into_any_element()
}

/// Unknown host key: `true` only when the user picks "Accept and connect".
pub fn ask_host_key(question: HostKeyQuestion, window: &mut Window, cx: &mut App) -> Pending<bool> {
    let accept = t("hostKeyDialog.unknown.acceptConnect", "Accept and connect");
    ask_host_key_to(question, accept, window, cx)
}

/// [`ask_host_key`] for a connection test: "Accept and test".
pub fn ask_test_host_key(
    question: HostKeyQuestion,
    window: &mut Window,
    cx: &mut App,
) -> Pending<bool> {
    let accept = t("hostKeyDialog.unknown.acceptTest", "Accept and test");
    ask_host_key_to(question, accept, window, cx)
}

fn ask_host_key_to(
    question: HostKeyQuestion,
    accept_label: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Pending<bool> {
    let (answer, rx) = answer_channel();
    let dialog = window.open_dialog(cx, move |dialog, _, cx| {
        let host = format!("{}:{}", question.hostname, question.port);
        let accept = answer.clone();
        let ok = answer.clone();
        let cancel = answer.clone();
        let closed = answer.clone();
        dialog
            .title(t("hostKeyDialog.unknown.title", "Unknown host key"))
            .child(
                v_flex()
                    .gap_3()
                    .child(Alert::warning(
                        "host-key-warning",
                        tf(
                            "hostKeyDialog.unknown.warning",
                            "The authenticity of {host} cannot be established. Compare the fingerprint with one obtained from the server administrator before connecting.",
                            &[("host", &host)],
                        ),
                    ))
                    .child(
                        DescriptionList::vertical()
                            .columns(1)
                            .item(t("hostKeyDialog.host", "Host"), mono(host.clone(), cx), 1)
                            .item(
                                t("hostKeyDialog.algorithm", "Algorithm"),
                                mono(question.algorithm.clone(), cx),
                                1,
                            )
                            .item(
                                t("hostKeyDialog.fingerprint", "Fingerprint"),
                                mono(question.fingerprint.clone(), cx),
                                1,
                            ),
                    ),
            )
            .footer(
                // Reject comes first: it takes the focus when the dialog opens.
                DialogFooter::new()
                    .child(dismiss(
                        "host-key-reject",
                        t("hostKeyDialog.unknown.reject", "Reject"),
                        &answer,
                    ))
                    .child(
                        Button::new("host-key-accept")
                            .primary()
                            .label(accept_label.clone())
                            .on_click(move |_, window, cx| {
                                settle(&accept, true);
                                window.close_dialog(cx);
                            }),
                    ),
            )
            // Enter confirms the dialog's default action, which here is the safe one.
            .on_ok(move |_, _, _| {
                settle(&ok, false);
                true
            })
            .on_cancel(move |_, _, _| {
                settle(&cancel, false);
                true
            })
            .on_close(move |_, _, _| settle(&closed, false))
    });
    Pending { dialog, answer: rx }
}

/// Changed host key: `true` only when the user picks "Replace stored key".
pub fn confirm_replace(changed: ChangedKey, window: &mut Window, cx: &mut App) -> Pending<bool> {
    let (answer, rx) = answer_channel();
    let dialog = window.open_dialog(cx, move |dialog, _, cx| {
        let host = format!("{}:{}", changed.hostname, changed.port);
        let replace = answer.clone();
        let ok = answer.clone();
        let cancel = answer.clone();
        let closed = answer.clone();
        let known = v_flex()
            .font_family(cx.theme().mono_font_family.clone())
            .children(changed.known.iter().map(|f| SharedString::from(f.clone())))
            .into_any_element();
        dialog
            .title(t("hostKeyDialog.changed.title", "Host key has changed"))
            .child(
                v_flex()
                    .gap_3()
                    .child(Alert::error(
                        "host-key-changed-warning",
                        tf(
                            "hostKeyDialog.changed.warning",
                            "The key presented by {host} does not match the stored one. Someone may be intercepting the connection (man-in-the-middle), or the server was reinstalled. The connection was not made.",
                            &[("host", &host)],
                        ),
                    ))
                    .child(
                        DescriptionList::vertical()
                            .columns(1)
                            .item(t("hostKeyDialog.host", "Host"), mono(host.clone(), cx), 1)
                            .item(
                                t("hostKeyDialog.algorithm", "Algorithm"),
                                mono(changed.algorithm.clone(), cx),
                                1,
                            )
                            .item(t("hostKeyDialog.changed.known", "Known"), known, 1)
                            .item(
                                t("hostKeyDialog.changed.presented", "Presented"),
                                mono(changed.fingerprint.clone(), cx),
                                1,
                            ),
                    ),
            )
            .footer(
                // Close comes first: it takes the focus when the dialog opens.
                DialogFooter::new()
                    .child(
                        dismiss("host-key-close", t("common.close", "Close"), &answer),
                    )
                    .child(
                        Button::new("host-key-replace")
                            .danger()
                            .label(t("hostKeyDialog.changed.replace", "Replace stored key"))
                            .on_click(move |_, window, cx| {
                                settle(&replace, true);
                                window.close_dialog(cx);
                            }),
                    ),
            )
            .on_ok(move |_, _, _| {
                settle(&ok, false);
                true
            })
            .on_cancel(move |_, _, _| {
                settle(&cancel, false);
                true
            })
            .on_close(move |_, _, _| settle(&closed, false))
    });
    Pending { dialog, answer: rx }
}

/// Password or passphrase for `subject` (`user@host:port` or a key path). `None` when the
/// dialog is closed without submitting. The typed value leaves the field when submitted.
pub fn ask_secret(
    prompt: SecretPrompt,
    subject: String,
    window: &mut Window,
    cx: &mut App,
) -> Pending<Option<Credential>> {
    secret_dialog(prompt, subject, false, window, cx)
}

/// [`ask_secret`] for a connection test: the value is used once and never remembered.
pub fn ask_test_secret(
    prompt: SecretPrompt,
    subject: String,
    window: &mut Window,
    cx: &mut App,
) -> Pending<Option<Credential>> {
    secret_dialog(prompt, subject, true, window, cx)
}

fn secret_dialog(
    prompt: SecretPrompt,
    subject: String,
    for_test: bool,
    window: &mut Window,
    cx: &mut App,
) -> Pending<Option<Credential>> {
    let (answer, rx) = answer_channel();
    let input = cx.new(|cx| InputState::new(window, cx).masked(true));
    let remember = Rc::new(Cell::new(false));
    let error: Rc<RefCell<Option<SharedString>>> = Rc::default();
    let first = Cell::new(true);
    let submit = {
        let input = input.clone();
        let remember = remember.clone();
        let error = error.clone();
        let answer = answer.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| -> bool {
            let value = input.read(cx).value();
            if let Some(message) = prompt.validate(&value) {
                *error.borrow_mut() = Some(message);
                window.refresh();
                return false;
            }
            let secret = SecretString::from(value.to_string());
            drop(value);
            input.update(cx, |input, cx| input.set_value("", window, cx));
            settle(
                &answer,
                Some(Credential {
                    secret,
                    remember: !for_test && remember.get(),
                }),
            );
            true
        })
    };
    let dialog = window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        let ok = submit.clone();
        let cancel = answer.clone();
        let closed = answer.clone();
        let toggle = remember.clone();
        let field = prompt.field();
        dialog
            .title(prompt.title())
            .child(
                v_flex()
                    .gap_3()
                    .child(mono(subject.clone(), cx))
                    .children(
                        prompt
                            .error()
                            .map(|message| Alert::error("credential-error", message)),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().child(field.clone()))
                            .child(
                                Input::new(&input)
                                    .id("credential-secret")
                                    .aria_label(field)
                                    .mask_toggle(),
                            )
                            .children(error.borrow().clone().map(|message| {
                                div().text_sm().text_color(cx.theme().danger).child(message)
                            })),
                    )
                    .child(if for_test {
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(t(
                                "credentialDialog.testNote",
                                "Used for this test only. It is not saved.",
                            ))
                            .into_any_element()
                    } else {
                        Checkbox::new("credential-remember")
                            .self_start()
                            .label(t(
                                "credentialDialog.remember",
                                "Remember in the system keychain",
                            ))
                            .checked(remember.get())
                            .on_click(move |checked, window, _| {
                                toggle.set(*checked);
                                window.refresh();
                            })
                            .into_any_element()
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(dismiss(
                        "credential-cancel",
                        t("common.cancel", "Cancel"),
                        &answer,
                    ))
                    .child(
                        DialogAction::new().child(
                            Button::new("credential-submit")
                                .primary()
                                .label(if for_test {
                                    t("credentialDialog.test", "Test")
                                } else {
                                    t("credentialDialog.connect", "Connect")
                                }),
                        ),
                    ),
            )
            .on_ok(move |_, window, cx| ok(window, cx))
            .on_cancel(move |_, _, _| {
                settle(&cancel, None);
                true
            })
            .on_close(move |_, _, _| settle(&closed, None))
    });
    Pending { dialog, answer: rx }
}
