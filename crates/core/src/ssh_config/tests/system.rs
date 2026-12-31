//! The system file, always one of the test's own.

use super::*;

/// A home directory and `etc/ssh_config` beside it.
fn with_system(config: &str, system: &str) -> Home {
    let home = Home::new(config);
    home.file("etc/ssh_config", system);
    home
}

fn planned(home: &Home, source: &Source) -> Plan {
    let machine = Machine {
        system_config: Some(home.path().join("etc/ssh_config")),
        ..home.machine()
    };
    let cancel = Cancel::default();
    let parsed = read(source, &machine, &cancel).unwrap();
    plan(
        &parsed,
        &ConfigFile::default(),
        Target::default(),
        &machine,
        &cancel,
    )
    .unwrap()
}

fn system(read: bool) -> Option<SystemFile> {
    let file = "~/etc/ssh_config".into();
    Some(SystemFile { file, read })
}

#[test]
fn a_proxy_of_the_system_file_is_not_lost() {
    let home = with_system(
        "Host a\nHost b\n ProxyJump none\n ProxyCommand none\n",
        "Host *\n ProxyCommand corp %h\n",
    );
    let p = planned(&home, &Source::Default);
    assert_eq!(reason(&p, "a"), Reason::ProxyCommand);
    let place = host(&p, "a").refusal.clone().unwrap().place.unwrap();
    assert_eq!((&*place.file, place.line), ("~/etc/ssh_config", 2));
    assert_eq!(address(&p, "b"), "me@b:22");
    assert_eq!(p.system, system(true));
    assert_eq!(p.included_files, 0);

    // As for `ssh -F`.
    let p = planned(&home, &Source::File(default_path(&home.path())));
    assert_eq!(address(&p, "a"), "me@a:22");
    assert_eq!(p.system, None);
}

#[test]
fn the_system_file_comes_last_and_names_no_host() {
    let home = with_system(
        "User top\nHost a\n Port 5\n ProxyJump gw\nHost zz\n",
        "Port 6\nHost gw\n HostName gw.corp\n User ops\nHost only-here\nHost a\n User late\n",
    );
    let p = planned(&home, &Source::Default);
    assert_eq!(names(&p), ["gw", "a", "zz"]);
    // Its first lines are in no block, whatever block the other file ended with.
    assert_eq!(address(&p, "a"), "top@a:5");
    assert_eq!(address(&p, "zz"), "top@zz:6");
    assert_eq!(address(&p, "gw"), "top@gw.corp:6");
    assert!(host(&p, "gw").helper);
}

#[test]
fn match_final_of_the_system_file_reads_both_again() {
    let home = with_system(
        "Host a\n HostName a.corp\nHost *.corp\n User late\n",
        "Match final all\n Port 9\n",
    );
    assert_eq!(
        address(&planned(&home, &Source::Default), "a"),
        "late@a.corp:9"
    );
}

#[test]
fn its_includes_are_next_to_it() {
    let home = with_system("Host a\n", "Include conf.d/*.conf\n");
    home.file("etc/conf.d/1.conf", "Host a\n ProxyJump j\n");
    home.file(".ssh/conf.d/2.conf", "Host *\n Port 9\n");
    let p = planned(&home, &Source::Default);
    assert_eq!(address(&p, "a"), "me@a:22");
    assert_eq!(host(&p, "a").via, ["j"]);
    assert_eq!(p.included_files, 1);
}

/// Nothing says what it holds: a host it could give a proxy is not made direct.
#[test]
fn a_system_file_that_cannot_be_read_refuses_what_it_could_route() {
    let user = "Host a\n HostName x\nHost b\n HostName x\n ProxyJump j\nHost j\n HostName j.x\n ProxyJump none\n ProxyCommand none\nHost k\n HostName x\n ProxyJump none\nHost l\n ProxyJump j\nHost m\n HostName x\n ProxyJump inline.x\n";
    let big = format!(
        "Match final all\nStrictHostKeyChecking no\nbad\n# {}\n",
        "x".repeat(64 * 1024)
    );
    let missing = "Host *\n Port 9\nInclude ~/.ssh/config\n".to_owned();
    for text in [b"\xff\xfe".to_vec(), big.into_bytes(), missing.into_bytes()] {
        let home = with_system(user, "");
        home.file("etc/ssh_config", text);
        let p = planned(&home, &Source::Default);
        let file: std::sync::Arc<str> = "~/etc/ssh_config".into();
        let refused = Reason::System { file: file.clone() };
        assert_eq!(reason(&p, "a"), refused);
        assert_eq!(address(&p, "b"), "me@x:22");
        let note = NoteKind::System { file };
        assert!(host(&p, "b").notes.iter().any(|n| n.kind == note));
        // Older versions of ssh use a ProxyCommand after `ProxyJump none`.
        assert_eq!(reason(&p, "k"), refused);
        assert_eq!(reason(&p, "l"), refused, "its address");
        let jump = Reason::Jump {
            name: "inline.x".into(),
        };
        assert_eq!(reason(&p, "m"), jump);
        assert_eq!(p.system, system(false));
        assert!(p.bad_lines.is_empty() && p.never_applied.is_empty());
        assert_eq!(p.included_files, 0);
    }
    let home = Home::new(user);
    home.file("etc/ssh_config/dir", "");
    assert_eq!(planned(&home, &Source::Default).system, system(false));
}

#[test]
fn no_system_file_changes_nothing() {
    let home = Home::new("Host a\n");
    let p = planned(&home, &Source::Default);
    assert_eq!(address(&p, "a"), "me@a:22");
    assert_eq!(p.system, None);
}

#[test]
fn the_real_one_is_an_absolute_path() {
    let path = Machine::system().unwrap().system_config.unwrap();
    assert!(path.is_absolute());
    assert!(path.ends_with("ssh/ssh_config"));
}
