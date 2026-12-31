use super::*;
use crate::config::ConfigFile;
use crate::config::model::AuthMethod;

fn store() -> (tempfile::TempDir, ConfigStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    (dir, store)
}

fn new(name: &str, jump: Option<NewJump>) -> NewHost {
    NewHost {
        input: HostInput {
            name: name.into(),
            hostname: "h".into(),
            port: "22".into(),
            username: "u".into(),
            auth: AuthMethod::Agent,
            jump_host_id: Some("not read".into()),
        },
        jump,
        tunnels: Vec::new(),
    }
}

fn batch(hosts: Vec<NewHost>) -> NewHosts {
    NewHosts {
        hosts,
        ..NewHosts::default()
    }
}

#[test]
fn hosts_can_name_a_later_one_as_jump_host() {
    let (_d, s) = store();
    let hosts = vec![new("a", Some(NewJump::New(1))), new("b", None)];
    let added = s.add_hosts(None, None, &batch(hosts)).unwrap();
    assert_eq!(added.hosts[0].jump_host_id, Some(added.hosts[1].id.clone()));
    assert_eq!(added.hosts[1].jump_host_id, None);
    assert_eq!(added.collection, None);
}

#[test]
fn a_bad_link_or_host_writes_nothing() {
    let (_d, s) = store();
    let chain: Vec<NewHost> = (0..6)
        .map(|i| new(&i.to_string(), (i < 5).then_some(NewJump::New(i + 1))))
        .collect();
    let mut invalid = new("x", None);
    invalid.input.hostname = "a b".into();
    for hosts in [
        chain,
        vec![new("a", Some(NewJump::New(0)))],
        vec![new("a", Some(NewJump::New(3)))],
        vec![new("a", Some(NewJump::Existing("gone".into())))],
        vec![new("ok", None), invalid],
    ] {
        assert!(s.add_hosts(None, None, &batch(hosts)).is_err());
        assert_eq!(s.snapshot().unwrap(), ConfigFile::default());
    }
}

#[test]
fn the_node_and_depth_limits_hold() {
    let (_d, s) = store();
    let hosts = (0..MAX_NODES).map(|i| new(&i.to_string(), None)).collect();
    let mut full = batch(hosts);
    full.collection = Some("c".into());
    assert!(matches!(
        s.add_hosts(None, None, &full),
        Err(ConfigError::InvalidInput(_))
    ));
    let mut parent = None;
    for i in 0..MAX_DEPTH {
        let c = s.create_collection(None, parent.as_deref(), &i.to_string());
        parent = Some(c.unwrap().id);
    }
    let mut deep = batch(vec![new("a", None)]);
    deep.collection = Some("c".into());
    assert!(s.add_hosts(None, parent.as_deref(), &deep).is_err());
    deep.collection = None;
    assert!(s.add_hosts(None, parent.as_deref(), &deep).is_ok());
}
