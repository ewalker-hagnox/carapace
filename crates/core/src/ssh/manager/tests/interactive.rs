//! Keyboard-interactive against the test server, alone or after the host's own method.

use russh::MethodKind::{KeyboardInteractive, Password, PublicKey};

use super::super::interactive::{MAX_PROMPTS, MAX_ROUNDS};
use super::*;
use crate::ssh::{InteractivePrompt, InteractiveReason};

const CODE: &str = "123456";

fn code_round() -> Round {
    Round::one("Verification code: ", false, CODE)
}

fn password_round() -> Round {
    Round::one("Password: ", false, SERVER_PASSWORD)
}

fn password_auth(_: &Path) -> TargetAuth {
    TargetAuth::Password { variable: None }
}

async fn trusted(seed: u8, auth: impl FnOnce(&Path) -> TargetAuth) -> (TestServer, Env) {
    let server = start_server(seed).await;
    let env = env(server.port, Duration::from_secs(10), auth);
    trust_server(&env, &server);
    (server, env)
}

#[derive(Debug, PartialEq)]
struct Asked {
    reason: Option<InteractiveReason>,
    name: String,
    instructions: String,
    prompts: Vec<InteractivePrompt>,
}

/// Connects, giving `replies` to the prompts in order (`None` cancels); returns what was asked.
async fn connect_answering(
    env: &Env,
    credential: Option<Credential>,
    replies: &[Option<&[&str]>],
) -> (Result<ConnectionInfo, SshError>, Vec<Asked>) {
    let (mut task, mut rx) = start_connect_with(env, credential);
    let mut asked = Vec::new();
    let result = loop {
        let event = tokio::select! {
            biased;
            Some(event) = rx.recv() => event,
            result = &mut task => break result.unwrap(),
            _ = tokio::time::sleep(Duration::from_secs(8)) => panic!("stuck after {asked:?}"),
        };
        let ConnectEvent::Interactive {
            request_id,
            hostname,
            port,
            username,
            reason,
            name,
            instructions,
            prompts,
        } = event
        else {
            assert!(
                matches!(
                    event,
                    ConnectEvent::Status { .. }
                        | ConnectEvent::InteractiveStarted { .. }
                        | ConnectEvent::InteractiveNotice { .. }
                ),
                "{event:?}"
            );
            continue;
        };
        assert_eq!(
            (hostname.as_str(), port, username.as_str()),
            ("127.0.0.1", env.target.port, "me")
        );
        let reply = replies.get(asked.len()).expect("one prompt too many");
        let reply = reply.map(|r| r.iter().map(|a| SecretString::from(*a)).collect());
        asked.push(Asked {
            reason,
            name,
            instructions,
            prompts,
        });
        env.manager.answer_interactive(&request_id, reply).unwrap();
    };
    assert_eq!(asked.len(), replies.len(), "a prompt is missing");
    assert!(env.manager.answers.lock().unwrap().is_empty());
    (result, asked)
}

fn reasons(asked: &[Asked]) -> Vec<Option<InteractiveReason>> {
    asked.iter().map(|a| a.reason).collect()
}

