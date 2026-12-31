use super::*;
use crate::config::Node;

struct World {
    _dir: tempfile::TempDir,
    store: ConfigStore,
    target: Target,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    let project = store.create_project("Shop").unwrap();
    let edge = store
        .create_collection(Some(&project.id), None, "Edge")
        .unwrap();
    World {
        _dir: dir,
        store,
        target: Target {
            project_id: Some(project.id),
            parent_id: Some(edge.id),
        },
    }
}

impl World {
    fn config(&self) -> ConfigFile {
        self.store.snapshot().unwrap()
    }

    fn plan(&self, text: &str) -> Plan {
        Home::new(text).plan_in(&self.config(), self.target.clone())
    }

    fn add(&self, parent: bool, input: &HostInput) -> Host {
        let parent = self.target.parent_id.as_deref().filter(|_| parent);
        self.store
            .create_host(self.target.project_id.as_deref(), parent, input)
            .unwrap()
    }

    fn apply(&self, plan: &Plan) -> Applied {
        apply(
            &self.store,
            plan,
            &plan.default_selection(),
            &ApplyOptions::default(),
        )
        .unwrap()
    }
}

fn host_names(applied: &Applied) -> Vec<&str> {
    applied.hosts.iter().map(|h| h.name.as_str()).collect()
}

fn same_address(h: &PlannedHost) -> bool {
    h.notes.iter().any(|n| n.kind == NoteKind::SameAddress)
}

#[test]
fn a_selection_is_written_with_its_jump_hosts() {
    let w = world();
    let p = w.plan("Host db\n HostName db.x\n User a$b${c\n ProxyJump gw.x\n LocalForward 5432 pg:5432\n IdentityFile ~/k$\nHost web\nHost off\n");
    assert_eq!(names(&p), ["db", "web", "off"]);
    // `${` in a user is refused; a plain dollar is not.
    assert!(host(&p, "db").refusal.is_some());

    let p = w.plan("Host db\n HostName db.x\n User a$b\n ProxyJump gw.x\n LocalForward 5432 pg:5432\n IdentityFile ~/k$\nHost web\nHost off\n");
    let options = ApplyOptions {
        no_key: NoKey::Agent,
        collection: Some("SSH config".into()),
    };
    let db = BTreeSet::from([1]);
    let done = apply(&w.store, &p, &db, &options).unwrap();
    let collection = done.collection.clone().unwrap();
    assert_eq!(collection.name, "SSH config");
    assert_eq!(collection.parent_id, w.target.parent_id);
    assert_eq!(host_names(&done), ["gw.x", "db"]);
    assert_eq!(done.tunnels, 1);
    let [gw, db_host] = &done.hosts[..] else {
        panic!()
    };
    assert_eq!(db_host.jump_host_id.as_deref(), Some(&*gw.id));
    assert_eq!(db_host.parent_id.as_deref(), Some(&*collection.id));
    assert_eq!(db_host.username, "a$$b");
    assert!(!db_host.tunnels[0].start_at_connect);
    assert_eq!(
        db_host.auth,
        AuthMethod::Key {
            key_path: "~/k$$".into(),
            passphrase: None
        }
    );
    let config = w.config();
    assert_eq!(config.host(&db_host.id), Some(db_host));
    assert!(config.variables.is_empty() && config.keys.is_empty());
    assert!(config.projects[0].variables.is_empty());

    // Read again: all there. A second import gets another collection.
    let again =
        w.plan("Host db\n HostName db.x\n User a$b\n ProxyJump gw.x\nHost new\n ProxyJump gw.x\n");
    assert_eq!(names(&again), ["db", "new"]);
    assert!(host(&again, "db").exists);
    assert_eq!(
        host(&again, "new").jump,
        Some(Jump::Existing(gw.id.clone()))
    );
    assert_eq!(again.collection_name("SSH config"), "SSH config (2)");
    assert_eq!(again.default_selection(), BTreeSet::from([1]));
    let done = apply(&w.store, &again, &again.default_selection(), &options).unwrap();
    assert_eq!(done.collection.unwrap().name, "SSH config (2)");
    assert_eq!(done.hosts[0].jump_host_id.as_deref(), Some(&*gw.id));
}

