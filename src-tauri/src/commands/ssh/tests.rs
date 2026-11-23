use super::*;
use crate::config::model::AuthMethod;
use crate::config::{HostInput, VariableScope};
use crate::secrets::{SavedKey, VarKey};
use crate::ssh::{Target, TargetAuth};

struct World {
    _dir: tempfile::TempDir,
    store: ConfigStore,
    project: String,
    host: String,
}

fn set(store: &ConfigStore, scope: VariableScope, vars: &[(&str, &str)]) {
    let list: Vec<_> = vars
        .iter()
        .map(|(n, v)| crate::config::Variable {
            name: (*n).into(),
            kind: if v.is_empty() {
                crate::config::VariableKind::Secret
            } else {
                crate::config::VariableKind::Plain
            },
            value: (!v.is_empty()).then(|| (*v).to_owned()),
        })
        .collect();
    store.set_variables(&scope, &list).unwrap();
}

fn world(auth: AuthMethod) -> World {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    let p = store.create_project("p").unwrap().id;
    let host = store
        .create_host(
            Some(&p),
            None,
            &HostInput {
                name: "web".into(),
                hostname: "${host}".into(),
                port: "${port}".into(),
                username: "${user}".into(),
                auth,
            },
        )
        .unwrap()
        .id;
    set(&store, VariableScope::Global, &[("user", "carapace")]);
    set(
        &store,
        VariableScope::Project {
            project_id: p.clone(),
        },
        &[("host", "127.0.0.1"), ("port", "2223"), ("pw", "")],
    );
    World {
        _dir: dir,
        store,
        project: p,
        host,
    }
}

fn pw_ref() -> AuthMethod {
    AuthMethod::Password {
        password: Some("${pw}".into()),
    }
}

#[test]
fn target_is_keyed_by_host() {
    let w = world(pw_ref());
    let t = resolve::target(&w.store, &w.host, None).unwrap();
    assert_eq!(
        t,
        Target {
            connection_id: w.host.clone(),
            host_id: w.host.clone(),
            project_id: Some(w.project.clone()),
            environment_id: None,
            saved: Some(SavedKey::new(&w.host).unwrap()),
            hostname: "127.0.0.1".into(),
            port: 2223,
            username: "carapace".into(),
            auth: TargetAuth::Password {
                variable: Some(VarKey::project(&w.project, "pw").unwrap()),
            },
        }
    );
    assert_eq!(
        t.saved
            .as_ref()
            .unwrap()
            .account(crate::secrets::SecretKind::Password),
        format!("conn/{}/none/password", w.host)
    );
}

#[test]
fn missing_variables_fail_before_connecting() {
    let w = world(pw_ref());
    set(
        &w.store,
        VariableScope::Project {
            project_id: w.project.clone(),
        },
        &[],
    );
    let err = resolve::target(&w.store, &w.host, None).unwrap_err();
    assert_eq!(err.code, "missing_variables");
    assert_eq!(err.message, "missing variables: host, port, pw");
}

#[test]
fn secret_variable_in_a_plain_field_is_invalid_input() {
    let w = world(AuthMethod::Agent);
    set(
        &w.store,
        VariableScope::Project {
            project_id: w.project.clone(),
        },
        &[("host", ""), ("port", "2223")],
    );
    let err = resolve::target(&w.store, &w.host, None).unwrap_err();
    assert_eq!(err.code, "invalid_input");
    assert_eq!(
        err.message,
        "secret variable host used in a non-secret field"
    );
}

#[test]
fn unknown_ids_are_not_found() {
    let w = world(AuthMethod::Agent);
    let code = |h: &str| resolve::target(&w.store, h, None).unwrap_err().code;
    assert_eq!(code("nope"), "not_found");
    assert_eq!(code(""), "invalid_input");
    assert_eq!(code(" "), "invalid_input");
}

