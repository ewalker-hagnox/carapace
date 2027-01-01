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
        // An unexpected dialog ignores the first keys.
        cx.executor().advance_clock(Duration::from_millis(600));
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

/// A server that sends an empty round, then nothing for longer than the tests wait.
fn silent() -> Vec<Round> {
    silent_for(Duration::from_secs(4))
}

fn silent_for(delay: Duration) -> Vec<Round> {
    vec![Round {
        delay,
        ..Round::default()
    }]
}

/// Says something without asking, then takes its time.
fn push(delay: u64) -> Vec<Round> {
    vec![Round {
        instructions: "Approve on your phone.".into(),
        delay: Duration::from_millis(delay),
        ..Round::default()
    }]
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

#[gpui_kit::test]
fn a_silent_server_can_be_given_up_at_once(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 146, &["db"]);
    c.servers[0].ask_only(silent());
    let connect = c.connect(0, cx);
    c.type_password(cx);
    poll(cx, "the empty round", |_| {
        !c.servers[0].answers().is_empty()
    });
    let cancelled = std::time::Instant::now();
    c.click("credential-cancel", cx);
    assert!(finish(connect, cx).is_err());
    assert!(cancelled.elapsed() < Duration::from_secs(2));
    assert_eq!(c.dot(0, cx), DotStatus::Idle);
    assert_eq!(c.notifications(cx), 0);
    poll(cx, "the end of the session", |_| c.sessions() == [0]);

    // Without a password to type, a dialog says what is awaited.
    c.save_password(0, cx);
    let connect = c.connect(0, cx);
    c.wait_for("wait-cancel", cx);
    c.click("wait-cancel", cx);
    assert!(finish(connect, cx).is_err());
    assert_eq!(c.dot(0, cx), DotStatus::Idle);

    let test = c.test(0, cx);
    c.wait_for("wait-cancel", cx);
    c.click("wait-cancel", cx);
    assert!(tested(test, cx).state == TestState::Cancelled);
    poll(cx, "the end of the sessions", |_| c.sessions() == [0]);
}

#[gpui_kit::test]
fn two_connects_ask_one_after_the_other(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 148, &["one", "two"]);
    c.direct(1, cx);
    for (i, server) in c.servers.iter().enumerate() {
        c.save_password(i, cx);
        server.ask_only(token());
    }
    let first = c.connect(0, cx);
    c.wait_for("interactive-submit", cx);
    let second = c.connect(1, cx);
    let port = c.servers[0].port.to_string();
    let asks_first = |cx: &mut TestAppContext| {
        cx.update_window(c.window, |_, w, cx| {
            w.render_frame(cx);
            w.find("interactive-subject")
                .label()
                .unwrap()
                .ends_with(&port)
        })
        .unwrap()
    };
    stays(cx, "the first question", asks_first);
    // The keys all go to the first one.
    c.answer("456", cx);
    finish(first, cx).unwrap();
    c.answer("456", cx);
    finish(second, cx).unwrap();
    assert_eq!(c.servers[0].answers(), [["456"]]);
    assert_eq!(c.servers[1].answers(), [["456"]]);
}

#[gpui_kit::test]
fn no_question_opens_while_the_user_types(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 150, &["db"]);
    c.save_password(0, cx);
    c.servers[0].ask_only(token());
    let connect = c.connect(0, cx);
    let press = |cx: &mut TestAppContext| {
        cx.update_window(c.window, |_, w, cx| w.press("a", cx))
            .unwrap()
    };
    press(cx);
    stays(cx, "no dialog", |cx| {
        press(cx);
        !c.shows("dialog", cx)
    });
    c.answer("456", cx);
    finish(connect, cx).unwrap();
}

#[gpui_kit::test]
fn what_the_server_says_is_shown(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 152, &["db"]);
    // It takes the place of the password prompt.
    c.servers[0].ask_only(push(1500));
    let connect = c.connect(0, cx);
    c.type_password(cx);
    c.wait_for("wait-cancel", cx);
    assert!(!c.shows("credential-submit", cx));
    finish(connect, cx).unwrap();
    assert!(!c.shows("dialog", cx));
    cx.update(|cx| crate::connect::disconnect(&c.hosts[0], None, cx))
        .detach();
    poll(cx, "the end of the session", |_| c.sessions() == [0]);
    let before = c.notifications(cx);

    // Too fast to be read.
    c.save_password(0, cx);
    c.servers[0].ask_only(push(0));
    finish(c.connect(0, cx), cx).unwrap();
    assert_eq!(c.notifications(cx), before + 1);
}

