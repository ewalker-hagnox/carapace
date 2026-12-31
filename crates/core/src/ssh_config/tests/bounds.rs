//! What a hostile or absurd config costs.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::*;

/// The time is only there to catch work without a limit, on a slow machine too.
const SOON: Duration = Duration::from_secs(60);

fn planned(home: &Home, cancel: &Cancel) -> Result<Plan, ReadError> {
    let machine = home.machine();
    let parsed = read(&Source::Default, &machine, cancel)?;
    plan(
        &parsed,
        &ConfigFile::default(),
        Target::default(),
        &machine,
        cancel,
    )
}

#[test]
fn a_hostname_is_cut_as_soon_as_it_is_too_long() {
    let alias = "a".repeat(50);
    let invalid = Reason::Invalid {
        field: Field::HostName,
    };
    let p = plan_of(&format!("Host {alias}\n HostName {}\n", "%h".repeat(6)));
    assert_eq!(reason(&p, &alias), invalid);
    let p = plan_of(&format!("Host b\n HostName {}\n", "%h".repeat(253)));
    assert_eq!(address(&p, "b").len(), "me@:22".len() + 253);

    let start = Instant::now();
    let text = format!(
        "Host *\n HostName {}\n{}{}",
        "%h".repeat(30_000),
        format!("Match host {}\n Port 1\n", "*a".repeat(250)).repeat(500),
        (0..500)
            .map(|i| format!("Host {alias}{i}\n"))
            .collect::<String>(),
    );
    let p = plan_of(&text);
    assert!(
        p.hosts
            .iter()
            .all(|h| h.refusal.as_ref().unwrap().reason == invalid)
    );
    assert!(start.elapsed() < SOON);
}

#[test]
fn a_pattern_too_long_may_match_anything() {
    let long = "*".repeat(513);
    for line in [format!("Host {long}"), format!("Match host b,{long}")] {
        let p = plan_of(&format!("{line}\n Port 1\nHost a\n"));
        assert_eq!(reason(&p, "a"), Reason::Match);
        assert_eq!(p.bad_lines[0].lines, [1]);
    }
}

#[test]
fn a_plan_ends_in_a_named_limit() {
    let start = Instant::now();
    let patterns = format!("Host {}\n", format!("{}b ", "*a".repeat(200)).repeat(100)).repeat(20);
    let aliases: String = (0..2000)
        .map(|i| format!("Host {}{i}\n", "a".repeat(90)))
        .collect();
    let home = Home::new(&format!("{patterns}{aliases}"));
    let failed = planned(&home, &Cancel::default()).unwrap_err();
    assert_eq!(failed, ReadError::TooLarge(Limit::Steps));

    // Reading has its own: each unknown word is compared with this list.
    let list = ",".repeat(60_000);
    let words = "a\n".repeat(100_000);
    let home = Home::new(&format!("IgnoreUnknown {list}x\nHost a\n{words}"));
    let failed = planned(&home, &Cancel::default()).unwrap_err();
    assert_eq!(failed, ReadError::TooLarge(Limit::Steps));
    assert!(start.elapsed() < SOON);
}

/// The real disk, counting what is asked of it.
#[derive(Default)]
struct Counted {
    kinds: Cell<usize>,
    names: Cell<usize>,
    /// Set when this many calls were made.
    cancel: Option<(usize, Cancel)>,
}

impl Counted {
    fn count(&self, counter: &Cell<usize>) {
        counter.set(counter.get() + 1);
        if let Some((after, cancel)) = &self.cancel
            && self.kinds.get() + self.names.get() >= *after
        {
            cancel.cancel();
        }
    }
}

impl Files for Counted {
    fn kind(&self, path: &Path) -> FileKind {
        self.count(&self.kinds);
        // Directories without end.
        match path.components().any(|c| c.as_os_str() == "deep") {
            true => FileKind::Dir,
            false => Disk.kind(path),
        }
    }

    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
        Disk.read(path, max)
    }

    fn list(&self, dir: &Path, entry: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()> {
        if !dir.components().any(|c| c.as_os_str() == "deep") {
            return Disk.list(dir, entry);
        }
        for i in 0..1_000_000 {
            self.count(&self.names);
            entry(format!("d{i}"))?;
        }
        Ok(())
    }
}

#[test]
fn include_patterns_share_one_count() {
    for config in [
        "Include deep/*\nHost a\n".to_owned(),
        // Names that match nothing count too.
        "Include deep/x/*.conf\nHost a\n".to_owned(),
        "Include deep/*/*/*\nHost a\n".to_owned(),
        format!("{}Host a\n", "Include gone\n".repeat(10_001)),
    ] {
        let home = Home::new(&config);
        let files = Counted::default();
        let machine = Machine {
            files: &files,
            ..home.machine()
        };
        let failed = read(&Source::Default, &machine, &Cancel::default()).unwrap_err();
        assert_eq!(failed, ReadError::TooLarge(Limit::Entries));
        assert!(files.kinds.get() + files.names.get() <= 10_002);
    }
}

