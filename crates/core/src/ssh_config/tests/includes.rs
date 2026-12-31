use super::*;

const MIB: usize = 1024 * 1024;

fn failed_at(home: &Home, file: &str, line: usize) {
    let place = Place {
        file: file.into(),
        line,
    };
    assert_eq!(home.read().unwrap_err(), ReadError::Include(place));
}

#[test]
fn includes_are_read_in_place_and_in_order() {
    let home = Home::new("Include conf.d/*.conf ~/other gone.conf no/*/x\nHost a\n User late\n");
    home.file(".ssh/conf.d/2.conf", "Host a\n User two\n Port 2\n");
    home.file(".ssh/conf.d/1.conf", "Host a\n User one\n");
    home.file(".ssh/conf.d/.3.conf", "Host hidden\n");
    home.file(".ssh/conf.d/4.txt", "Host text\n");
    home.file(".ssh/conf.d/dir.conf/x", "Host dir\n");
    home.file("other", "Host b\n");
    let p = home.plan();
    assert_eq!(names(&p), ["a", "b"]);
    assert_eq!(address(&p, "a"), "one@a:2");
    assert_eq!(p.source, "~/.ssh/config");
    assert_eq!(p.included_files, 3);
    assert_eq!(&*host(&p, "b").place.as_ref().unwrap().file, "~/other");
}

#[test]
fn an_include_depends_on_the_block_it_is_in() {
    let home =
        Home::new("Host a\n Include in\n HostName after\nHost b\nMatch user x\n Include maybe\n");
    home.file(".ssh/in", "User top\nHost b c\n Port 5\nHost *\n Port 7\n");
    home.file(".ssh/maybe", "Host b\n Port 9\n");
    let p = home.plan();
    // `b` and `c` cannot get anything from a block for `a`, and `c` has no other.
    assert_eq!(names(&p), ["a", "b"]);
    assert_eq!(address(&p, "a"), "top@after:7");
    assert_eq!(reason(&p, "b"), Reason::Match);
    assert_eq!(
        &*host(&p, "b")
            .refusal
            .as_ref()
            .unwrap()
            .place
            .as_ref()
            .unwrap()
            .file,
        "~/.ssh/maybe"
    );
}

#[test]
fn an_include_that_cannot_be_followed_fails_the_read() {
    for arg in [
        "%d/x",
        "${HOME}/x",
        "~other/x",
        "conf[12]",
        "\"\"",
        "\"x",
        // A plain absolute path elsewhere than on Windows.
        #[cfg(windows)]
        "//host/share/x",
        "",
    ] {
        let home = Home::new(&format!("Host a\nInclude {arg}\n"));
        failed_at(&home, "~/.ssh/config", 2);
    }
    let home = Home::new("Host a\nInclude ok\n");
    home.file(".ssh/ok", "\n\nInclude bin\n");
    for bytes in [&b"Host \xff\xfe"[..], b"H\0o\0s\0t\0"] {
        home.file(".ssh/bin", bytes);
        failed_at(&home, "~/.ssh/ok", 3);
    }
}

#[test]
fn a_file_the_system_refuses_fails_the_read() {
    struct Locked;
    impl Files for Locked {
        fn kind(&self, path: &Path) -> FileKind {
            Disk.kind(path)
        }
        fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
            match path.ends_with("locked") {
                true => Err(io::ErrorKind::PermissionDenied.into()),
                false => Disk.read(path, max),
            }
        }
        fn list(&self, _: &Path, _: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
    for include in ["locked", "../.ssh/*"] {
        let home = Home::new(&format!("Host a\nInclude {include}\n"));
        let locked = home.file(".ssh/locked", "Host b\n");
        let machine = Machine {
            files: &Locked,
            ..home.machine()
        };
        let read = |s: &Source| read(s, &machine, &Cancel::default()).unwrap_err();
        assert!(matches!(read(&Source::Default), ReadError::Include(_)));
        let locked = Source::File(locked);
        assert!(matches!(read(&locked), ReadError::Unreadable { .. }));
    }
}

#[test]
fn the_file_itself_must_be_there_and_be_text() {
    let home = Home::new("Host a\n");
    let machine = home.machine();
    let path = |name: &str| home.path().join(name);
    let read = |path: &Path| {
        let source = Source::File(path.to_owned());
        read(&source, &machine, &Cancel::default())
    };
    assert_eq!(
        read(&path("gone")).unwrap_err(),
        ReadError::Missing {
            path: "~/gone".into()
        }
    );
    assert_eq!(
        read(&path(".ssh")).unwrap_err(),
        ReadError::Unreadable {
            path: "~/.ssh".into()
        }
    );
    let binary = home.file("binary", b"\xff\xfeH\0");
    assert!(matches!(read(&binary), Err(ReadError::Unreadable { .. })));
    let share = Path::new("//host/share/config");
    if cfg!(windows) {
        assert!(matches!(read(share), Err(ReadError::Unreadable { .. })));
    }
}

#[test]
fn limits_are_named() {
    let limit = |home: &Home, limit: Limit| {
        assert_eq!(home.read().unwrap_err(), ReadError::TooLarge(limit));
    };
    limit(&Home::new("Host a\nInclude config\n"), Limit::IncludeDepth);
    let long = format!("Host a\n# {}\n", "x".repeat(64 * 1024));
    limit(&Home::new(&long), Limit::LineBytes);
    limit(&Home::new(&"#\n".repeat(MIB / 2 + 1)), Limit::FileBytes);
    let aliases: String = (0..2001).map(|i| format!("Host h{i}\n")).collect();
    limit(&Home::new(&aliases), Limit::Aliases);

    let home = Home::new("Include d/*\nHost a\n");
    for i in 0..64 {
        home.file(&format!(".ssh/d/{i}"), "");
    }
    limit(&home, Limit::Files);
    let home = Home::new("Include d/*\nHost a\n");
    for i in 0..5 {
        home.file(&format!(".ssh/d/{i}"), "#\n".repeat(MIB / 2 - 1));
    }
    limit(&home, Limit::TotalBytes);
}

#[test]
fn sixteen_nested_includes_are_read() {
    let home = Home::new("Include i1\n");
    for i in 1..16 {
        home.file(&format!(".ssh/i{i}"), format!("Include i{}\n", i + 1));
    }
    home.file(".ssh/i16", "Host deep\n");
    assert_eq!(names(&home.plan()), ["deep"]);
}

#[test]
fn nothing_of_an_included_secret_is_shown() {
    let secret = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ";
    let body = format!(
        "-----BEGIN OPENSSH PRIVATE KEY-----\n{secret}\n{secret}=\nPort {secret}\nHost \"{secret}\nProxyJump {secret},,\n-----END OPENSSH PRIVATE KEY-----\n"
    );
    let home = Home::new("Host a\nInclude fake_key\n");
    home.file(".ssh/fake_key", &body);
    let parsed = home.read().unwrap();
    assert!(!format!("{parsed:?}").contains(secret));
    let p = home.plan();
    assert!(!format!("{p:?}").contains(secret), "{p:?}");
    assert_eq!(&*p.bad_lines[0].file, "~/.ssh/fake_key");
    assert_eq!(p.bad_lines[0].lines, [1, 2, 3, 5, 6, 7]);

    home.file(".ssh/fake_key", format!("Include ${{{secret}}}\n"));
    let e = home.read().unwrap_err();
    assert!(!format!("{e:?} {e}").contains(secret));
}