#[test]
fn hosts_without_a_key_follow_the_choice() {
    let w = world();
    let home = Home::new("Host a\nHost b\n IdentityFile none\nHost c\n PubkeyAuthentication no\n");
    home.file(".ssh/id_ed25519", "");
    let p = home.plan_in(&w.config(), w.target.clone());
    let all = p.default_selection();
    assert!(p.asks_for_key(&all));
    assert!(!p.asks_for_key(&BTreeSet::from([1, 2])));
    let options = ApplyOptions {
        no_key: NoKey::DefaultKey,
        collection: None,
    };
    let done = apply(&w.store, &p, &all, &options).unwrap();
    assert!(
        matches!(&done.hosts[0].auth, AuthMethod::Key { key_path, .. } if key_path == "~/.ssh/id_ed25519")
    );
    assert_eq!(done.hosts[1].auth, AuthMethod::Agent);
    assert_eq!(done.hosts[2].auth, AuthMethod::Password { password: None });
}

#[test]
fn a_host_is_there_only_with_the_same_route_in_the_same_scope() {
    let w = world();
    w.add(false, &input("A.x", "me", "22"));
    w.add(false, &input("v.x", "${user}", "22"));
    w.store
        .create_host(None, None, &input("home.x", "me", "22"))
        .unwrap();
    let p = w.plan("Host a\n HostName a.X\nHost b\n HostName a.x\n ProxyJump gw\nHost c\n HostName a.x\n Port 23\nHost v.x\nHost home.x\n");
    assert!(host(&p, "a").exists && !same_address(host(&p, "a")));
    let b = host(&p, "b");
    assert!(!b.exists && same_address(b));
    for name in ["c", "v.x", "home.x"] {
        assert!(
            !host(&p, name).exists && !same_address(host(&p, name)),
            "{name}"
        );
    }
    // Chosen anyway, it is created; what jumps through it uses the one that was there.
    let done = apply(&w.store, &p, &BTreeSet::from([0]), &ApplyOptions::default()).unwrap();
    assert_eq!(host_names(&done), ["a"]);
}

#[test]
fn taken_names_get_a_number() {
    let w = world();
    w.add(true, &input("DB", "other", "22"));
    let p = w.plan("Host db\nHost Db\nHost web\n");
    let all = p.default_selection();
    let preview: Vec<String> = p.names(&all, false).into_values().collect();
    assert_eq!(preview, ["db (2)", "Db (3)", "web"]);
    assert_eq!(p.names(&all, true)[&0], "db");
    assert_eq!(host_names(&w.apply(&p)), preview);
}

#[test]
fn an_import_is_all_or_nothing() {
    let w = world();
    let gw = w.add(false, &input("gw", "me", "22"));
    let p = w.plan("Host a\nHost b\n ProxyJump gw\n");
    assert_eq!(host(&p, "b").jump, Some(Jump::Existing(gw.id.clone())));
    let fails = |p: &Plan, options: &ApplyOptions| {
        let before = w.config();
        let e = apply(&w.store, p, &p.default_selection(), options).unwrap_err();
        assert_eq!(w.config(), before);
        e
    };
    let blank = ApplyOptions {
        collection: Some("  ".into()),
        ..ApplyOptions::default()
    };
    assert!(matches!(fails(&p, &blank), ConfigError::InvalidInput(_)));

    // The jump host now goes elsewhere, then is gone.
    w.store
        .update_host(&gw.id, &input("gw", "me", "23"))
        .unwrap();
    assert!(matches!(
        fails(&p, &ApplyOptions::default()),
        ConfigError::Changed
    ));
    w.store.delete_host(&gw.id).unwrap();
    assert!(matches!(
        fails(&p, &ApplyOptions::default()),
        ConfigError::Changed
    ));

    let gone = w.plan("Host a\n");
    w.store
        .delete_collection(w.target.parent_id.as_deref().unwrap())
        .unwrap();
    assert!(matches!(
        fails(&gone, &ApplyOptions::default()),
        ConfigError::NotFound("collection")
    ));
}

#[test]
fn nothing_selected_writes_nothing() {
    let w = world();
    let p = w.plan("Host a\n ProxyCommand x\n");
    let before = w.config();
    let done = apply(
        &w.store,
        &p,
        &BTreeSet::from([0, 7]),
        &ApplyOptions::default(),
    )
    .unwrap();
    assert!(done.hosts.is_empty());
    assert_eq!(w.config(), before);
}

#[test]
fn a_full_file_of_hosts_is_planned_and_written() {
    let w = world();
    let mut text: String = (0..1999)
        .map(|i| format!("Host h{i}\n HostName h{i}.x\n ProxyJump gw\n"))
        .collect();
    text.push_str("Host gw\n");
    let done = w.apply(&w.plan(&text));
    assert_eq!(done.hosts.len(), 2000);
    let config = w.config();
    let hosts = config.nodes.iter().filter_map(Node::as_host);
    assert_eq!(hosts.filter(|h| h.jump_host_id.is_some()).count(), 1999);
}