#[test]
fn home_host_resolves_with_global_variables_only() {
    let w = world(AuthMethod::Agent);
    let home = w
        .store
        .create_host(
            None,
            None,
            &HostInput {
                name: "home".into(),
                hostname: "${host}".into(),
                port: "${port}".into(),
                username: "${user}".into(),
                auth: pw_ref(),
            },
        )
        .unwrap()
        .id;
    let err = resolve::target(&w.store, &home, None).unwrap_err();
    assert_eq!(err.message, "missing variables: host, port, pw");
    set(
        &w.store,
        VariableScope::Global,
        &[
            ("user", "carapace"),
            ("host", "10.0.0.1"),
            ("port", "2200"),
            ("pw", ""),
        ],
    );
    let t = resolve::target(&w.store, &home, None).unwrap();
    assert_eq!(t.connection_id, home);
    assert_eq!((t.hostname.as_str(), t.port), ("10.0.0.1", 2200));
    assert_eq!(t.project_id, None);
    assert_eq!(t.saved, Some(SavedKey::new(&home).unwrap()));
    assert_eq!(
        t.auth,
        TargetAuth::Password {
            variable: Some(VarKey::global("pw").unwrap()),
        }
    );
}

#[test]
fn a_changed_variable_makes_the_target_stale() {
    let w = world(pw_ref());
    let t = resolve::target(&w.store, &w.host, None).unwrap();
    let current = || resolve::target(&w.store, &w.host, None).is_ok_and(|now| now == t);
    assert!(current());
    let project = || VariableScope::Project {
        project_id: w.project.clone(),
    };
    set(
        &w.store,
        project(),
        &[("host", "127.0.0.1"), ("port", "2224"), ("pw", "")],
    );
    assert!(!current());
    set(
        &w.store,
        project(),
        &[("host", "127.0.0.1"), ("port", "2223"), ("pw", "")],
    );
    assert!(current());
    w.store.delete_host(&w.host).unwrap();
    assert!(!current());
}

