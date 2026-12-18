use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::config::model::{RequestAuth, Row};
use crate::config::{EnvironmentKind, Variable, VariableKind, VariableScope};
use crate::http::HttpState;
use crate::secrets::{MemoryBackend, VarKey};

struct World {
    _dir: tempfile::TempDir,
    store: ConfigStore,
    secrets: SecretStore,
    env: String,
    home_request: String,
    request: String,
}

fn var(name: &str, kind: VariableKind, value: Option<&str>) -> Variable {
    Variable {
        name: name.into(),
        kind,
        value: value.map(str::to_owned),
    }
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    let (secrets, _) = MemoryBackend::store();
    let project = store.create_project("Api").unwrap().id;
    let env = store
        .create_environment(&project, "Staging", EnvironmentKind::Staging)
        .unwrap()
        .id;
    store
        .set_variables(
            &VariableScope::Global,
            &[var("tok", VariableKind::Secret, None)],
        )
        .unwrap();
    store
        .set_variables(
            &VariableScope::Environment {
                project_id: project.clone(),
                environment_id: env.clone(),
            },
            &[
                var("host", VariableKind::Plain, Some("127.0.0.1")),
                var("etok", VariableKind::Secret, None),
            ],
        )
        .unwrap();
    let home_request = store.create_request(None, None, "home", None).unwrap().id;
    let request = store
        .create_request(Some(&project), None, "r", None)
        .unwrap()
        .id;
    World {
        _dir: dir,
        store,
        secrets,
        env,
        home_request,
        request,
    }
}

fn draft(url: &str, token: &str) -> RequestDefinition {
    RequestDefinition {
        url: url.into(),
        auth: RequestAuth::Bearer {
            token: Some(token.into()),
        },
        ..RequestDefinition::default()
    }
}

fn prepare_in(w: &World, request: &str, d: &RequestDefinition, env: Option<&str>) -> Res<Ready> {
    let cfg = w.store.snapshot().unwrap();
    prepare(&cfg, &w.secrets, request, d, env)
}

fn code_and_key(r: Res<Ready>) -> (&'static str, Option<&'static str>) {
    let e = r.err().expect("an error");
    (e.code, e.key)
}

#[test]
fn reads_the_secrets_a_send_needs_and_names_the_ones_without_a_value() {
    let w = world();
    let d = draft("https://${host}/", "${etok}");
    let e = prepare_in(&w, &w.request, &d, Some(&w.env)).err().unwrap();
    assert_eq!(e.code, "secret_not_set");
    assert_eq!(e.key, Some("errors.http.secretNotSet"));
    assert_eq!(e.params["name"], "etok");
    assert_eq!(e.params["env"], "Staging");

    w.secrets
        .set_var(
            &VarKey::environment(&w.env, "etok").unwrap(),
            &SecretString::from("value-1".to_owned()),
        )
        .unwrap();
    let ready = prepare_in(&w, &w.request, &d, Some(&w.env)).unwrap();
    assert_eq!(ready.request.url, "https://127.0.0.1/");
    assert_eq!(ready.secrets.0.len(), 1);
    let env = ready.environment.unwrap();
    assert_eq!(
        (env.id.as_str(), env.name.as_str()),
        (w.env.as_str(), "Staging")
    );

    let d = draft("https://a.example/", "${tok}");
    assert_eq!(
        code_and_key(prepare_in(&w, &w.home_request, &d, None)),
        ("secret_not_set", Some("errors.http.secretNotSetNone"))
    );
}

#[test]
fn refuses_before_any_network_call() {
    let w = world();
    let d = draft("https://${host}/", "${tok}");
    let e = prepare_in(&w, &w.request, &d, None).err().unwrap();
    assert_eq!(
        (e.code, e.key),
        (
            "missing_variables",
            Some("errors.http.missingVariablesNone")
        )
    );
    assert_eq!(e.params["names"], "host");
    let other = w.store.create_project("Other").unwrap().id;
    let foreign = w
        .store
        .create_environment(&other, "Prod", EnvironmentKind::Production)
        .unwrap()
        .id;
    let e = prepare_in(&w, &w.request, &d, Some(&foreign))
        .err()
        .unwrap();
    assert_eq!(e.code, "not_found");
    assert_eq!(
        code_and_key(prepare_in(&w, &w.home_request, &d, Some(&w.env))),
        ("invalid_input", Some("errors.http.environmentInHome"))
    );
    let e = prepare_in(&w, "nope", &d, None).err().unwrap();
    assert_eq!(e.code, "not_found");
    assert_eq!(e.params["what"], "request");

    let d = draft("https://${tok}/", "${tok}");
    assert_eq!(
        code_and_key(prepare_in(&w, &w.home_request, &d, None)),
        ("secret_in_url", Some("errors.http.secretInUrl"))
    );
    let mut d = draft("https://a.example/", "${tok}");
    d.settings.timeout_secs = 0;
    assert_eq!(
        code_and_key(prepare_in(&w, &w.home_request, &d, None)),
        ("invalid_input", Some("errors.config.requestTimeout"))
    );
    let mut d = draft("https://a.example/", "${tok}");
    d.query = vec![Row {
        name: "${tok}".into(),
        value: String::new(),
        enabled: true,
    }];
    assert_eq!(
        code_and_key(prepare_in(&w, &w.home_request, &d, None)),
        ("invalid_input", Some("errors.config.secretInPlainField"))
    );
    let mut missing_in_env = draft("https://${nope}/", "${etok}");
    missing_in_env.auth = RequestAuth::None;
    let e = prepare_in(&w, &w.request, &missing_in_env, Some(&w.env))
        .err()
        .unwrap();
    assert_eq!(e.key, Some("errors.http.missingVariables"));
    assert_eq!(e.params["env"], "Staging");
    assert_eq!(e.params["count"], 1);
}

