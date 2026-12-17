use std::time::Duration;

use futures::channel::oneshot;
use gpui_kit::base::Root;
use gpui_kit::test::{TestAppContextExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, IntoElement, Render, TestAppContext, Window, div,
};
use secrecy::ExposeSecret as _;

use super::dialogs::{self, ChangedKey, HostKeyQuestion, Pending};
use super::prompts::{SecretKind, SecretPrompt};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let handle = cx.add_window(|window, cx| {
        let view = cx.new(|_| Blank);
        Root::new(view, window, cx)
    });
    handle.into()
}

fn open<T: 'static>(
    handle: AnyWindowHandle,
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui_kit::App) -> Pending<T>,
) -> oneshot::Receiver<T> {
    let pending = cx
        .update_window(handle, |_, window, cx| build(window, cx))
        .unwrap();
    cx.run_until_parked();
    pending.answer
}

async fn settled(handle: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.wait_for(handle, Duration::from_secs(2), |window, _| {
        window.try_find("dialog").is_none()
    })
    .await;
}

fn question() -> HostKeyQuestion {
    HostKeyQuestion {
        hostname: "example.test".into(),
        port: 2222,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:abc".into(),
    }
}

fn changed() -> ChangedKey {
    ChangedKey {
        hostname: "example.test".into(),
        port: 22,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:new".into(),
        known: vec!["SHA256:old".into()],
    }
}

fn act(
    handle: AnyWindowHandle,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App),
) {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn unknown_key_is_trusted_only_by_its_accept_button(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut answer = open(handle, cx, |w, cx| dialogs::ask_host_key(question(), w, cx));
    act(handle, cx, |w, cx| w.click("host-key-accept", cx));
    settled(handle, cx).await;
    assert_eq!(answer.try_recv(), Ok(Some(true)));
}

#[gpui_kit::test]
async fn unknown_key_is_rejected_by_escape_enter_and_reject(cx: &mut TestAppContext) {
    let handle = window(cx);
    for key in ["escape", "enter"] {
        let mut answer = open(handle, cx, |w, cx| dialogs::ask_host_key(question(), w, cx));
        act(handle, cx, |w, cx| w.press(key, cx));
        settled(handle, cx).await;
        assert_eq!(answer.try_recv(), Ok(Some(false)), "{key}");
    }
    let mut answer = open(handle, cx, |w, cx| dialogs::ask_host_key(question(), w, cx));
    act(handle, cx, |w, cx| {
        assert_eq!(w.find("host-key-reject").focused(), Some(true));
        w.click("host-key-reject", cx)
    });
    settled(handle, cx).await;
    assert_eq!(answer.try_recv(), Ok(Some(false)));
}

#[gpui_kit::test]
async fn a_dialog_closed_from_outside_rejects(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut answer = open(handle, cx, |w, cx| dialogs::ask_host_key(question(), w, cx));
    act(handle, cx, |w, cx| {
        use gpui_kit::component::WindowExt as _;
        w.close_all_dialogs(cx)
    });
    settled(handle, cx).await;
    assert!(!matches!(answer.try_recv(), Ok(Some(true))));
}

#[gpui_kit::test]
async fn a_changed_key_is_replaced_only_on_request(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut answer = open(handle, cx, |w, cx| {
        dialogs::confirm_replace(changed(), w, cx)
    });
    act(handle, cx, |w, cx| w.press("escape", cx));
    settled(handle, cx).await;
    assert_eq!(answer.try_recv(), Ok(Some(false)));

    let mut answer = open(handle, cx, |w, cx| {
        dialogs::confirm_replace(changed(), w, cx)
    });
    act(handle, cx, |w, cx| w.click("host-key-replace", cx));
    settled(handle, cx).await;
    assert_eq!(answer.try_recv(), Ok(Some(true)));
}

fn password() -> SecretPrompt {
    SecretPrompt {
        kind: SecretKind::Password,
        refused: true,
    }
}

#[gpui_kit::test]
async fn the_typed_secret_comes_back_with_the_remember_choice(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut answer = open(handle, cx, |w, cx| {
        dialogs::ask_secret(password(), "me@example.test:22".into(), w, cx)
    });
    act(handle, cx, |w, cx| {
        w.input("s3cret", cx);
        w.click("credential-remember", cx);
    });
    act(handle, cx, |w, cx| w.click("credential-submit", cx));
    settled(handle, cx).await;
    let credential = answer.try_recv().unwrap().unwrap().unwrap();
    assert_eq!(credential.secret.expose_secret(), "s3cret");
    assert!(credential.remember);
}

#[gpui_kit::test]
async fn enter_in_the_field_submits(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut answer = open(handle, cx, |w, cx| {
        dialogs::ask_secret(password(), "me@example.test:22".into(), w, cx)
    });
    act(handle, cx, |w, cx| {
        w.input("pw", cx);
        w.press("enter", cx);
    });
    settled(handle, cx).await;
    let credential = answer.try_recv().unwrap().unwrap().unwrap();
    assert_eq!(credential.secret.expose_secret(), "pw");
    assert!(!credential.remember);
}

#[gpui_kit::test]
async fn an_empty_secret_is_not_submitted_and_cancel_gives_none(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut answer = open(handle, cx, |w, cx| {
        dialogs::ask_secret(password(), "me@example.test:22".into(), w, cx)
    });
    act(handle, cx, |w, cx| w.click("credential-submit", cx));
    cx.update_window(handle, |_, w, _| assert!(w.try_find("dialog").is_some()))
        .unwrap();
    assert!(matches!(answer.try_recv(), Ok(None)));
    act(handle, cx, |w, cx| w.press("escape", cx));
    settled(handle, cx).await;
    assert!(matches!(answer.try_recv(), Ok(Some(None))));
}

#[gpui_kit::test]
async fn views_observing_the_registry_see_its_changes(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;

    use carapace_core::ssh::EndReason;

    use super::registry::init_for_tests;
    use crate::ui::DotStatus;

    let connections = cx.update(init_for_tests);
    let seen = Rc::new(Cell::new(0));
    let _observe = cx.update(|cx| {
        let seen = seen.clone();
        cx.observe(&connections, move |_, _| seen.set(seen.get() + 1))
    });
    cx.update(|cx| {
        connections.update(cx, |c, cx| c.update_registry(cx, |r| r.start("h1", None)));
        connections.update(cx, |c, cx| {
            c.update_registry(cx, |r| r.ended("h1", EndReason::Lost))
        });
    });
    cx.run_until_parked();
    assert!(seen.get() > 0);
    let dot = cx.read(|cx| connections.read(cx).registry.status("h1", None).dot);
    assert_eq!(dot, DotStatus::Lost);
}