#[test]
fn credential_deserializes_with_optional_remember_and_redacted_debug() {
    let c: Credential = serde_json::from_str(r#"{"secret":"hunter2"}"#).unwrap();
    assert!(!c.remember);
    assert!(!format!("{c:?}").contains("hunter2"));
    let c: Credential = serde_json::from_str(r#"{"secret":"hunter2","remember":true}"#).unwrap();
    assert!(c.remember);
    let none: Option<Credential> = serde_json::from_str("null").unwrap();
    assert!(none.is_none());
}

fn draft(auth: AuthMethod) -> HostInput {
    HostInput {
        name: "draft".into(),
        hostname: "${host}".into(),
        port: "${port}".into(),
        username: "${user}".into(),
        auth,
    }
}

#[test]
fn draft_resolves_in_its_scope_and_saved_secrets_need_the_host() {
    let w = world(pw_ref());
    let t =
        resolve::draft_target(&w.store, &draft(pw_ref()), Some(&w.project), None, None).unwrap();
    assert_eq!(
        (t.hostname.as_str(), t.port, t.username.as_str()),
        ("127.0.0.1", 2223, "carapace")
    );
    assert_eq!(t.project_id.as_deref(), Some(w.project.as_str()));
    assert_eq!(t.saved, None);
    assert_eq!(
        t.auth,
        TargetAuth::Password {
            variable: Some(VarKey::project(&w.project, "pw").unwrap()),
        }
    );

    let edited = resolve::draft_target(
        &w.store,
        &draft(pw_ref()),
        Some(&w.project),
        Some(&w.host),
        None,
    )
    .unwrap();
    assert_eq!(edited.saved, Some(SavedKey::new(&w.host).unwrap()));
    assert_eq!(edited.host_id, w.host);

    let mut changed = draft(AuthMethod::Agent);
    changed.port = "2200".into();
    let t =
        resolve::draft_target(&w.store, &changed, Some(&w.project), Some(&w.host), None).unwrap();
    assert_eq!(
        (t.port, t.auth),
        (2200, TargetAuth::Agent),
        "the draft wins"
    );
}

#[test]
fn draft_errors_match_create_and_connect() {
    let w = world(pw_ref());
    let code = |d: &HostInput, p: Option<&str>, h: Option<&str>| {
        resolve::draft_target(&w.store, d, p, h, None).unwrap_err()
    };
    let home = code(&draft(pw_ref()), None, None);
    assert_eq!(
        (home.code, home.message.as_str()),
        ("missing_variables", "missing variables: host, port, pw")
    );
    let mut bad = draft(AuthMethod::Agent);
    bad.port = "${port".into();
    assert_eq!(code(&bad, Some(&w.project), None).code, "invalid_input");
    let mut unnamed = draft(AuthMethod::Agent);
    unnamed.name = " ".into();
    assert_eq!(code(&unnamed, Some(&w.project), None).code, "invalid_input");
    let mut secret_host = draft(AuthMethod::Agent);
    secret_host.hostname = "${pw}".into();
    let e = code(&secret_host, Some(&w.project), None);
    assert_eq!(
        (e.code, e.message.as_str()),
        (
            "invalid_input",
            "secret variable pw used in a non-secret field"
        )
    );

    let unknown = "00000000-0000-4000-8000-0000000000ff";
    let a = draft(AuthMethod::Agent);
    assert_eq!(code(&a, Some(unknown), None).code, "not_found");
    assert_eq!(code(&a, Some(&w.project), Some(unknown)).code, "not_found");
    let foreign = code(&a, None, Some(&w.host));
    assert_eq!(
        (foreign.code, foreign.message.as_str()),
        ("invalid_input", "the host does not belong to Home")
    );
    let other = w.store.create_project("other").unwrap().id;
    let e = code(&a, Some(&other), Some(&w.host));
    assert_eq!(
        (e.code, e.message.as_str()),
        ("invalid_input", "the host does not belong to this project")
    );
}

mod test_command {
    use std::sync::Arc;

    use secrecy::SecretString;

    use super::*;
    use crate::ssh::test_server::isolated_manager;
    use crate::ssh::{Emit, SshManager};

    async fn run(
        w: &World,
        ssh: &SshManager,
        project: Option<&str>,
        host: Option<&str>,
        test_id: &str,
        credential: Option<Credential>,
    ) -> CommandError {
        let emit: Emit = Arc::new(|_| {});
        let d = draft(AuthMethod::Agent);
        let (project, host) = (project.map(str::to_owned), host.map(str::to_owned));
        run_test(
            &w.store,
            ssh,
            &Draft {
                host: &d,
                project_id: &project,
                host_id: &host,
                environment_id: &None,
            },
            test_id,
            emit,
            credential,
        )
        .await
        .unwrap_err()
    }

    #[tokio::test]
    async fn validates_before_any_network() {
        let w = world(pw_ref());
        let dir = tempfile::tempdir().unwrap();
        let ssh = isolated_manager(dir.path());
        let p = Some(w.project.as_str());
        for id in ["", "  ", &"x".repeat(129)] {
            assert_eq!(run(&w, &ssh, p, None, id, None).await.code, "invalid_input");
        }
        assert_eq!(
            run(&w, &ssh, Some(""), None, "t", None).await.code,
            "invalid_input"
        );
        assert_eq!(
            run(&w, &ssh, p, Some(""), "t", None).await.code,
            "invalid_input"
        );
        let empty = Some(Credential {
            secret: SecretString::from(""),
            remember: true,
        });
        assert_eq!(
            run(&w, &ssh, p, None, "t", empty).await.code,
            "invalid_input"
        );
        assert_eq!(
            run(&w, &ssh, None, Some(&w.host), "t", None).await.code,
            "invalid_input"
        );
        assert_eq!(
            run(&w, &ssh, None, None, "t", None).await.code,
            "missing_variables"
        );
        assert!(ssh.list().await.is_empty());
    }

    #[tokio::test]
    async fn an_unreachable_host_maps_like_connect() {
        let w = world(pw_ref());
        let dir = tempfile::tempdir().unwrap();
        let ssh = isolated_manager(dir.path());
        set(
            &w.store,
            VariableScope::Project {
                project_id: w.project.clone(),
            },
            &[("host", "127.0.0.1"), ("port", "1")],
        );
        let e = run(
            &w,
            &ssh,
            Some(&w.project),
            Some(&w.host),
            &"t".repeat(128),
            None,
        )
        .await;
        assert_eq!(e.code, "network");
    }

    #[test]
    fn cancel_validates_the_id() {
        assert_eq!(check_test_id("").unwrap_err().code, "invalid_input");
        assert_eq!(
            check_test_id(&"x".repeat(129)).unwrap_err().code,
            "invalid_input"
        );
        assert!(check_test_id(&"x".repeat(128)).is_ok());
    }
}

mod test_registration {
    use std::sync::Arc;

    use super::*;
    use crate::ssh::Emit;
    use crate::ssh::test_server::isolated_manager;

    fn quiet() -> Emit {
        Arc::new(|_| {})
    }

    #[tokio::test]
    async fn cancel_during_resolution_returns_cancelled() {
        let w = world(pw_ref());
        let dir = tempfile::tempdir().unwrap();
        let ssh = isolated_manager(dir.path());
        let ticket = ssh.start_test("t").unwrap();
        ssh.cancel_test("t").unwrap();
        let d = draft(AuthMethod::Agent);
        let e = test_with(
            ticket,
            &w.store,
            &ssh,
            &Draft {
                host: &d,
                project_id: &Some(w.project.clone()),
                host_id: &None,
                environment_id: &None,
            },
            quiet(),
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(e.code, "cancelled");
        assert!(ssh.start_test("t").is_ok(), "the id is free again");
    }

    #[tokio::test]
    async fn duplicate_and_busy_map_to_their_codes() {
        let w = world(pw_ref());
        let dir = tempfile::tempdir().unwrap();
        let ssh = isolated_manager(dir.path());
        let held: Vec<_> = (0..4)
            .map(|i| ssh.start_test(&format!("t{i}")).unwrap())
            .collect();
        let d = draft(AuthMethod::Agent);
        let (none, no_host) = (None, None);
        let agent = Draft {
            host: &d,
            project_id: &none,
            host_id: &no_host,
            environment_id: &None,
        };
        let dup = run_test(&w.store, &ssh, &agent, "t0", quiet(), None).await;
        assert_eq!(dup.unwrap_err().code, "invalid_input");
        let busy = run_test(&w.store, &ssh, &agent, "t9", quiet(), None)
            .await
            .unwrap_err();
        assert_eq!(
            (busy.code, busy.message.as_str()),
            ("busy", "too many connection tests are running")
        );
        drop(held);
        let after = run_test(&w.store, &ssh, &agent, "t9", quiet(), None).await;
        assert_eq!(after.unwrap_err().code, "missing_variables");
    }
}

mod analytics_events {
    use std::sync::Arc;

    use secrecy::SecretString;
    use serde_json::json;

    use super::*;
    use crate::analytics::{ATTEMPT_TTL, Analytics};
    use crate::sftp::SftpManager;
    use crate::ssh::Emit;
    use crate::ssh::test_server::{SERVER_PASSWORD, manager_for, start_server};
    use crate::ssh::test_sftp::HOME;
    use crate::terminal::TerminalManager;

    fn on_port(w: &World, port: u16) {
        set(
            &w.store,
            VariableScope::Project {
                project_id: w.project.clone(),
            },
            &[
                ("host", "127.0.0.1"),
                ("port", &port.to_string()),
                ("pw", ""),
            ],
        );
    }

    fn typed(secret: &str) -> Option<Credential> {
        Some(Credential {
            secret: SecretString::from(secret),
            remember: false,
        })
    }

    fn quiet() -> Emit {
        Arc::new(|_| {})
    }

    #[tokio::test]
    async fn a_connect_through_the_prompt_loop_counts_once() {
        let server = start_server(51).await;
        let ssh = manager_for(&server, "unused");
        let w = world(pw_ref());
        on_port(&w, server.port);
        let a = Analytics::granted_for_tests();
        let run = |credential| {
            connect_in(
                &w.store,
                &ssh.manager,
                &a,
                &w.host,
                None,
                credential,
                quiet(),
            )
        };

        assert_eq!(run(None).await.unwrap_err().code, "secret_required");
        assert_eq!(run(typed("wrong")).await.unwrap_err().code, "auth_failed");
        run(typed(SERVER_PASSWORD)).await.unwrap();
        run(None).await.unwrap();
        let mut events = a.recorded();
        assert_eq!(events.len(), 1, "{events:?}");
        // The bucket depends on the machine's load; the bucketing has its own tests.
        let took = events[0].1["duration"].take();
        assert!(
            ["<1s", "1-3s", "3-10s", "10s+"].contains(&took.as_str().unwrap()),
            "{took}"
        );
        assert_eq!(
            events,
            [(
                "connect_succeeded",
                json!({"auth": "password", "duration": null})
            )]
        );

        let sftp = SftpManager::default();
        let list = |path: &'static str| {
            crate::commands::sftp::list_in(&ssh.manager, &sftp, &a, &w.host, path)
        };
        list(HOME).await.unwrap();
        list(HOME).await.unwrap();
        let terminals = TerminalManager::default();
        crate::commands::terminal::open_in(
            &ssh.manager,
            &terminals,
            &a,
            &w.host,
            80,
            24,
            Arc::new(|_| true),
        )
        .await
        .unwrap();
        assert!(
            crate::commands::terminal::open_in(
                &ssh.manager,
                &terminals,
                &a,
                "nope",
                80,
                24,
                Arc::new(|_| true)
            )
            .await
            .is_err()
        );
        let names: Vec<_> = a.recorded().iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            ["connect_succeeded", "files_opened", "terminal_opened"]
        );
        terminals.close_all();

        ssh.manager.disconnect(&w.host).await.unwrap();
        assert_eq!(run(None).await.unwrap_err().code, "secret_required");
        assert_eq!(a.recorded().len(), 3);
        assert_eq!(run(None).await.unwrap_err().code, "secret_required");
        assert_eq!(
            a.recorded()[3],
            (
                "connect_failed",
                json!({"auth": "password", "code": "secret_required"})
            )
        );
        a.expire_attempts(ATTEMPT_TTL);
        assert_eq!(a.recorded().len(), 4);
        a.expire_attempts(std::time::Duration::ZERO);
        assert_eq!(a.recorded().len(), 5);

        run(typed(SERVER_PASSWORD)).await.unwrap();
        list(HOME).await.unwrap();
        let names: Vec<_> = a.recorded().iter().map(|(n, _)| *n).collect();
        assert_eq!(&names[5..], ["connect_succeeded", "files_opened"]);
    }

    #[tokio::test]
    async fn a_failure_that_asks_nothing_is_reported_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = crate::ssh::test_server::isolated_manager(dir.path());
        let w = world(pw_ref());
        on_port(&w, 1);
        let a = Analytics::granted_for_tests();
        let e = connect_in(&w.store, &ssh, &a, &w.host, None, typed("x"), quiet())
            .await
            .unwrap_err();
        assert_eq!(e.code, "network");
        set(
            &w.store,
            VariableScope::Project {
                project_id: w.project.clone(),
            },
            &[("port", "1")],
        );
        let e = connect_in(&w.store, &ssh, &a, &w.host, None, None, quiet())
            .await
            .unwrap_err();
        assert_eq!(e.code, "missing_variables");
        assert!(
            connect_in(&w.store, &ssh, &a, "unknown-host", None, None, quiet())
                .await
                .is_err()
        );
        assert_eq!(
            a.recorded(),
            [
                (
                    "connect_failed",
                    json!({"auth": "password", "code": "network"})
                ),
                (
                    "connect_failed",
                    json!({"auth": "password", "code": "missing_variables"})
                ),
            ]
        );
    }

    #[tokio::test]
    async fn host_tests_count_one_result_per_run() {
        let server = start_server(52).await;
        let ssh = manager_for(&server, "unused");
        let w = world(pw_ref());
        on_port(&w, server.port);
        let a = Analytics::granted_for_tests();
        let project = Some(w.project.clone());
        let host = draft(pw_ref());
        let d = Draft {
            host: &host,
            project_id: &project,
            host_id: &None,
            environment_id: &None,
        };
        let run = |credential, id: &'static str| {
            test_observed(&w.store, &ssh.manager, &a, &d, id, quiet(), credential)
        };
        assert_eq!(run(None, "t1").await.unwrap_err().code, "secret_required");
        run(typed(SERVER_PASSWORD), "t2").await.unwrap();
        assert_eq!(
            run(typed("bad"), "t3").await.unwrap_err().code,
            "auth_failed"
        );
        assert_eq!(run(None, "t4").await.unwrap_err().code, "secret_required");
        on_port(&w, 1);
        a.expire_attempts(std::time::Duration::ZERO);
        assert_eq!(run(typed("x"), "t5").await.unwrap_err().code, "network");
        assert_eq!(
            a.recorded(),
            [
                ("host_test_run", json!({"result": "success"})),
                ("host_test_run", json!({"result": "cancelled"})),
                ("host_test_run", json!({"result": "cancelled"})),
                (
                    "host_test_run",
                    json!({"result": "failure", "code": "network"})
                ),
            ]
        );
    }

    #[tokio::test]
    async fn nothing_is_observed_without_consent() {
        let server = start_server(53).await;
        let ssh = manager_for(&server, "unused");
        let w = world(pw_ref());
        on_port(&w, server.port);
        let a = Analytics::new(
            None,
            crate::analytics::SystemProps::detect("0"),
            None,
            false,
        );
        connect_in(
            &w.store,
            &ssh.manager,
            &a,
            &w.host,
            None,
            typed(SERVER_PASSWORD),
            quiet(),
        )
        .await
        .unwrap();
        crate::commands::sftp::list_in(&ssh.manager, &SftpManager::default(), &a, &w.host, HOME)
            .await
            .unwrap();
        a.expire_attempts(std::time::Duration::ZERO);
        assert!(a.recent().events.is_empty());
    }
}

