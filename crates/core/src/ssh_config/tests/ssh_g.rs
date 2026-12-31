//! The same configs read by the real `ssh -G`. Skipped when there is no `ssh`.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::super::eval::{Given, Obtained, Route, obtain};
use super::super::syntax::Forward;
use super::super::work::Work;
use super::*;

fn ssh() -> Option<PathBuf> {
    let ssh = match std::env::var_os("SystemRoot") {
        // Not another one of the PATH: Git's does not know Windows paths.
        Some(root) if cfg!(windows) => PathBuf::from(root).join("System32/OpenSSH/ssh.exe"),
        _ => PathBuf::from("ssh"),
    };
    let found = Command::new(&ssh)
        .arg("-V")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        eprintln!("skipped: no ssh");
    }
    found.then_some(ssh)
}

/// The lines of `ssh -G` this import reads too, sorted. Only options that run nothing may be in
/// `config`: `-G` evaluates `Match exec`.
fn by_ssh(ssh: &Path, config: &Path, alias: &str) -> Vec<String> {
    let mut child = Command::new(ssh)
        .args(["-G", "-F"])
        .arg(config)
        .arg("--")
        .arg(alias)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            panic!("ssh -G does not end for {alias}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{alias}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| {
            let word = l.split(' ').next().unwrap_or_default();
            [
                "hostname",
                "user",
                "port",
                "proxyjump",
                "proxycommand",
                "identityfile",
                "localforward",
            ]
            .contains(&word)
        })
        // The keys ssh tries by default.
        .filter(|l| !l.starts_with("identityfile ") || l.contains("test-key"))
        .map(str::to_owned)
        .collect();
    lines.sort();
    lines
}

fn got(parsed: &Parsed, alias: &str) -> Obtained {
    let work = Work::new(&Cancel::default());
    obtain(parsed, alias, &Given::default(), &work)
}

fn by_import(parsed: &Parsed, alias: &str, local_user: Option<&str>) -> Vec<String> {
    let got = got(parsed, alias);
    assert_eq!(got.refusal, None, "{alias}");
    let mut lines = vec![
        format!("hostname {}", got.address),
        format!("port {}", got.port.unwrap_or(22)),
    ];
    let user = got.user.as_deref().or(local_user);
    lines.extend(user.map(|u| format!("user {u}")));
    if let Some(Route::Hops(hops)) = &got.route {
        let hops: Vec<String> = hops
            .iter()
            .map(|h| {
                let user = h.user.as_ref().map(|u| format!("{u}@")).unwrap_or_default();
                let port = h.port.map(|p| format!(":{p}")).unwrap_or_default();
                let host = match h.host.contains(':') {
                    true => format!("[{}]", h.host),
                    false => h.host.clone(),
                };
                format!("{user}{host}{port}")
            })
            .collect();
        lines.push(format!("proxyjump {}", hops.join(",")));
    }
    lines.extend(got.keys.iter().map(|(k, _)| format!("identityfile {k}")));
    for (forward, _) in &got.forwards {
        if let Forward::Local {
            port,
            default_bind,
            host,
            remote_port,
        } = forward
        {
            let bind = match default_bind {
                true => port.to_string(),
                false => format!("[localhost]:{port}"),
            };
            lines.push(format!("localforward {bind} [{host}]:{remote_port}"));
        }
    }
    lines.sort();
    lines
}

fn compare(config: &str, aliases: &[&str]) {
    compare_in(&Home::new(config), aliases);
}

fn compare_in(home: &Home, aliases: &[&str]) {
    let Some(ssh) = ssh() else { return };
    let path = default_path(&home.path());
    let parsed = home.read().unwrap();
    for alias in aliases {
        let theirs = by_ssh(&ssh, &path, alias);
        let got = got(&parsed, alias);
        // Without a User, theirs is the account running the test.
        let local = theirs.iter().find_map(|l| l.strip_prefix("user "));
        let ours = by_import(&parsed, alias, local.filter(|_| got.user.is_none()));
        assert_eq!(ours, theirs, "{alias}");
    }
}

