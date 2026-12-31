//! Servers that ask their own questions (keyboard-interactive), typed without a click: each
//! dialog has to take the focus from the one before.

use carapace_core::host_test::Draft;
use carapace_core::ssh::test_server::Round;

use super::*;
use crate::manage::host_test::{self, TestState, TestView};

fn code() -> Vec<Round> {
    vec![Round::one("Code:", false, "123")]
}

/// A shown answer: the host's password never answers it.
fn token() -> Vec<Round> {
    vec![Round::one("Token:", true, "456")]
}

impl Chain {
    fn answer(&self, text: &str, cx: &mut TestAppContext) {
        self.wait_for("interactive-submit", cx);
        cx.update_window(self.window, |_, w, cx| {
            w.input(text, cx);
            w.press("enter", cx);
        })
        .unwrap();
    }

    fn test(&self, i: usize, cx: &mut TestAppContext) -> Task<TestView> {
        let draft = cx.read(|cx| {
            let host = AppModel::global(cx).read(cx).host(&self.hosts[i]).unwrap();
            Draft {
                host: HostInput {
                    name: host.name.clone(),
                    hostname: host.hostname.clone(),
                    port: host.port.to_string(),
                    username: host.username.clone(),
                    auth: host.auth.clone(),
                    jump_host_id: host.jump_host_id.clone(),
                },
                project_id: None,
                host_id: Some(host.id.clone()),
                environment_id: None,
            }
        });
        cx.update_window(self.window, |_, w, cx| {
            w.spawn(cx, async move |cx| {
                host_test::run(draft, None, |_, _| {}, cx).await
            })
        })
        .unwrap()
    }
}

fn tested(task: Task<TestView>, cx: &mut TestAppContext) -> TestView {
    let done = cx.spawn(async move |_| task.await);
    poll(cx, "the end of the test", |_| done.is_ready());
    cx.foreground_executor().block_test(done)
}

#[gpui_kit::test]
fn a_typed_password_then_a_code_connect(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 140, &["db"]);
    c.servers[0].ask_second(code());
    let connect = c.connect(0, cx);
    c.type_password(cx);
    c.answer("wrong", cx);
    c.wait_for("interactive-refusal", cx);
    c.answer("123", cx);
    finish(connect, cx).unwrap();
    assert_eq!(c.dot(0, cx), DotStatus::Connected);
    assert_eq!(c.servers[0].answers(), [["wrong"], ["123"]]);
    assert_eq!(c.notifications(cx), 0);
    assert!(!c.shows("dialog", cx));
}

#[gpui_kit::test]
fn cancelled_questions_leave_the_connection_idle(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 141, &["db"]);
    c.servers[0].ask_only(token());
    let connect = c.connect(0, cx);
    c.type_password(cx);
    c.wait_for("interactive-cancel", cx);
    c.click("interactive-cancel", cx);
    assert!(finish(connect, cx).is_err());
    assert_eq!(c.dot(0, cx), DotStatus::Idle);
    assert_eq!(c.notifications(cx), 0);
    assert!(c.servers[0].answers().is_empty());
}

#[gpui_kit::test]
fn the_questions_of_a_jump_host_name_it(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 142, &["bastion", "db"]);
    c.servers[0].ask_second(code());
    c.servers[1].ask_only(token());
    let connect = c.connect(1, cx);
    c.type_password(cx);
    c.wait_for("interactive-hop", cx);
    assert!(c.word(1, cx).contains("bastion (1 of 2)"));
    c.answer("123", cx);
    poll(cx, "the host", |cx| c.word(1, cx).contains("db (2 of 2)"));
    c.type_password(cx);
    c.answer("456", cx);
    finish(connect, cx).unwrap();
    assert_eq!(c.servers[0].answers(), [["123"]]);
    assert_eq!(c.servers[1].answers(), [["456"]]);
}

#[gpui_kit::test]
fn a_test_of_a_host_asks_the_same_questions(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 144, &["bastion", "db"]);
    c.save_password(0, cx);
    c.save_password(1, cx);
    c.servers[0].ask_second(code());
    c.servers[1].ask_only(token());
    let test = c.test(1, cx);
    c.wait_for("interactive-hop", cx);
    c.answer("123", cx);
    poll(cx, "the first answer", |_| {
        c.servers[0].answers().len() == 1
    });
    c.answer("456", cx);
    assert!(tested(test, cx).state == TestState::Success);

    let test = c.test(1, cx);
    c.wait_for("interactive-cancel", cx);
    c.click("interactive-cancel", cx);
    assert!(tested(test, cx).state != TestState::Success);
    poll(cx, "the end of the sessions", |_| c.sessions() == [0, 0]);
}