#[test]
fn host_test_attempts_are_keyed_by_saved_hosts_only() {
    let w = world(pw_ref());
    let key = |id: Option<&str>| test_attempt(&w.store, &id.map(str::to_owned));
    assert_eq!(key(None), Some(Attempt::Test(String::new())));
    assert_eq!(key(Some(&w.host)), Some(Attempt::Test(w.host.clone())));
    let long = "x".repeat(MAX_TEST_ID_CHARS + 1);
    for bad in ["", "  ", "not-a-host", long.as_str(), w.project.as_str()] {
        assert_eq!(key(Some(bad)), None, "{bad}");
    }
}

mod environments {
    use std::sync::Arc;

    use secrecy::SecretString;

    use super::*;
    use crate::config::EnvironmentKind;
    use crate::ssh::Emit;
    use crate::ssh::test_server::{SERVER_PASSWORD, manager_for, start_server};

    fn env(w: &World, name: &str, vars: &[(&str, &str)]) -> String {
        let e = w
            .store
            .create_environment(&w.project, name, EnvironmentKind::Other)
            .unwrap()
            .id;
        set(
            &w.store,
            VariableScope::Environment {
                project_id: w.project.clone(),
                environment_id: e.clone(),
            },
            vars,
        );
        e
    }

    #[test]
    fn a_target_is_keyed_by_host_and_environment() {
        let w = world(pw_ref());
        let e = env(&w, "Prod", &[("host", "10.0.0.1"), ("pw", "")]);
        let none = resolve::target(&w.store, &w.host, None).unwrap();
        assert_eq!(none.connection_id, w.host);
        assert_eq!(none.environment_id, None);
        assert_eq!(none.saved, Some(SavedKey::new(&w.host).unwrap()));

        let t = resolve::target(&w.store, &w.host, Some(&e)).unwrap();
        assert_eq!(t.connection_id, format!("{}:{e}", w.host));
        assert_eq!(t.host_id, w.host);
        assert_eq!(t.environment_id.as_deref(), Some(e.as_str()));
        assert_eq!(t.hostname, "10.0.0.1");
        assert_eq!(t.port, 2223, "the project layer still applies");
        assert_eq!(t.saved, Some(SavedKey::of(&w.host, Some(&e)).unwrap()));
        assert_eq!(
            t.auth,
            TargetAuth::Password {
                variable: Some(VarKey::environment(&e, "pw").unwrap()),
            }
        );
        assert_ne!(t, none);
    }

