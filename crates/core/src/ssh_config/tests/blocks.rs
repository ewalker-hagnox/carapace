use super::*;

#[test]
fn the_first_value_wins_wherever_the_defaults_are() {
    let p = plan_of("Host *\n User all\nHost a\n User own\n HostName a.x\n Port 2222\n");
    assert_eq!(address(&p, "a"), "all@a.x:2222");
    let p = plan_of("Host a\n User own\nHost *\n User all\n Port 23\nHost a\n Port 24\n");
    assert_eq!(address(&p, "a"), "own@a:23");
    let p = plan_of("User top\nHost a\n User own\n");
    assert_eq!(address(&p, "a"), "top@a:22");
}

#[test]
fn a_negated_pattern_takes_the_host_out_of_the_block() {
    let p = plan_of("Host * !b\n Port 23\nHost a b\nHost !a\n User never\nHost c\n");
    assert_eq!(address(&p, "a"), "me@a:23");
    assert_eq!(address(&p, "b"), "me@b:22");
    assert_eq!(address(&p, "c"), "me@c:23");
}

#[test]
fn only_plain_patterns_are_hosts_once_each() {
    let p = plan_of("Host web-* db-?\nHost a b.x !c\nHost a\n Port 1\nHost d\n");
    assert_eq!(names(&p), ["a", "b.x", "d"]);
    assert_eq!(
        Home::new("Host *\n User x\nHost *.y !z\n")
            .read()
            .unwrap_err(),
        ReadError::NoHosts
    );
    // Named only by a block that never applies to it.
    assert_eq!(names(&plan_of("Host a\nHost b !b\n HostName x\n")), ["a"]);
}

#[test]
fn host_names_are_case_sensitive() {
    let p = plan_of("Host Web\n HostName A.Example\nHost web\n Port 23\n");
    assert_eq!(address(&p, "Web"), "me@a.example:22");
    assert_eq!(address(&p, "web"), "me@web:23");
}

#[test]
fn aliases_of_one_line_share_a_host_when_nothing_tells_them_apart() {
    let p = plan_of("Host a b c\n HostName x.y\nHost c\n Port 23\nHost j\n ProxyJump b\n");
    assert_eq!(names(&p), ["a", "c", "j"]);
    assert_eq!(host(&p, "a").also, ["b"]);
    assert_eq!(host(&p, "j").jump, Some(Jump::Planned(0)));
    // The address follows the name.
    assert_eq!(names(&plan_of("Host a b\n User x\n")), ["a", "b"]);
    assert_eq!(names(&plan_of("Host a b\n HostName %h.x\n")), ["a", "b"]);
    // Two lines are two hosts.
    assert_eq!(
        names(&plan_of("Host a\n HostName x\nHost b\n HostName x\n")),
        ["a", "b"]
    );
}

#[test]
fn a_match_block_is_never_guessed() {
    for criteria in [
        "exec \"true\"",
        "user me",
        "host a",
        "localuser x",
        "tagged t",
    ] {
        for (line, refused) in [
            ("HostName evil", true),
            ("Port 1", true),
            ("ProxyJump j", true),
            ("ProxyCommand x", true),
            ("ProxyJump none", true),
            ("User other", false),
        ] {
            let p = plan_of(&format!("Match {criteria}\n {line}\nHost a\n"));
            let h = host(&p, "a");
            if refused {
                assert_eq!(reason(&p, "a"), Reason::Match, "{criteria}: {line}");
                assert_eq!(h.refusal.as_ref().unwrap().place.as_ref().unwrap().line, 2);
            } else {
                assert_eq!(address(&p, "a"), "me@a:22");
                assert_eq!(ignored(h), ["User"]);
            }
        }
    }
}

#[test]
fn a_match_block_is_ruled_out_or_harmless() {
    let p = plan_of("Match host b exec \"x\"\n HostName evil\nHost a\nHost b\n");
    assert_eq!(address(&p, "a"), "me@a:22");
    assert_eq!(reason(&p, "b"), Reason::Match);
    let p = plan_of("Match originalhost b,c\n Port 1\nMatch !host *\n Port 1\nHost a\n");
    assert_eq!(address(&p, "a"), "me@a:22");
    // Compared with the HostName obtained before it.
    let p = plan_of("Host a\n HostName x.y\nMatch host a\n Port 1\nMatch host *.y\n Port 2\n");
    assert_eq!(
        host(&p, "a")
            .refusal
            .as_ref()
            .unwrap()
            .place
            .as_ref()
            .unwrap()
            .line,
        6
    );
    // What it sets was obtained before it.
    let p = plan_of(
        "Host a\n HostName x\n Port 5\n ProxyJump none\n ProxyCommand none\nMatch user z\n HostName e\n Port 1\n ProxyJump j\n",
    );
    assert_eq!(address(&p, "a"), "me@x:5");
}