#[test]
fn first_value_defaults_and_negation() {
    compare(
        "User top\nHost a\n User own\n Port 23\n IdentityFile test-key1\nHost *\n Port 24\n HostName all.x\n IdentityFile test-key2\nHost a b\n HostName late\nHost * !b\n IdentityFile test-key3\nHost !a\n IdentityFile test-key4\nHost b !b\n IdentityFile test-key5\n IdentityFile test-key1\n",
        &["a", "b", "c"],
    );
    compare("Host *\n Port 24\nHost a\n Port 23\n", &["a", "b"]);
    compare(
        "Host web-? *.x\n Port 24\nHost x,y\n Port 23\n",
        &["web-1", "web-10", "a.x", "x"],
    );
}

#[test]
fn case_quoting_and_comments() {
    compare(
        "Host Foo\n HostName A.Example\nHOST=\"b c\" 'd' # e\n hostname = \"x.y\" # comment\n Port=\"0022\" #24\nHost d\n\tUser\t=\ta#b\nHost Foo d\n IdentityFile \"C:\\\\x y\\\\test-key\" # x\n IdentityFile C:\\x\\test-key\nHo\"st\" z\n Port 9 \r\n",
        &["Foo", "foo", "d", "e", "#", "z", "D"],
    );
}

#[test]
fn hostnames_are_expanded_and_a_dollar_is_text() {
    compare(
        "Host a B\n HostName %h.x.y\nHost c\n HostName %%h\nHost d\n User u$x\n",
        &["a", "B", "c", "d"],
    );
}

#[test]
fn jump_hosts() {
    compare(
        "Host n\n ProxyJump none\nHost up\n ProxyJump NONE\nHost c\n ProxyCommand none\nHost k\n ProxyJump gw # comment\nHost u\n ProxyJump ssh://ops@gw.x:33\nHost chain\n ProxyJump a,ops@b:23,[::1]:24\nHost *\n ProxyJump last\n",
        &["n", "up", "c", "k", "u", "chain", "other"],
    );
}

#[test]
fn forwards() {
    compare(
        "Host a\n LocalForward 1 h:2\n LocalForward 1 h:2\n LocalForward localhost:3 h:04\n LocalForward \"5\" [fe::1]:6\nHost *\n LocalForward 7 h:8\n",
        &["a", "b"],
    );
}

#[test]
fn matches_all_and_final() {
    compare(
        "Host a\n HostName a.ex.com\nHost *.ex.com\n User late\nMatch all\n Port 23\nMatch final all\n IdentityFile test-key\nMatch !final all\n IdentityFile test-key2\n",
        &["a", "b", "b.ex.com"],
    );
    compare(
        "CanonicalizeHostname yes\nHost a\n HostName a.b.ex.com\nHost *.ex.com\n User late\nMatch canonical all\n Port 5\n",
        &["a"],
    );
}

#[test]
fn includes_in_a_host_block() {
    let home = Home::new("");
    let include = home.path().join("inc");
    let include = include.to_str().unwrap().replace('\\', "/");
    home.file(
        ".ssh/config",
        format!("Host a\n Include {include}/*\n HostName after\nHost b\n User b\nMatch all\n Include \"{include}/2\" # x\n User last\n"),
    );
    home.file("inc/1", " User inner\nHost a b\n Port 7\nHost zz\n");
    home.file("inc/2", "Host *\n IdentityFile test-key\nHost c\n");
    // The ssh of Windows refuses an included file other accounts can write.
    #[cfg(windows)]
    for file in ["inc/1", "inc/2"] {
        crate::fsutil::make_owner_only(&home.path().join(file)).unwrap();
    }
    compare_in(&home, &["a", "b", "c", "zz"]);
}