    #[test]
    fn an_environment_of_another_project_or_of_home_is_refused() {
        let w = world(pw_ref());
        let other = w.store.create_project("other").unwrap().id;
        let foreign = w
            .store
            .create_environment(&other, "Prod", EnvironmentKind::Production)
            .unwrap()
            .id;
        let code = |env: &str| {
            resolve::target(&w.store, &w.host, Some(env))
                .unwrap_err()
                .code
        };
        assert_eq!(code(&foreign), "not_found");
        assert_eq!(code("00000000-0000-4000-8000-0000000000ff"), "not_found");
        assert_eq!(code(" "), "invalid_input");
        assert_eq!(
            resolve::view(&w.store, &w.host, Some(&foreign))
                .unwrap_err()
                .code,
            "not_found"
        );

        let home = w
            .store
            .create_host(None, None, &draft(AuthMethod::Agent))
            .unwrap()
            .id;
        let mine = env(&w, "Dev", &[]);
        assert_eq!(
            resolve::target(&w.store, &home, Some(&mine))
                .unwrap_err()
                .code,
            "invalid_input"
        );
        let d = draft(AuthMethod::Agent);
        let code = |p: Option<&str>, h: Option<&str>, e: &str| {
            resolve::draft_target(&w.store, &d, p, h, Some(e))
                .unwrap_err()
                .code
        };
        assert_eq!(code(Some(&w.project), None, &foreign), "not_found");
        assert_eq!(code(Some(&other), None, &mine), "not_found");
        assert_eq!(code(None, None, &mine), "invalid_input");
    }

