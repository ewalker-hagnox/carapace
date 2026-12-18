use super::*;
use crate::config::model::{Request, RequestAuth, RequestDefinition};

fn request(n: u32, name: &str, project: Option<u32>, url: &str) -> Node {
    Node::Request(Request {
        id: id(n),
        name: name.into(),
        project_id: project.map(id),
        parent_id: None,
        definition: RequestDefinition {
            url: url.into(),
            auth: RequestAuth::Bearer {
                token: Some("${tok}".into()),
            },
            ..RequestDefinition::default()
        },
    })
}

#[test]
fn requests_match_by_name_among_requests_only() {
    let here = local(
        vec![secret("tok")],
        vec![],
        vec![
            host(1, "api", None, None),
            request(2, "api", None, "https://a.example/"),
        ],
    );
    let theirs = local(
        vec![secret("tok")],
        vec![],
        vec![request(3, "API", None, "https://b.example/")],
    );
    let f = file(FileScope::Home, &theirs, vec![]);

    let merged = run(&here, &f, Strategy::Merge);
    assert_eq!(row(&merged, ItemKind::Request).updated, 1);
    assert_eq!(row(&merged, ItemKind::Host).updated, 0);
    let r = merged.result.request(&id(2)).unwrap();
    assert_eq!(r.definition.url, "https://b.example/");
    let item = merged
        .plan
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Request)
        .unwrap();
    assert_eq!(item.action, Action::Update);
    assert_eq!(item.reason, Reason::SameName);
    assert_eq!(item.changes[0].field, Field::Name);
    assert_eq!(item.changes[1].field, Field::Url);
    assert_eq!(item.changes[1].to, "https://b.example/");

    let both = run(&here, &f, Strategy::Duplicate);
    assert_eq!(row(&both, ItemKind::Request).copied, 1);
    let mut names: Vec<&str> = both
        .result
        .nodes
        .iter()
        .filter_map(Node::as_request)
        .map(|r| r.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, vec!["API (imported)", "api"]);
    assert_eq!(both.result.host(&id(1)).unwrap().name, "api");

    let replaced = run(
        &local(vec![], vec![], vec![request(9, "old", None, "https://o/")]),
        &f,
        Strategy::Replace,
    );
    assert_eq!(row(&replaced, ItemKind::Request).removed, 1);
    assert_eq!(row(&replaced, ItemKind::Request).added, 1);
}

#[test]
fn a_request_sending_a_stored_secret_to_another_origin_is_listed() {
    let here = local(
        vec![secret("tok"), plain("base", "a.example")],
        vec![],
        vec![request(2, "call", None, "https://${base}/v1")],
    );
    let moved = local(
        vec![secret("tok"), plain("base", "b.example:8443")],
        vec![],
        vec![
            request(2, "call", None, "https://${base}/v1"),
            request(3, "new", None, "http://c.example/"),
        ],
    );
    let f = file(FileScope::Home, &moved, vec![]);
    let out = run_with(&here, &f, &[], &[], true, Strategy::Merge);
    let sent: Vec<(SentBy, &str, Option<&str>, &str)> = out
        .plan
        .secrets_sent_to
        .iter()
        .map(|s| (s.kind, s.host.as_str(), s.from.as_deref(), s.to.as_str()))
        .collect();
    assert_eq!(
        sent,
        vec![
            (
                SentBy::Request,
                "call",
                Some("https://a.example"),
                "https://b.example:8443"
            ),
            (SentBy::Request, "new", None, "http://c.example"),
        ]
    );
    assert!(
        out.plan.secrets_sent_to.iter().all(|s| s.variable == "tok"),
        "{:?}",
        out.plan.secrets_sent_to
    );

    let same = file(FileScope::Home, &here, vec![]);
    let out = run_with(&here, &same, &[], &[], true, Strategy::Merge);
    assert!(out.plan.secrets_sent_to.is_empty());
    let out = run_with(&here, &f, &[], &[], false, Strategy::Merge);
    assert!(out.plan.secrets_sent_to.is_empty());
}

#[test]
fn placed_requests_count_in_needs_secret_and_undefined() {
    let theirs = local(
        vec![secret("tok")],
        vec![],
        vec![request(3, "r", None, "https://${nowhere}/")],
    );
    let f = file(FileScope::Home, &theirs, vec![]);
    let out = run_with(
        &local(vec![], vec![], vec![]),
        &f,
        &[],
        &[],
        false,
        Strategy::Merge,
    );
    assert_eq!(
        out.plan.needs_secret,
        vec![NeedsSecret {
            scope: SecretScope::Global,
            name: "tok".into(),
            host_count: 0,
            request_count: 1,
        }]
    );
    assert_eq!(
        out.plan.undefined_variables,
        vec![Undefined {
            name: "nowhere".into(),
            host_count: 0,
            request_count: 1,
        }]
    );
}