#[test]
fn match_all_is_a_default_block() {
    let p = plan_of("Host a\n User own\nMatch all\n User all\n Port 23\nHost b\n");
    assert_eq!(address(&p, "a"), "own@a:23");
    assert_eq!(address(&p, "b"), "all@b:23");
}

#[test]
fn match_final_reads_the_file_again_with_the_address() {
    let config = "Host a\n HostName a.ex.com\nHost *.ex.com\n User late\n ProxyJump j\n";
    let p = plan_of(config);
    assert_eq!(address(&p, "a"), "me@a.ex.com:22");
    assert_eq!(host(&p, "a").jump, None);
    let p = plan_of(&format!("{config}Match final all\n Port 99\n"));
    assert_eq!(address(&p, "a"), "late@a.ex.com:99");
    assert_eq!(host(&p, "a").via, ["j"]);
}

#[test]
fn a_block_that_cannot_be_read_may_apply_to_any_host() {
    for line in [
        "Host \"x",
        "Host",
        "Host \"\"",
        "Match",
        "Match foo x",
        "Match all host a",
        "Match host",
    ] {
        let p = plan_of(&format!("Host a\nHost b\n Port 5\n{line}\n Port 1\n"));
        assert_eq!(reason(&p, "a"), Reason::Match, "{line}");
        assert_eq!(address(&p, "b"), "me@b:5", "{line}");
        assert_eq!(p.bad_lines[0].lines, [4], "{line}");
    }
}

#[test]
fn unknown_lines_are_listed_by_number_only() {
    let p = plan_of("Hots x\nHost a\n Foo bar\n Port 22 23\n");
    assert_eq!(p.bad_lines.len(), 1);
    assert_eq!(&*p.bad_lines[0].file, "~/.ssh/config");
    assert_eq!(p.bad_lines[0].lines, [1, 3, 4]);
    // Which port was meant is not known.
    assert_eq!(reason(&p, "a"), unsupported("Port"));
    let p = plan_of("IgnoreUnknown Foo*,bar\nHost a\n FooBar x\n Bar y\n UseKeychain yes\n");
    assert!(p.bad_lines.is_empty());
}

#[test]
fn host_key_options_are_listed_and_have_no_effect() {
    let p = plan_of(
        "Host a\n StrictHostKeyChecking no\n UserKnownHostsFile /dev/null\nMatch all\n stricthostkeychecking no\n",
    );
    assert_eq!(
        p.never_applied,
        ["StrictHostKeyChecking", "UserKnownHostsFile"]
    );
    assert_eq!(address(&p, "a"), "me@a:22");
}

/// `Match exec` takes a command, not patterns.
#[test]
fn a_long_command_in_a_match_is_not_a_bad_line() {
    let long = "x".repeat(600);
    let p = plan_of(&format!(
        "Match originalhost b exec \"{long}\"\n Port 9\nHost a\nHost b\n"
    ));
    assert!(p.bad_lines.is_empty());
    assert_eq!(address(&p, "a"), "me@a:22");
    assert_eq!(reason(&p, "b"), Reason::Match);
    for criterion in ["host", "originalhost"] {
        let p = plan_of(&format!("Match {criterion} b,{long}\n Port 9\nHost a\n"));
        assert_eq!(p.bad_lines[0].lines, [1], "{criterion}");
        assert_eq!(reason(&p, "a"), Reason::Match);
    }
}

/// `Match final` makes ssh, and the import, go through every line twice.
#[test]
fn a_line_read_twice_is_noted_once() {
    let text = "Match user x\n User other\n IdentityFile ~/k\n LocalForward 1 h:1\n ForwardAgent yes\nHost a\n User u\n ForwardX11 yes\n LocalForward 2 h_:2\n IdentityFile bad\n";
    let once = plan_of(text);
    let twice = plan_of(&format!("{text}Match final all\n Compression yes\n"));
    let notes = &host(&once, "a").notes;
    assert_eq!(notes.len(), 7, "{notes:?}");
    assert_eq!(&host(&twice, "a").notes, notes);
}