    #[test]
    fn a_draft_resolves_under_the_environment_with_its_saved_secret() {
        let w = world(pw_ref());
        let e = env(&w, "Prod", &[("port", "2200")]);
        let t = resolve::draft_target(
            &w.store,
            &draft(pw_ref()),
            Some(&w.project),
            Some(&w.host),
            Some(&e),
        )
        .unwrap();
        assert_eq!(t.port, 2200);
        assert_eq!(t.saved, Some(SavedKey::of(&w.host, Some(&e)).unwrap()));
    }

    fn typed() -> Option<Credential> {
        Some(Credential {
            secret: SecretString::from(SERVER_PASSWORD),
            remember: true,
        })
    }

    #[tokio::test]
    async fn one_host_is_connected_under_two_environments_at_once() {
        let server = start_server(57).await;
        let ssh = manager_for(&server, "unused");
        let w = world(pw_ref());
        let port = server.port.to_string();
        set(
            &w.store,
            VariableScope::Project {
                project_id: w.project.clone(),
            },
            &[("host", "127.0.0.1"), ("port", &port), ("pw", "")],
        );
        let dev = env(&w, "Dev", &[]);
        let prod = env(&w, "Prod", &[("user", "me")]);
        let a = crate::analytics::Analytics::granted_for_tests();
        let quiet: Emit = Arc::new(|_| {});
        let mut infos = Vec::new();
        for e in [None, Some(dev.as_str()), Some(prod.as_str())] {
            infos.push(
                connect_in(
                    &w.store,
                    &ssh.manager,
                    &a,
                    &w.host,
                    e,
                    typed(),
                    quiet.clone(),
                )
                .await
                .unwrap(),
            );
        }
        assert_eq!(infos[0].connection_id, w.host);
        assert_eq!(infos[1].connection_id, format!("{}:{dev}", w.host));
        assert_eq!(infos[2].environment_id.as_deref(), Some(prod.as_str()));
        assert_eq!(ssh.manager.list().await.len(), 3);
        // Each connection remembered its typed password under its own account.
        for e in [None, Some(dev.as_str()), Some(prod.as_str())] {
            let key = SavedKey::of(&w.host, e).unwrap();
            assert!(
                ssh.secrets
                    .has_saved(&key, crate::secrets::SecretKind::Password)
                    .unwrap()
            );
        }

        close_environment(&ssh.manager, &dev).await;
        let left: Vec<_> = ssh
            .manager
            .list()
            .await
            .into_iter()
            .map(|c| c.environment_id)
            .collect();
        assert_eq!(left, vec![None, Some(prod.clone())]);

        close_hosts(&ssh.manager, std::slice::from_ref(&w.host)).await;
        assert!(ssh.manager.list().await.is_empty());
    }

    #[tokio::test]
    async fn a_connect_whose_environment_is_deleted_meanwhile_is_dropped() {
        let server = start_server(58).await;
        let ssh = manager_for(&server, "unused");
        let w = world(pw_ref());
        let port = server.port.to_string();
        let e = env(
            &w,
            "Prod",
            &[("host", "127.0.0.1"), ("port", &port), ("pw", "")],
        );
        let target = resolve::target(&w.store, &w.host, Some(&e)).unwrap();
        w.store.delete_environment(&w.project, &e).unwrap();
        let current =
            || resolve::target(&w.store, &w.host, Some(&e)).is_ok_and(|now| now == target);
        let err = ssh
            .manager
            .connect(&target, typed(), &current, Arc::new(|_| {}))
            .await
            .unwrap_err();
        assert_eq!(CommandError::from(err).code, "not_found");
        assert!(ssh.manager.list().await.is_empty());
    }
}