#[gpui_kit::test]
fn a_prompt_opens_over_a_dialog_only_when_that_one_waits_for_it(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let c = Chain::new(cx, 154, &["bastion", "db"]);
    cx.update_window(c.window, |_, w, cx| {
        w.open_dialog(cx, |dialog, _, _| dialog.title("Deploy"));
    })
    .unwrap();
    let connect = c.connect(1, cx);
    stays(cx, "only the other dialog", |cx| {
        !c.shows("credential-submit", cx)
    });
    // The connect was under way when the dialog began to need it.
    let waits = cx.update(|cx| crate::connect::dialog_waits(c.window, cx));
    c.type_password(cx);
    poll(cx, "the second host", |cx| {
        c.word(1, cx).contains("db (2 of 2)")
    });
    c.type_password(cx);
    finish(connect, cx).unwrap();
    drop(waits);
}

#[gpui_kit::test]
fn a_question_does_not_wait_for_the_reply_of_another_server(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 156, &["one", "two"]);
    c.direct(1, cx);
    c.save_password(0, cx);
    c.save_password(1, cx);
    // The first connect has to last until its Cancel, however slow the second one is.
    c.servers[0].ask_only(silent_for(Duration::from_secs(3600)));
    c.servers[1].ask_only(token());
    let first = c.connect(0, cx);
    c.wait_for("wait-cancel", cx);
    let second = c.connect(1, cx);
    c.answer("456", cx);
    finish(second, cx).unwrap();
    c.click("wait-cancel", cx);
    assert!(finish(first, cx).is_err());
}

/// The keys pressed during a host of the route count for the prompts of the next one.
#[gpui_kit::test]
fn keys_typed_during_a_hop_stay_out_of_the_prompt_of_the_next(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 158, &["bastion", "db"]);
    // The first host still works when the user goes on typing somewhere else.
    c.save_password(0, cx);
    c.servers[0].delay_questions(Duration::from_millis(500));
    c.servers[0].ask_only(vec![Round::default()]);
    let connect = c.connect(1, cx);
    poll(cx, "the first host", |cx| {
        c.word(1, cx).contains("bastion (1 of 2)")
    });
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(c.window, |_, w, cx| w.press(key, cx))
            .unwrap()
    };
    let nothing_asked = |cx: &mut TestAppContext| {
        press("a", cx);
        assert!(!c.shows("credential-submit", cx));
    };
    poll(cx, "the second host", |cx| {
        nothing_asked(cx);
        c.word(1, cx).contains("db (2 of 2)")
    });
    stays(cx, "no dialog", |cx| {
        press("a", cx);
        press("enter", cx);
        !c.shows("credential-submit", cx)
    });
    c.wait_for("credential-submit", cx);
    // Late keys do not count either.
    press("b", cx);
    press("enter", cx);
    cx.update_window(c.window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("credential-secret").value().unwrap_or(""), "");
    })
    .unwrap();
    c.type_password(cx);
    finish(connect, cx).unwrap();
    assert_eq!(c.servers[1].passwords(), [SERVER_PASSWORD]);
}

/// Without a click: a session restored or a tunnel started while the user types.
#[gpui_kit::test]
fn a_connect_that_starts_while_the_user_types_waits(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 160, &["db"]);
    cx.update(crate::connect::questions::watch_keys);
    cx.update_window(c.window, |_, w, cx| w.press("a", cx))
        .unwrap();
    let connect = c.connect(0, cx);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
        assert!(!c.shows("credential-submit", cx));
    }
    c.type_password(cx);
    finish(connect, cx).unwrap();
}

#[gpui_kit::test]
fn the_dialog_says_why_a_saved_password_is_asked_for(cx: &mut TestAppContext) {
    let c = Chain::new(cx, 162, &["db"]);
    c.save_password(0, cx);
    let password = Round::one("Password:", false, SERVER_PASSWORD);
    c.servers[0].ask_only([vec![password], code()].concat());
    let connect = c.connect(0, cx);
    c.wait_for("interactive-cancel", cx);
    c.click("interactive-cancel", cx);
    assert!(finish(connect, cx).is_err());

    // Nothing was refused: straight to the code, which is mistyped this time.
    let connect = c.connect(0, cx);
    c.answer("wrong", cx);
    c.wait_for("interactive-refusal", cx);
    c.click("interactive-cancel", cx);
    assert!(finish(connect, cx).is_err());

    let test = c.test(0, cx);
    c.wait_for("credential-in-doubt", cx);
    c.click("credential-cancel", cx);
    assert!(tested(test, cx).state == TestState::Cancelled);
    let connect = c.connect(0, cx);
    c.wait_for("credential-in-doubt", cx);
    c.type_password(cx);
    c.answer("123", cx);
    finish(connect, cx).unwrap();
}
