use super::*;

#[test]
fn lines_are_cut_as_ssh_does() {
    let p = plan_of(
        "host=\"a\" # comment\n\tHOSTNAME = 'x.y' # comment\n port=\"23\"\r\n User \"with space\\\"\"#x\n",
    );
    // ssh would send this user name; Carapace refuses it.
    assert_eq!(reason(&p, "a"), Reason::Invalid { field: Field::User });
    let p = plan_of("\u{feff}Host a\n User u#x\n");
    assert_eq!(address(&p, "a"), "u#x@a:22");
}

#[test]
fn addresses_expand_the_alias_only() {
    assert_eq!(
        address(&plan_of("Host a\n HostName %h.x.y\n"), "a"),
        "me@a.x.y:22"
    );
    for bad in ["%n.x", "%h.%d", "a%"] {
        let p = plan_of(&format!("Host a\n HostName {bad}\n"));
        assert_eq!(reason(&p, "a"), unsupported("HostName"), "{bad}");
    }
    for bad in ["a_b", "${HOME}", "a%%b", "-x y", "\"a b\""] {
        let p = plan_of(&format!("Host a\n HostName {bad}\n"));
        assert!(host(&p, "a").refusal.is_some(), "{bad}");
    }
    assert_eq!(
        reason(&plan_of("Host a_b\n"), "a_b"),
        Reason::Invalid {
            field: Field::HostName
        }
    );
}

#[test]
fn users_with_tokens_are_refused_and_a_dollar_stays_text() {
    for bad in ["u%h", "${USER}", "x%", "a%%b"] {
        let p = plan_of(&format!("Host a\n User {bad}\n"));
        assert_eq!(reason(&p, "a"), unsupported("User"), "{bad}");
    }
    let p = plan_of("Host a\n User a$c\n");
    assert_eq!(address(&p, "a"), "a$c@a:22");
    let p = plan_of("Host a\nHost b\n User x\n");
    let user = NoteKind::LocalUser { user: "me".into() };
    assert!(host(&p, "a").notes.iter().any(|n| n.kind == user));
    assert!(host(&p, "b").notes.is_empty());
}

#[test]
fn ports_are_numbers() {
    assert_eq!(address(&plan_of("Host a\n Port 0022\n"), "a"), "me@a:22");
    let p = plan_of("Host a\n Port http\n");
    assert_eq!(reason(&p, "a"), Reason::Invalid { field: Field::Port });
    for bad in ["0", "65536", "99999999999999999999999"] {
        let p = plan_of(&format!("Host a\n Port {bad}\n"));
        assert!(host(&p, "a").refusal.is_some(), "{bad}");
    }
}

#[test]
fn names_carapace_cannot_store_are_refused() {
    let long = "a".repeat(101);
    let p = plan_of(&format!("Host {long} b\n HostName x\n"));
    let refused = p.hosts[0].refusal.clone().unwrap();
    assert_eq!(refused.reason, Reason::Invalid { field: Field::Name });
    assert_eq!(p.hosts[0].name.len(), 100);
    assert_eq!(address(&p, "b"), "me@x:22");
    let p = plan_of(&format!("Host {long}\nHost b\n ProxyJump {long}\n"));
    assert_eq!(reason(&p, "b"), Reason::Jump { name: long });
}