#[tokio::test]
async fn sends_under_the_environment_and_refuses_a_second_send_with_the_same_id() {
    let w = world();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .await;
        }
    });
    let http = HttpState::default();
    let mut d = draft(&format!("http://${{host}}:{port}/"), "");
    d.auth = RequestAuth::None;
    let result = send(
        &w.store,
        &w.secrets,
        &http,
        &w.request,
        &d,
        Some(&w.env),
        "s1",
    )
    .await
    .unwrap();
    assert_eq!(result.status, 204);
    assert_eq!(result.environment.unwrap().name, "Staging");
    assert!(http.responses.get(&result.response_id).is_some());

    let _running = http.sends.begin("s2").unwrap();
    let e = send(
        &w.store,
        &w.secrets,
        &http,
        &w.request,
        &d,
        Some(&w.env),
        "s2",
    )
    .await
    .unwrap_err();
    assert_eq!(
        (e.code, e.key),
        ("conflict", Some("errors.http.sendRunning"))
    );

    let _more: Vec<_> = (0..crate::http::MAX_SENDS - 1)
        .map(|i| http.sends.begin(&format!("busy{i}")).unwrap())
        .collect();
    let e = send(
        &w.store,
        &w.secrets,
        &http,
        &w.request,
        &d,
        Some(&w.env),
        "s3",
    )
    .await
    .unwrap_err();
    assert_eq!(
        (e.code, e.key),
        ("conflict", Some("errors.http.tooManySends"))
    );
    assert_eq!(e.params["max"], 8);
}

async fn serve_once(response: &'static [u8]) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).await;
            let _ = s.write_all(response).await;
        }
    });
    port
}

#[tokio::test]
async fn saves_the_kept_body_outside_the_app_home_only() {
    let w = world();
    let port = serve_once(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
    )
    .await;
    let http = HttpState::default();
    let mut d = draft(&format!("http://127.0.0.1:{port}/x"), "");
    d.auth = RequestAuth::None;
    let result = send(&w.store, &w.secrets, &http, &w.home_request, &d, None, "s")
        .await
        .unwrap();
    assert_eq!(result.status, 200);
    assert!(body_file_name(&http, &result.response_id).is_some());

    let out = tempfile::tempdir().unwrap();
    let name = save_body(
        &http,
        w.store.dir(),
        &result.response_id,
        out.path().join("body.txt"),
    )
    .unwrap();
    assert_eq!(name, "body.txt");
    assert_eq!(
        std::fs::read_to_string(out.path().join("body.txt")).unwrap(),
        "hello"
    );

    let e = save_body(
        &http,
        w.store.dir(),
        &result.response_id,
        w.store.dir().join("body.txt"),
    )
    .unwrap_err();
    assert_eq!(e.key, Some("errors.dataTransfer.insideHome"));
    let e = save_body(&http, w.store.dir(), &result.response_id, out.path().into()).unwrap_err();
    assert_eq!(e.key, Some("errors.dataTransfer.folderNamed"));
    let e = save_body(
        &http,
        w.store.dir(),
        &result.response_id,
        out.path().join("missing").join("b.txt"),
    )
    .unwrap_err();
    assert_eq!(e.key, Some("errors.dataTransfer.folderMissing"));

    drop_response(&http, &result.response_id);
    let e = save_body(
        &http,
        w.store.dir(),
        &result.response_id,
        out.path().join("again.txt"),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.key),
        ("not_found", Some("errors.http.responseGone"))
    );
}

#[tokio::test]
async fn a_cancelled_send_stops_with_cancelled() {
    let w = world();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        // Accepts and never answers.
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    let http = std::sync::Arc::new(HttpState::default());
    let mut d = draft(&format!("http://127.0.0.1:{port}/"), "");
    d.auth = RequestAuth::None;
    let (store, secrets, request) = (w.store, w.secrets.clone(), w.home_request.clone());
    let running = {
        let http = http.clone();
        tokio::spawn(async move { send(&store, &secrets, &http, &request, &d, None, "slow").await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    cancel(&http, "slow");
    let e = running.await.unwrap().unwrap_err();
    assert_eq!(e.code, "cancelled");
}