async fn all_closed(server: &TestServer) {
    for _ in 0..100 {
        if server.open_sessions() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the connection stayed open");
}

#[tokio::test]
async fn the_only_method_takes_the_saved_password_without_a_dialog() {
    let (server, env) = trusted(120, password_auth).await;
    server.ask_only(vec![password_round()]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, _) = connect_answering(&env, None, &[]).await;
    result.unwrap();
    assert_eq!(server.answers(), [[SERVER_PASSWORD]]);
    assert!(server.passwords().is_empty(), "the method is not offered");
}

#[tokio::test]
async fn a_typed_password_is_stored_once_a_prompt_accepted_it() {
    let (server, env) = trusted(121, password_auth).await;
    server.ask_only(vec![password_round(), code_round()]);
    let typed = credential(SERVER_PASSWORD, true);
    let (result, asked) = connect_answering(&env, typed, &[Some(&["wrong"]), None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    assert_eq!(stored(&env, SecretKind::Password), None);
    // The password was in an attempt that failed: it is not given again.
    assert_eq!(
        asked[1].reason,
        Some(InteractiveReason::AnswerRefused),
        "{asked:?}"
    );
    assert_eq!(asked[1].prompts[0].text, "Password:");

    let typed = credential(SERVER_PASSWORD, true);
    let (result, _) = connect_answering(&env, typed, &[Some(&[CODE])]).await;
    result.unwrap();
    assert_eq!(
        stored(&env, SecretKind::Password).as_deref(),
        Some(SERVER_PASSWORD)
    );
}

#[tokio::test]
async fn a_code_after_the_password() {
    let (server, env) = trusted(122, password_auth).await;
    server.ask_second(vec![Round {
        name: "Two-factor".into(),
        instructions: "Open your app.".into(),
        ..code_round()
    }]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, asked) = connect_answering(&env, None, &[Some(&[CODE])]).await;
    result.unwrap();
    assert_eq!(
        asked,
        [Asked {
            reason: Some(InteractiveReason::MoreNeeded),
            name: "Two-factor".into(),
            instructions: "Open your app.".into(),
            prompts: vec![InteractivePrompt {
                text: "Verification code:".into(),
                echo: false,
            }],
        }]
    );
    assert_eq!(server.passwords(), [SERVER_PASSWORD]);
    assert_eq!(server.answers(), [[CODE]], "never the password");

    // The user answered: another connection would have to ask again.
    let sessions = env.manager.sessions.lock().await;
    assert!(sessions["h1"].reuse.is_none());
}

#[tokio::test]
async fn a_code_after_the_key_and_a_key_after_the_code() {
    let (server, env) = trusted(123, key_auth).await;
    server.ask_second(vec![code_round()]);
    let (result, asked) = connect_answering(&env, None, &[Some(&[CODE])]).await;
    result.unwrap();
    assert_eq!(reasons(&asked), [Some(InteractiveReason::MoreNeeded)]);
    env.manager.disconnect("h1").await.unwrap();

    server.require(&[&[KeyboardInteractive], &[PublicKey]]);
    let (result, asked) = connect_answering(&env, None, &[Some(&[CODE])]).await;
    result.unwrap();
    assert_eq!(reasons(&asked), [None], "the key was not refused");
}

#[tokio::test]
async fn a_wrong_code_is_asked_again_three_times_and_keeps_the_saved_password() {
    let (server, env) = trusted(124, password_auth).await;
    server.ask_second(vec![code_round()]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, asked) = connect_answering(&env, None, &[Some(&["0"]), Some(&[CODE])]).await;
    result.unwrap();
    assert_eq!(
        reasons(&asked),
        [
            Some(InteractiveReason::MoreNeeded),
            Some(InteractiveReason::AnswerRefused)
        ]
    );
    assert_eq!(server.passwords().len(), 1, "on the same connection");
    env.manager.disconnect("h1").await.unwrap();

    let wrong: Option<&[&str]> = Some(&["0"]);
    let (result, _) = connect_answering(&env, None, &[wrong, wrong, wrong]).await;
    let error = result.unwrap_err();
    assert_eq!(error.code(), "interactive_failed");
    assert_eq!(error.to_string(), "the server refused the answers");
    assert_eq!(
        stored(&env, SecretKind::Password).as_deref(),
        Some(SERVER_PASSWORD),
        "the server accepted it"
    );
}

#[tokio::test]
async fn a_refused_password_is_forgotten_and_never_stored() {
    let (server, env) = trusted(125, password_auth).await;
    server.require(&[&[Password, KeyboardInteractive]]);
    server.ask(vec![password_round()]);
    store_secret(&env, SecretKind::Password, "stale");
    let (result, asked) = connect_answering(&env, None, &[Some(&[SERVER_PASSWORD])]).await;
    result.unwrap();
    assert_eq!(reasons(&asked), [Some(InteractiveReason::PasswordRefused)]);
    assert_eq!(server.answers(), [[SERVER_PASSWORD]], "never the stale one");
    assert_eq!(stored(&env, SecretKind::Password), None);
    env.manager.disconnect("h1").await.unwrap();

    let typed = credential("mistyped", true);
    let (result, _) = connect_answering(&env, typed, &[Some(&[SERVER_PASSWORD])]).await;
    result.unwrap();
    assert_eq!(stored(&env, SecretKind::Password), None);
}

#[tokio::test]
async fn a_password_refused_in_its_prompt_is_forgotten_and_not_given_twice() {
    let (server, env) = trusted(126, password_auth).await;
    server.ask_only(vec![password_round()]);
    store_secret(&env, SecretKind::Password, "stale");
    let (result, asked) = connect_answering(&env, None, &[None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    assert_eq!(reasons(&asked), [Some(InteractiveReason::PasswordRefused)]);
    assert_eq!(server.answers(), [["stale"]]);
    assert_eq!(stored(&env, SecretKind::Password), None);
}

#[tokio::test]
async fn the_password_never_answers_a_prompt_for_something_else() {
    let (server, env) = trusted(126, password_auth).await;
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let one_time = Round {
        instructions: "Enter your one-time password.".into(),
        ..password_round()
    };
    for round in [
        code_round(),
        Round::one("New password: ", false, CODE),
        Round::one("One-time password: ", false, CODE),
        Round::one("Answer: ", false, CODE),
        Round::one("Dynamic password: ", false, CODE),
        one_time,
    ] {
        let right = round.right[0].clone();
        server.ask_only(vec![round]);
        let (result, asked) = connect_answering(&env, None, &[Some(&[&right])]).await;
        result.unwrap();
        assert_eq!(reasons(&asked), [None]);
        env.manager.disconnect("h1").await.unwrap();
    }
    assert_eq!(server.answers().len(), 6);
    assert!(stored(&env, SecretKind::Password).is_some());
}

#[tokio::test]
async fn a_password_refused_with_a_code_is_kept_until_another_one_passes() {
    let (server, env) = trusted(136, password_auth).await;
    // Like PAM: which of the two was wrong is not said.
    server.ask_only(vec![password_round(), code_round()]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, _) = connect_answering(
        &env,
        None,
        &[Some(&["0"]), Some(&[SERVER_PASSWORD]), Some(&[CODE])],
    )
    .await;
    result.unwrap();
    assert!(stored(&env, SecretKind::Password).is_some(), "the code was");
    env.manager.disconnect("h1").await.unwrap();

    // The other way round, and given up.
    server.ask_only(vec![
        code_round(),
        Round::one("Password: ", false, "changed"),
    ]);
    let (result, _) = connect_answering(&env, None, &[Some(&[CODE]), None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    assert!(stored(&env, SecretKind::Password).is_some());
}

#[tokio::test]
async fn a_password_followed_by_something_else_is_kept_when_refused() {
    let (server, env) = trusted(145, password_auth).await;
    // An approval denied on the phone.
    let push = Round {
        instructions: "Approve on your phone.".into(),
        right: vec!["never".into()],
        ..Round::default()
    };
    server.ask_only(vec![password_round(), push]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, asked) = connect_answering(&env, None, &[None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    assert_eq!(reasons(&asked), [Some(InteractiveReason::AnswerRefused)]);
    assert!(stored(&env, SecretKind::Password).is_some());
}

#[tokio::test]
async fn a_saved_password_without_a_clear_answer_is_asked_for_until_it_passes() {
    let (server, env) = trusted(147, password_auth).await;
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    server.ask_only(vec![Round {
        delay: Duration::from_millis(300),
        ..password_round()
    }]);
    // Closed instead of refused.
    let (task, _rx) = start_connect(&env);
    while server.answers().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    server.hang_up();
    assert_eq!(task.await.unwrap().unwrap_err(), SshError::Network);
    let again = connect_once(&env, None).await;
    assert_eq!(again.unwrap_err(), SshError::SavedInDoubt);
    let mut ticket = env.manager.start_test("t").unwrap();
    let emit: Emit = Arc::new(|_| {});
    let tested = env
        .manager
        .probe(&mut ticket, &env.target, None, emit)
        .await;
    assert_eq!(tested.unwrap_err(), SshError::SavedInDoubt);
    drop(ticket);
    assert_eq!(server.answers().len(), 1);
    assert!(stored(&env, SecretKind::Password).is_some());

    server.ask_only(vec![password_round()]);
    connect_once(&env, credential(SERVER_PASSWORD, false))
        .await
        .unwrap();
    env.manager.disconnect("h1").await.unwrap();
    connect_once(&env, None).await.unwrap();
}

#[tokio::test]
async fn a_cancelled_code_says_nothing_about_the_saved_password() {
    let (server, env) = trusted(150, password_auth).await;
    server.ask_only(vec![password_round(), code_round()]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, _) = connect_answering(&env, None, &[None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);

    // The whole connect dropped while the dialog is open.
    let (task, mut rx) = start_connect(&env);
    next_question(&mut rx).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    // A closed connection is no answer; the password is asked for.
    let (task, mut rx) = start_connect(&env);
    next_question(&mut rx).await;
    server.hang_up();
    assert_eq!(task.await.unwrap().unwrap_err(), SshError::Network);
    let again = connect_once(&env, None).await;
    assert_eq!(again.unwrap_err(), SshError::SavedInDoubt);
}

#[tokio::test]
async fn a_mistyped_code_leaves_the_saved_password_in_doubt() {
    let (server, env) = trusted(151, password_auth).await;
    server.ask_only(vec![password_round(), code_round()]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    // Refused, then given up at the next try.
    let (result, _) = connect_answering(&env, None, &[Some(&["0"]), None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    let again = connect_once(&env, None).await;
    assert_eq!(again.unwrap_err(), SshError::SavedInDoubt);
    let typed = credential(SERVER_PASSWORD, false);
    let (result, _) = connect_answering(&env, typed, &[Some(&[CODE])]).await;
    result.unwrap();
    env.manager.disconnect("h1").await.unwrap();
    let (result, _) = connect_answering(&env, None, &[Some(&[CODE])]).await;
    result.unwrap();
}

#[tokio::test]
async fn a_new_saved_password_is_not_in_doubt() {
    let (server, env) = trusted(148, password_auth).await;
    let account = env.target.bound_to(SecretKind::Password);
    env.secrets.set_in_doubt(&account, &"old".into(), true);
    store_secret(&env, SecretKind::Password, "old");
    let asked = connect_once(&env, None).await;
    assert_eq!(asked.unwrap_err(), SshError::SavedInDoubt);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    connect_once(&env, None).await.unwrap();
    assert_eq!(server.passwords(), [SERVER_PASSWORD]);
}

/// An approval on a phone before anything is asked.
#[tokio::test]
async fn a_slow_start_counts_as_something_the_user_did() {
    let (server, env) = trusted(149, key_auth).await;
    server.ask_second(vec![Round::default()]);
    server.delay_questions(Duration::from_millis(3100));
    connect_once(&env, None).await.unwrap();
    assert!(env.manager.sessions.lock().await["h1"].reuse.is_none());
}

#[tokio::test]
async fn a_typed_password_is_remembered_after_a_mistyped_code() {
    let (server, env) = trusted(146, password_auth).await;
    server.ask_only(vec![password_round(), code_round()]);
    let typed = credential(SERVER_PASSWORD, true);
    let replies: [Option<&[&str]>; 3] = [Some(&["0"]), Some(&[SERVER_PASSWORD]), Some(&[CODE])];
    let (result, _) = connect_answering(&env, typed, &replies).await;
    result.unwrap();
    assert!(stored(&env, SecretKind::Password).is_some());
}

#[tokio::test]
async fn a_password_accepted_in_a_prompt_is_not_sent_again_nor_deleted() {
    let (server, env) = trusted(137, password_auth).await;
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    server.ask(vec![password_round()]);
    server.require(&[&[KeyboardInteractive], &[PublicKey]]);
    let (result, _) = connect_answering(&env, None, &[]).await;
    let error = result.unwrap_err();
    assert_eq!(error.code(), "interactive_failed");
    assert!(error.to_string().contains("accepted the first step"));
    // Neither method: the server never sees the password.
    server.require(&[&[PublicKey]]);
    let (result, _) = connect_answering(&env, None, &[]).await;
    assert_eq!(result.unwrap_err().code(), "interactive_failed");
    assert!(server.passwords().is_empty());
    assert!(stored(&env, SecretKind::Password).is_some());

    // Wanted by its own method too.
    server.require(&[&[KeyboardInteractive], &[Password]]);
    let (result, _) = connect_answering(&env, None, &[]).await;
    result.unwrap();
    assert_eq!(server.passwords(), [SERVER_PASSWORD]);
    assert!(stored(&env, SecretKind::Password).is_some());
}

#[tokio::test]
async fn the_password_answers_neither_a_shown_prompt_nor_one_of_several() {
    let (server, env) = trusted(127, password_auth).await;
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    server.ask_only(vec![Round::one("Token number: ", true, "7")]);
    let (result, asked) = connect_answering(&env, None, &[Some(&["7"])]).await;
    result.unwrap();
    assert!(asked[0].prompts[0].echo);
    env.manager.disconnect("h1").await.unwrap();

    server.ask_only(vec![Round {
        prompts: vec![("Password: ".into(), false), ("Code: ".into(), true)],
        right: vec![SERVER_PASSWORD.into(), CODE.into()],
        ..Round::default()
    }]);
    let (result, asked) = connect_answering(&env, None, &[Some(&[SERVER_PASSWORD, CODE])]).await;
    result.unwrap();
    assert_eq!(asked[0].prompts.len(), 2);
}

#[tokio::test]
async fn rounds_follow_each_other_and_empty_ones_ask_nothing() {
    let (server, env) = trusted(128, key_auth).await;
    let notice = Round {
        instructions: "Your password expires soon.".into(),
        ..Round::default()
    };
    server.ask_second(vec![
        notice.clone(),
        code_round(),
        notice.clone(),
        Round::one("Token number: ", true, "7"),
        notice,
    ]);
    let (result, asked) = connect_answering(&env, None, &[Some(&[CODE]), Some(&["7"])]).await;
    result.unwrap();
    assert_eq!(reasons(&asked), [Some(InteractiveReason::MoreNeeded), None]);
    assert_eq!(server.answers().len(), 5);
}

#[tokio::test]
async fn cancel_ends_the_connect_at_once() {
    let (server, env) = trusted(129, key_auth).await;
    server.ask_second(vec![code_round()]);
    let started = Instant::now();
    let (result, _) = connect_answering(&env, None, &[None]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    // A wrong number of answers is no answer.
    let (result, _) = connect_answering(&env, None, &[Some(&[CODE, CODE])]).await;
    assert_eq!(result.unwrap_err(), SshError::Cancelled);
    // russh ignores a disconnect while it waits for the answers.
    assert!(started.elapsed() < super::super::HANG_UP);
    all_closed(&server).await;
    assert!(server.answers().is_empty());
    assert!(env.manager.list().await.is_empty());
}

#[tokio::test]
async fn a_prompt_outlasts_the_connect_timeout_and_ends_with_its_own() {
    let server = start_server(130).await;
    let (connect, prompt) = (Duration::from_millis(500), Duration::from_millis(1500));
    let env = env_with(server.port, connect, prompt, key_auth);
    trust_server(&env, &server);
    server.ask_second(vec![code_round()]);
    let (task, mut rx) = start_connect(&env);
    let id = next_question(&mut rx).await;
    tokio::time::sleep(connect * 2).await;
    env.manager
        .answer_interactive(&id, Some(vec![CODE.into()]))
        .unwrap();
    task.await.unwrap().unwrap();
    env.manager.disconnect("h1").await.unwrap();

    let (task, mut rx) = start_connect(&env);
    let id = next_question(&mut rx).await;
    assert_eq!(task.await.unwrap().unwrap_err(), SshError::Timeout);
    let late = env.manager.answer_interactive(&id, None).unwrap_err();
    assert_eq!(late.code(), "not_found");
}

/// A server that sends an empty round, then nothing.
fn silent() -> Vec<Round> {
    vec![Round {
        delay: Duration::from_secs(30),
        ..Round::default()
    }]
}

#[tokio::test]
async fn a_connect_kept_waiting_by_the_server_can_be_cancelled() {
    let (server, env) = trusted(138, password_auth).await;
    server.ask_only(silent());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let emit: Emit = Arc::new(move |e| {
        let _ = tx.send(e);
    });
    let (stop, cancel) = tokio::sync::oneshot::channel();
    let typed = credential(SERVER_PASSWORD, true);
    let connect = env
        .manager
        .connect_timed(&env.target, typed, &|| true, cancel, emit);
    let cancelling = async {
        while !matches!(
            rx.recv().await,
            Some(ConnectEvent::InteractiveStarted { .. })
        ) {}
        while server.answers().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(stop);
        Instant::now()
    };
    let (result, cancelled) = tokio::join!(connect, cancelling);
    assert_eq!(result.err(), Some(SshError::Cancelled));
    assert!(cancelled.elapsed() < Duration::from_secs(1));
    assert_eq!(stored(&env, SecretKind::Password), None);
    assert!(env.manager.list().await.is_empty());
}

#[tokio::test]
async fn the_waits_for_the_server_add_up_and_the_prompts_do_not() {
    let server = start_server(139).await;
    let prompt = Duration::from_millis(1000);
    let env = env_with(server.port, Duration::from_millis(500), prompt, key_auth);
    trust_server(&env, &server);
    let slow = Round {
        delay: Duration::from_millis(400),
        ..Round::default()
    };
    server.ask_second(vec![slow; 10]);
    let started = Instant::now();
    let (result, _) = connect_answering(&env, None, &[]).await;
    assert_eq!(result.unwrap_err(), SshError::Timeout);
    assert!(started.elapsed() < prompt * 2);

    server.ask_second(vec![code_round(), code_round()]);
    let (task, mut rx) = start_connect(&env);
    for _ in 0..2 {
        let id = next_question(&mut rx).await;
        tokio::time::sleep(prompt * 7 / 10).await;
        let code = Some(vec![CODE.into()]);
        env.manager.answer_interactive(&id, code).unwrap();
    }
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_server_that_hangs_up_ends_its_question() {
    let (server, env) = trusted(143, key_auth).await;
    server.ask_second(vec![code_round()]);
    let (task, mut rx) = start_connect(&env);
    let id = next_question(&mut rx).await;
    server.hang_up();
    let ended = tokio::time::timeout(Duration::from_secs(2), task).await;
    assert_eq!(ended.unwrap().unwrap().unwrap_err(), SshError::Network);
    assert!(env.manager.answer_interactive(&id, None).is_err());
}

#[tokio::test]
async fn what_the_server_says_without_a_question_is_passed_on() {
    let (server, env) = trusted(144, key_auth).await;
    server.ask_second(vec![
        Round::default(),
        Round {
            name: "Sign-in".into(),
            instructions: "Approve on\u{202e} your phone.".into(),
            ..Round::default()
        },
    ]);
    let (task, mut rx) = start_connect(&env);
    task.await.unwrap().unwrap();
    let mut said = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let ConnectEvent::InteractiveNotice { name, instructions } = event {
            said.push((name, instructions));
        }
    }
    assert_eq!(
        said,
        [("Sign-in".to_owned(), "Approve on your phone.".to_owned())]
    );
    // An extra connection would send another request to the phone.
    assert!(env.manager.sessions.lock().await["h1"].reuse.is_none());
    env.manager.disconnect("h1").await.unwrap();

    // OpenSSH ends every PAM sign-in with an empty round: nothing was asked.
    server.ask(vec![Round::default()]);
    connect_once(&env, None).await.unwrap();
    assert!(env.manager.sessions.lock().await["h1"].reuse.is_some());
}

async fn next_question(rx: &mut Events) -> String {
    loop {
        if let ConnectEvent::Interactive { request_id, .. } = rx.recv().await.expect("no prompt") {
            return request_id;
        }
    }
}

#[tokio::test]
async fn hostile_text_is_cleaned_and_endless_questions_end_the_connect() {
    let (server, env) = trusted(131, key_auth).await;
    server.ask_second(vec![Round {
        name: "\u{1b}]0;owned\u{7}\nserver".into(),
        instructions: "line\n".repeat(500),
        prompts: vec![(format!("\u{202e}Code\0{}", "x".repeat(9000)), false)],
        right: vec![CODE.into()],
        ..Round::default()
    }]);
    let (result, asked) = connect_answering(&env, None, &[Some(&[CODE])]).await;
    result.unwrap();
    assert_eq!(asked[0].name, "]0;owned server");
    assert_eq!(asked[0].instructions.lines().count(), 20);
    let prompt = &asked[0].prompts[0].text;
    assert!(prompt.starts_with("Codexxx") && prompt.ends_with("x…"));
    assert_eq!(prompt.chars().count(), 1001);
    env.manager.disconnect("h1").await.unwrap();

    let crowd = |n: usize| Round {
        prompts: vec![("?".into(), true); n],
        right: vec!["1".into(); n],
        ..Round::default()
    };
    server.ask(vec![crowd(MAX_PROMPTS)]);
    let ones = ["1"; MAX_PROMPTS];
    let (result, _) = connect_answering(&env, None, &[Some(&ones)]).await;
    result.unwrap();
    env.manager.disconnect("h1").await.unwrap();

    server.ask(vec![crowd(MAX_PROMPTS + 1)]);
    let (result, _) = connect_answering(&env, None, &[]).await;
    assert_eq!(result.unwrap_err().code(), "interactive_failed");
    let answered = server.answers().len();
    server.ask(vec![Round::default(); MAX_ROUNDS + 1]);
    let (result, _) = connect_answering(&env, None, &[]).await;
    assert_eq!(
        result.unwrap_err().to_string(),
        "the server asked too many questions"
    );
    assert_eq!(server.answers().len() - answered, MAX_ROUNDS);
    all_closed(&server).await;
}

#[tokio::test]
async fn a_method_offered_without_questions_leaves_the_first_refusal() {
    let (server, env) = trusted(132, password_auth).await;
    server.require(&[&[Password, KeyboardInteractive]]);
    let typed = credential("wrong", false);
    let (result, _) = connect_answering(&env, typed, &[]).await;
    assert_eq!(result.unwrap_err().code(), "auth_failed");

    // Accepted, then a method the host has no secret for: asking the password again is no use.
    server.require(&[&[Password], &[PublicKey]]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (result, _) = connect_answering(&env, None, &[]).await;
    assert_eq!(result.unwrap_err().code(), "interactive_failed");
    assert!(stored(&env, SecretKind::Password).is_some());
}

#[tokio::test]
async fn the_host_key_is_checked_before_anything_is_sent() {
    let server = start_server(133).await;
    let env = env(server.port, Duration::from_secs(10), password_auth);
    server.ask_only(vec![password_round()]);
    store_secret(&env, SecretKind::Password, SERVER_PASSWORD);
    let (task, mut rx) = start_connect(&env);
    let (id, _) = next_prompt(&mut rx).await;
    env.manager.answer_host_key(&id, false).unwrap();
    assert_eq!(task.await.unwrap().unwrap_err(), SshError::HostKeyRejected);
    assert!(server.answers().is_empty() && server.passwords().is_empty());
}

#[tokio::test]
async fn a_test_asks_too_and_keeps_nothing() {
    let (server, env) = trusted(134, password_auth).await;
    server.ask_second(vec![code_round()]);
    let start = |id: &'static str| {
        let (tx, rx) = mpsc::unbounded_channel();
        let emit: Emit = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let (manager, target) = (env.manager.clone(), env.target.clone());
        let task = tokio::spawn(async move {
            let mut ticket = manager.start_test(id)?;
            let typed = credential(SERVER_PASSWORD, true);
            manager.probe(&mut ticket, &target, typed, emit).await
        });
        (task, rx)
    };
    let (task, mut rx) = start("t1");
    let id = next_question(&mut rx).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    env.manager
        .answer_interactive(&id, Some(vec![CODE.into()]))
        .unwrap();
    let result = task.await.unwrap().unwrap();
    assert!(result.duration_ms < 600, "the prompt is not counted");
    assert!(env.mem.accounts().is_empty());

    let (task, mut rx) = start("t2");
    next_question(&mut rx).await;
    env.manager.cancel_test("t2").unwrap();
    assert_eq!(task.await.unwrap().unwrap_err(), SshError::Cancelled);
    assert!(env.manager.answers.lock().unwrap().is_empty());
    all_closed(&server).await;
}

#[tokio::test]
async fn an_extra_connection_answers_with_the_password_and_asks_nobody() {
    let server = start_server(135).await;
    let connected = password_manager_for(&server, "x1");
    server.ask_only(vec![password_round()]);
    connected.save_password(SERVER_PASSWORD);
    connected.connect().await.unwrap();
    server.set_max_sessions(1);
    let first = connected.manager.open_channel("x1").await.unwrap();
    let second = connected.manager.open_channel("x1").await.unwrap();
    assert_eq!(connected.manager.extra_count("x1").await, 1);
    drop((first, second));

    // The server asks for a code from now on.
    connected.manager.disconnect("x1").await.unwrap();
    connected.connect().await.unwrap();
    server.ask(vec![password_round(), code_round()]);
    let _first = connected.manager.open_channel("x1").await.unwrap();
    let refused = connected.manager.open_channel("x1").await.err().unwrap();
    assert!(matches!(refused, crate::ssh::ChannelError::Refused));
}