fn key(p: &Plan, name: &str) -> String {
    match &host(p, name).auth {
        PlannedAuth::Key { path } => path.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_first_key_that_exists_is_used() {
    let home = Home::new(
        "Host a\n IdentityFile ~/.ssh/gone\n IdentityFile ~\\\\.ssh/%n-%r-%p-%u%%\nHost b\n IdentityFile ~/.ssh/gone\n IdentityFile ~/.ssh/gone2\nHost c\n IdentityFile %d/.ssh/k$x\nHost *\n User u\n",
    );
    home.file(".ssh/a-u-22-me%", "");
    let p = home.plan();
    assert_eq!(key(&p, "a"), "~/.ssh/a-u-22-me%");
    assert_eq!(key(&p, "b"), "~/.ssh/gone");
    assert_eq!(key(&p, "c"), "~/.ssh/k$x");
    assert_eq!(
        host(&p, "a").notes[0].kind,
        NoteKind::ExtraKeys { count: 1 }
    );
    assert!(host(&p, "c").notes.is_empty());
}

#[test]
fn key_paths_that_mean_something_else_are_not_used() {
    for bad in [
        "id",
        "./id",
        "~other/id",
        "~",
        "${HOME}/id",
        "~/%C",
        "//host/share/id",
        r"\\\\host\\share\\id",
        "~//host/share",
    ] {
        let p = plan_of(&format!("Host a\n User u\n IdentityFile \"{bad}\"\n"));
        let h = host(&p, "a");
        assert_eq!(h.auth, PlannedAuth::NoKey, "{bad}");
        assert_eq!(h.notes[0].kind, NoteKind::KeyPath, "{bad}");
        assert_eq!(h.notes[0].place.as_ref().unwrap().line, 3);
    }
}

/// A `$` is saved doubled, and a saved path has at most 1024 characters.
#[test]
fn a_key_path_too_long_once_saved_is_not_used() {
    let path = |tail: String| format!("~/{tail}");
    for (long, usable) in [
        (path("$".repeat(511)), true),
        (path("$".repeat(512)), false),
        (path("k".repeat(1023)), false),
        (path("%h".repeat(3000)), false),
    ] {
        let home = Home::new(&format!(
            "Host a\n User u\n IdentityFile \"{long}\"\nHost b\n User u\n"
        ));
        let p = home.plan();
        let key_path = host(&p, "a")
            .notes
            .iter()
            .any(|n| n.kind == NoteKind::KeyPath);
        assert_eq!(key_path, !usable, "{}", long.len());
        // Neither host is held back by it.
        let data = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(data.path().to_path_buf());
        let done = apply(&store, &p, &p.default_selection(), &ApplyOptions::default()).unwrap();
        assert_eq!(done.hosts.len(), 2);
    }
}

#[test]
fn names_and_users_that_do_not_show_are_refused() {
    for hidden in ['\u{202e}', '\u{200b}', '\u{2028}', '\u{3164}', '\u{7}'] {
        let shown = "a\u{fffd}b";
        // A line separator is a space, which no jump host has.
        let jump = |name: &str| match hidden.is_whitespace() {
            true => unsupported("ProxyJump"),
            false => Reason::Jump { name: name.into() },
        };
        let p = plan_of(&format!(
            "Host a{hidden}b\n HostName x\nHost c\n ProxyJump a{hidden}b\nHost d\n User a{hidden}b\nHost e\n HostName a{hidden}b\nHost f\n User u\n ProxyJump a{hidden}b@g\nHost h\n User u\n IdentityFile ~/a{hidden}b\n"
        ));
        let invalid = |field| Reason::Invalid { field };
        assert_eq!(p.hosts[0].name, shown);
        assert_eq!(reason(&p, shown), invalid(Field::Name));
        assert_eq!(reason(&p, "c"), jump(shown));
        assert_eq!(reason(&p, "d"), invalid(Field::User));
        assert_eq!(reason(&p, "e"), invalid(Field::HostName));
        assert_eq!(reason(&p, "f"), jump("g"));
        assert_eq!(host(&p, "h").notes[0].kind, NoteKind::KeyPath);
        assert!(!format!("{p:?}").contains(hidden));
        // A jump host that is no alias gets its name from the file too.
        let p = plan_of(&format!(
            "Host c\n ProxyJump a{hidden}b\nHost *\n HostName x\n"
        ));
        assert_eq!(reason(&p, "c"), jump(shown));
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_is_shown_without_what_reorders_it() {
    let home = Home::new("Host a\n User u\n Include x*\n");
    home.file(".ssh/x\u{202e}y", "ForwardAgent yes\n");
    let p = home.plan();
    let place = host(&p, "a").notes[0].place.clone().unwrap();
    assert_eq!(&*place.file, "~/.ssh/x\u{fffd}y");
}

#[test]
fn the_other_ways_to_sign_in() {
    let p = plan_of(
        "Host a\n IdentityFile none\nHost b\n PubkeyAuthentication no\n IdentityFile ~/k\nHost c\n IdentityFile none\n IdentityFile ~/k\nHost d\n",
    );
    assert_eq!(host(&p, "a").auth, PlannedAuth::Agent);
    assert_eq!(host(&p, "b").auth, PlannedAuth::Password);
    assert_eq!(key(&p, "c"), "~/k");
    assert_eq!(host(&p, "d").auth, PlannedAuth::NoKey);
    assert_eq!(p.default_key, None);

    let home = Home::new("Host a\n");
    home.file(".ssh/id_rsa", "");
    home.file(".ssh/id_ecdsa", "");
    assert_eq!(home.plan().default_key.as_deref(), Some("~/.ssh/id_ecdsa"));
}

#[test]
fn forwards_on_loopback_become_tunnels() {
    let p = plan_of(
        "Host a\n LocalForward 1 h:2\n LocalForward localhost:3 h:04\n LocalForward 127.0.0.1:5 [fe::1]:6\n LocalForward 1 h:2\n",
    );
    let got: Vec<_> = host(&p, "a")
        .tunnels
        .iter()
        .map(|t| (t.local_port, t.remote_host.as_str(), t.remote_port))
        .collect();
    assert_eq!(got, [(1, "h", 2), (3, "h", 4), (5, "fe::1", 6)]);
    assert!(tunnel_notes(host(&p, "a")).is_empty());
}

#[test]
fn other_forwards_are_noted() {
    let forwards = [
        "*:1 h:2",
        ":1 h:2",
        "0.0.0.0:1 h:2",
        "[::1]:1 h:2",
        "10.0.0.1:1 h:2",
        "/tmp/s h:2",
        "1 /tmp/s",
        "1 h_x:2",
        "1 %h:2",
        "http h:2",
        "1 h:http",
    ];
    for f in forwards {
        let p = plan_of(&format!("Host a\n LocalForward {f}\n LocalForward 9 h:9\n"));
        assert_eq!(host(&p, "a").tunnels.len(), 1, "{f}");
        assert_eq!(tunnel_notes(host(&p, "a")), [2], "{f}");
    }
    for bad in ["0 h:2", "1 h:0", "1 h", "1:h:2", "1 h:2 3", "1 ::1:2"] {
        let p = plan_of(&format!("Host a\n LocalForward {bad}\n"));
        assert_eq!(p.bad_lines[0].lines, [2], "{bad}");
        assert!(host(&p, "a").tunnels.is_empty(), "{bad}");
    }
    let p = plan_of("Host a\n LocalForward 1 h:2\n LocalForward 1 h:3\n");
    assert_eq!(tunnel_notes(host(&p, "a")), [3]);
}

#[test]
fn forwards_are_dropped_with_gateway_ports_cleared_or_beyond_the_limit() {
    let p =
        plan_of("GatewayPorts yes\nHost a\n LocalForward 1 h:2\n LocalForward localhost:3 h:2\n");
    assert_eq!(host(&p, "a").tunnels.len(), 1);
    assert_eq!(tunnel_notes(host(&p, "a")), [3]);
    let p = plan_of("ClearAllForwardings yes\nHost a\n LocalForward 1 h:2\n");
    assert!(host(&p, "a").tunnels.is_empty());
    let many: String = (1..=40)
        .map(|i| format!(" LocalForward {i} h:1\n"))
        .collect();
    let p = plan_of(&format!("Host a\n{many}"));
    assert_eq!(host(&p, "a").tunnels.len(), 32);
    assert_eq!(tunnel_notes(host(&p, "a")).len(), 8);
}

#[test]
fn options_with_an_effect_are_noted_once() {
    let p = plan_of(
        "Host a\n User u\n ForwardAgent yes\n ForwardAgent yes\n RemoteForward 1 h:2\n RemoteForward 3 h:2\n Compression yes\n ServerAliveInterval 5\n KnownHostsCommand /bin/x\n AddressFamily any\n ForwardX11 no\n IdentitiesOnly yes\nHost b\n ForwardAgent no\nHost *\n ForwardAgent yes\n",
    );
    assert_eq!(
        ignored(host(&p, "a")),
        [
            "ForwardAgent",
            "RemoteForward",
            "KnownHostsCommand",
            "IdentitiesOnly"
        ]
    );
    assert!(ignored(host(&p, "b")).is_empty());
}

#[test]
fn a_name_the_resolver_may_change_is_refused() {
    let refused = |config: &str| host(&plan_of(config), "a").refusal.is_some();
    assert!(refused("CanonicalizeHostname yes\nHost a\n"));
    assert!(refused("CanonicalizeHostname always\nHost a\n"));
    assert!(refused(
        "CanonicalizeHostname yes\nCanonicalDomains x.y\nHost a\n HostName b.c\n"
    ));
    assert!(refused(
        "CanonicalizePermittedCNAMEs *.a:*.b\nHost a\n HostName b.c.d\n"
    ));
    assert!(!refused(
        "CanonicalizeHostname yes\nCanonicalDomains x.y\nHost a\n HostName b.c.d\n"
    ));
    assert!(!refused(
        "CanonicalizeHostname yes\nHost a\n HostName 10.0.0.1\n"
    ));
    assert!(!refused("CanonicalizeHostname no\nHost a\n"));
}

/// ssh connects nowhere then, whatever else the host has.
#[test]
fn a_refused_connection_is_not_imported() {
    for config in [
        "Host a\n ProxyJump j\n RefuseConnection \"no\"\n",
        "Match user x\n RefuseConnection no\nHost a\n",
        "Host a\n RefuseConnection\n",
    ] {
        let p = plan_of(config);
        assert_eq!(reason(&p, "a"), unsupported("RefuseConnection"), "{config}");
    }
    let p = plan_of("Host b\n RefuseConnection no\nHost a\n");
    assert_eq!(address(&p, "a"), "me@a:22");
}

#[test]
fn canonicalization_that_may_be_off_is_not_guessed() {
    let maybe = "Match user x\n CanonicalizeHostname no\n";
    let yes = "Host *\n CanonicalizeHostname yes\n";
    let a = "Host a\n HostName 10.0.0.1\n";
    assert_eq!(
        reason(&plan_of(&format!("{maybe}{a}{yes}")), "a"),
        Reason::Match
    );
    assert_eq!(
        address(&plan_of(&format!("{yes}{maybe}{a}")), "a"),
        "me@10.0.0.1:22"
    );
    let no = "Host *\n CanonicalizeHostname no\n";
    assert_eq!(
        address(&plan_of(&format!("{maybe}{a}{no}{yes}")), "a"),
        "me@10.0.0.1:22"
    );
}

#[test]
fn a_forward_to_a_host_too_long_is_not_kept() {
    use super::super::syntax::{Forward, Setting, setting};
    let forward = |len: usize| {
        let args = vec!["1".to_owned(), format!("{}:2", "h".repeat(len))];
        let kind = super::super::keyword::find("LocalForward").unwrap().1;
        match setting("LocalForward", kind, "", args) {
            Some(Setting::LocalForward(f)) => f,
            _ => panic!("no forward"),
        }
    };
    assert!(matches!(forward(253), Forward::Local { .. }));
    assert_eq!(forward(254), Forward::Other);
    let p = plan_of(&format!("Host a\n LocalForward 1 {}:2\n", "h".repeat(254)));
    assert_eq!(tunnel_notes(host(&p, "a")), [2]);
}