#[test]
fn a_key_file_is_looked_for_once() {
    let home = Home::new(
        &(0..50)
            .map(|i| format!("Host h{i}\n IdentityFile ~/.ssh/one\n"))
            .collect::<String>(),
    );
    let parsed = home.read().unwrap();
    let files = Counted::default();
    let machine = Machine {
        files: &files,
        ..home.machine()
    };
    let (config, target) = (ConfigFile::default(), Target::default());
    plan(&parsed, &config, target, &machine, &Cancel::default()).unwrap();
    // The three default keys, and that one.
    assert_eq!(files.kinds.get(), 4);
}

#[test]
fn the_work_stops_when_asked() {
    let home = Home::new("Include deep/*\nHost a\n");
    let cancel = Cancel::default();
    let files = Counted {
        cancel: Some((5, cancel.clone())),
        ..Counted::default()
    };
    let machine = Machine {
        files: &files,
        ..home.machine()
    };
    let failed = read(&Source::Default, &machine, &cancel).unwrap_err();
    assert_eq!(failed, ReadError::Cancelled);
    assert!(files.names.get() <= 6);

    let home = Home::new("Host a\n");
    let parsed = home.read().unwrap();
    let (config, target) = (ConfigFile::default(), Target::default());
    let failed = plan(&parsed, &config, target, &home.machine(), &cancel).unwrap_err();
    assert_eq!(failed, ReadError::Cancelled);
}

/// The names of Windows devices; elsewhere they are ordinary files.
#[test]
fn a_device_is_never_opened() {
    for name in ["COM1", "nul", "aux.conf", "CON", "lpt9"] {
        let home = Home::new(&format!("Host a\nInclude {name}\n"));
        let path = home.path().join(".ssh").join(name);
        if cfg!(windows) {
            let place = Place {
                file: "~/.ssh/config".into(),
                line: 2,
            };
            assert_eq!(
                home.read().unwrap_err(),
                ReadError::Include(place),
                "{name}"
            );
            assert_eq!(Disk.kind(&path), FileKind::Other);
            assert!(Disk.read(&path, 10).is_err());
            assert!(Disk.list(&path, &mut |_| Ok(())).is_err());
        } else {
            home.file(&format!(".ssh/{name}"), " Port 9\n");
            assert_eq!(address(&home.plan(), "a"), "me@a:9", "{name}");
        }
    }
}

#[test]
fn a_list_of_jump_hosts_is_not_kept_beyond_what_a_route_holds() {
    use super::super::syntax::{JumpValue, Setting, setting};
    let parse = |value: &str| {
        let kind = super::super::keyword::find("ProxyJump").unwrap().1;
        match setting("ProxyJump", kind, value, vec![value.to_owned()]) {
            Some(Setting::ProxyJump(v)) => v,
            _ => panic!("no jump host"),
        }
    };
    assert!(matches!(parse("a,b,c,d"), JumpValue::Hops(h) if h.len() == Reason::MAX_JUMPS));
    let long = "a,".repeat(30_000) + "a";
    assert!(matches!(parse(&long), JumpValue::TooMany));

    let start = Instant::now();
    let aliases: String = (0..1999).map(|i| format!("Host h{i}\n")).collect();
    let p = plan_of(&format!(
        "{aliases}Host own\n ProxyJump a\nHost *\n ProxyJump {long}\n"
    ));
    assert_eq!(reason(&p, "h0"), Reason::TooManyJumps);
    assert_eq!(reason(&p, "h1998"), Reason::TooManyJumps);
    assert!(start.elapsed() < SOON);
}

/// The hosts of one line are compared with each other: that counts too, and stops.
#[test]
fn comparing_the_hosts_of_a_line_has_its_price() {
    let names: Vec<String> = (0..2000).map(|i| format!("h{i}")).collect();
    let forwards: String = (1..=32)
        .map(|i| format!(" LocalForward {i} h:1\n"))
        .collect();
    let notes: String = (0..99)
        .map(|i| format!(" LocalForward 1 h_{i}:1\n"))
        .collect();
    // Same address, another user each: no two are one host.
    let users: String = names
        .iter()
        .map(|n| format!("Host {n}\n User {n}\n"))
        .collect();
    let text = format!(
        "Host {}\n HostName x\n{forwards}{notes}{users}",
        names.join(" ")
    );
    let home = Home::new(&text);
    // The walks alone stay far below the limit.
    let failed = planned(&home, &Cancel::default()).unwrap_err();
    assert_eq!(failed, ReadError::TooLarge(Limit::Steps));
}
