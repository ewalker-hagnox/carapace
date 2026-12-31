//! The system file, always one of the test's own.

use super::*;

/// A home directory and `etc/ssh_config` beside it.
fn with_system(config: &str, system: &str) -> Home {
    let home = Home::new(config);
    home.file("etc/ssh_config", system);
    home
}

fn planned(home: &Home, source: &Source) -> Plan {
    planned_on(home, source, &Disk)
}

fn planned_on(home: &Home, source: &Source, files: &dyn Files) -> Plan {
    let machine = Machine {
        files,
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

fn system(state: SystemState) -> Option<SystemFile> {
    let file = "~/etc/ssh_config".into();
    Some(SystemFile { file, state })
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
    assert_eq!(p.system, system(SystemState::Read));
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
        assert_eq!(p.system, system(SystemState::Failed));
        assert!(p.bad_lines.is_empty() && p.never_applied.is_empty());
        assert_eq!(p.included_files, 0);
    }
    let home = Home::new(user);
    home.file("etc/ssh_config/dir", "");
    assert_eq!(
        planned(&home, &Source::Default).system,
        system(SystemState::Failed)
    );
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

/// Not allowed to open the file of this name, or to look at it.
struct Denied {
    name: &'static str,
    looks: bool,
}

impl Files for Denied {
    fn kind(&self, path: &Path) -> FileKind {
        match path.ends_with(self.name) && !self.looks {
            true => FileKind::Denied,
            false => Disk.kind(path),
        }
    }

    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
        match path.ends_with(self.name) {
            true => Err(io::ErrorKind::PermissionDenied.into()),
            false => Disk.read(path, max),
        }
    }

    fn list(&self, dir: &Path, entry: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()> {
        Disk.list(dir, entry)
    }
}

/// `ssh` does without a system file it may not open, not without a part of one.
#[test]
fn a_system_file_that_is_not_for_this_user_is_skipped() {
    let home = with_system("Host a\n User u\n", "Include part\n");
    home.file("etc/part", "Host *\n ProxyCommand x\n");
    let file: std::sync::Arc<str> = "~/etc/ssh_config".into();
    for looks in [true, false] {
        let name = "ssh_config";
        let p = planned_on(&home, &Source::Default, &Denied { name, looks });
        assert_eq!(address(&p, "a"), "u@a:22");
        let note = NoteKind::System { file: file.clone() };
        assert_eq!(host(&p, "a").notes.len(), 1);
        assert_eq!(host(&p, "a").notes[0].kind, note);
        assert_eq!(p.system, system(SystemState::Denied));

        let name = "part";
        let p = planned_on(&home, &Source::Default, &Denied { name, looks });
        assert_eq!(reason(&p, "a"), Reason::System { file: file.clone() });
        assert_eq!(p.system, system(SystemState::Failed));
    }
}

#[test]
fn a_host_full_of_notes_still_tells_that_the_system_file_was_skipped() {
    let forwards: String = (1..=150)
        .map(|n| format!(" LocalForward {n} localhost:{n}\n"))
        .collect();
    let home = with_system(&format!("Match exec x\n{forwards}Host a\n User u\n"), "");
    let (name, looks) = ("ssh_config", true);
    let p = planned_on(&home, &Source::Default, &Denied { name, looks });
    let notes = &host(&p, "a").notes;
    assert!(notes.len() > 100, "{}", notes.len());
    assert!((notes.iter()).any(|n| matches!(n.kind, NoteKind::System { .. })));
}

#[cfg(unix)]
#[test]
fn the_disk_tells_what_is_not_for_this_user() {
    use std::os::unix::fs::PermissionsExt;
    let home = with_system("Host a\n User u\n", "");
    let set = |name: &str, mode| {
        fs::set_permissions(home.path().join(name), fs::Permissions::from_mode(mode)).unwrap()
    };
    for name in ["etc/ssh_config", "etc"] {
        set(name, 0);
        // Root opens it all the same.
        let denied = fs::read(home.path().join("etc/ssh_config")).is_err();
        let state = match denied {
            true => SystemState::Denied,
            false => SystemState::Read,
        };
        assert_eq!(planned(&home, &Source::Default).system, system(state));
        set(name, 0o700);
    }
}
