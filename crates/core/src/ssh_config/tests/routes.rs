use super::*;

fn jump(name: &str) -> Reason {
    Reason::Jump { name: name.into() }
}

/// `name` and the name of its jump host.
fn links(p: &Plan) -> Vec<(String, Option<String>)> {
    let name = |j: &Jump| match j {
        Jump::Planned(i) => p.hosts[*i].name.clone(),
        Jump::Existing(id) => id.clone(),
    };
    p.hosts
        .iter()
        .map(|h| (h.name.clone(), h.jump.as_ref().map(name)))
        .collect()
}

fn link(name: &str, jump: Option<&str>) -> (String, Option<String>) {
    (name.into(), jump.map(str::to_owned))
}

#[test]
fn whichever_of_proxy_command_and_jump_comes_first_wins() {
    let p = plan_of(
        "Host a\n ProxyJump j\n ProxyCommand x\nHost b\n ProxyCommand x\n ProxyJump j\nHost c\n ProxyCommand none\n ProxyJump j\nHost d\n ProxyJump none\nHost c d\n ProxyJump k\n",
    );
    assert_eq!(host(&p, "a").via, ["j"]);
    assert_eq!(reason(&p, "b"), Reason::ProxyCommand);
    assert_eq!(host(&p, "c").jump, None);
    assert_eq!(address(&p, "c"), "me@c:22");
    assert_eq!(address(&p, "d"), "me@d:22");
    assert_eq!(host(&p, "d").jump, None);
}

#[test]
fn a_proxy_command_is_never_a_direct_connection() {
    for value in [
        "x %h",
        "none # x",
        "\"none\"",
        "ssh -W %h:%p j",
        "\"open",
        "=x",
    ] {
        let p = plan_of(&format!(
            "Host a\n ProxyCommand {value}\nHost b\n ProxyJump a\nHost c\n ProxyJump d,a\nHost d\n"
        ));
        assert!(host(&p, "a").refusal.is_some(), "{value}");
        assert_eq!(reason(&p, "b"), jump("a"), "{value}");
        assert_eq!(reason(&p, "c"), jump("a"), "{value}");
    }
    for line in [
        "ProxyCommand",
        "ProxyJump",
        "ProxyJump a,,b",
        "ProxyJump \"x",
    ] {
        let p = plan_of(&format!("Host z\n {line}\n"));
        assert!(host(&p, "z").refusal.is_some(), "{line}");
    }
    // OpenSSH versions disagree here.
    let p = plan_of("Host a\n ProxyJump none\nHost *\n ProxyCommand x\n");
    assert_eq!(reason(&p, "a"), Reason::ProxyCommand);
}

#[test]
fn a_hop_that_is_an_alias_is_that_host() {
    let p = plan_of(
        "Host db\n ProxyJump bastion\nHost bastion\n HostName b.x\n User ops\n LocalForward 1 h:2\nHost e\n ProxyJump ops@bastion:22\n",
    );
    assert_eq!(
        links(&p),
        [
            link("db", Some("bastion")),
            link("bastion", None),
            link("e", Some("bastion"))
        ]
    );
    assert_eq!(host(&p, "bastion").tunnels.len(), 1);
    assert_eq!(p.default_selection(), BTreeSet::from([0, 1, 2]));
}

#[test]
fn an_inline_hop_is_a_helper_with_the_settings_of_its_name() {
    let p = plan_of(
        "Host a\n User u\n ProxyJump ops@gw.x:2222\nHost b\n User u\n ProxyJump ssh://ops@gw.x:2222/\nHost *.x\n IdentityFile ~/k\n LocalForward 1 h:2\n ForwardAgent yes\n",
    );
    assert_eq!(names(&p), ["gw.x", "a", "b"]);
    assert_eq!(address(&p, "gw.x"), "ops@gw.x:2222");
    let gw = &p.hosts[0];
    assert!(gw.helper && gw.tunnels.is_empty());
    assert_eq!(gw.auth, PlannedAuth::Key { path: "~/k".into() });
    assert_eq!(ignored(gw), ["ForwardAgent"]);
    assert_eq!(host(&p, "b").jump, Some(Jump::Planned(0)));
    assert_eq!(p.default_selection(), BTreeSet::from([1, 2]));
}

#[test]
fn a_helper_takes_a_longer_name_when_its_own_has_other_settings() {
    let p = plan_of(
        "Host gw\n User ops\nHost a\n ProxyJump root@gw\nHost b\n ProxyJump root@gw:22\nHost c\n ProxyJump [::1]:5\nHost d\n ProxyJump x@[::1]\n",
    );
    assert_eq!(
        names(&p),
        ["gw", "root@gw:22", "a", "b", "::1", "c", "x@[::1]:22", "d"]
    );
    assert_eq!(address(&p, "::1"), "me@::1:5");
}

#[test]
fn a_chain_goes_through_every_hop() {
    let p = plan_of(
        "Host t\n ProxyJump a,b,c\nHost a\n ProxyJump z\nHost b\nHost c\n ProxyJump b\nHost u\n ProxyJump z,a\n",
    );
    assert_eq!(host(&p, "t").via, ["z", "a", "b via a", "c via b via a"]);
    // The routes of the hosts of the file are theirs.
    assert_eq!(host(&p, "b").via, Vec::<String>::new());
    assert_eq!(host(&p, "c").via, ["b"]);
    // `a` is reached through `z` already: no copy.
    assert_eq!(host(&p, "u").via, ["z", "a"]);
    assert_eq!(
        names(&p),
        ["z", "b via a", "c via b via a", "t", "a", "b", "c", "u"]
    );
}

#[test]
fn loops_are_refused() {
    let p = plan_of(
        "Host a\n ProxyJump b\nHost b\n ProxyJump c\nHost c\n ProxyJump a\nHost d\n ProxyJump a\nHost e\n ProxyJump e\nHost f\n",
    );
    for name in ["a", "b", "c", "d", "e"] {
        assert_eq!(reason(&p, name), Reason::Loop, "{name}");
    }
    assert_eq!(address(&p, "f"), "me@f:22");
    // `ssh` goes through itself too: "jumphost loop".
    let p = plan_of("Host bastion a\nHost *\n ProxyJump bastion\n");
    assert_eq!(reason(&p, "bastion"), Reason::Loop);
    assert_eq!(reason(&p, "a"), Reason::Loop);
}

#[test]
fn a_route_holds_four_jump_hosts() {
    let mut config: String = (1..=5)
        .map(|i| format!("Host h{i}\n ProxyJump h{}\n", i - 1))
        .collect();
    config.push_str("Host h0\nHost inline\n ProxyJump 1.x,2.x,3.x,4.x,5.x\n");
    let p = plan_of(&config);
    assert_eq!(host(&p, "h4").via.len(), 4);
    assert_eq!(reason(&p, "h5"), Reason::TooManyJumps);
    assert_eq!(reason(&p, "inline"), Reason::TooManyJumps);
    // A chain far beyond the limit does not exhaust the stack, and is refused.
    let config: String = (0..1500)
        .map(|i| format!("Host n{i}\n ProxyJump n{}\n", i + 1))
        .collect();
    let p = plan_of(&config);
    assert_eq!(reason(&p, "n0"), Reason::TooManyJumps);
}

#[test]
fn a_hop_must_be_certain() {
    for value in ["%h.x", "${GW}", "none # x", "\"gw\"", "u%h@gw", "a b"] {
        let p = plan_of(&format!("Host z\n ProxyJump {value}\n"));
        assert_eq!(reason(&p, "z"), unsupported("ProxyJump"), "{value}");
    }
    assert_eq!(
        reason(&plan_of("Host z\n ProxyJump g_w\n"), "z"),
        jump("g_w")
    );
    assert_eq!(
        host(&plan_of("Host z\n ProxyJump gw # x\n"), "z").via,
        ["gw"]
    );
}

#[test]
fn what_a_host_needs_follows_the_selection() {
    let p = plan_of("Host a\n ProxyJump x.y,b\nHost b\nHost c\n ProxyJump b\n");
    // x.y, "b via x.y", a, b, c
    assert_eq!(names(&p), ["x.y", "b via x.y", "a", "b", "c"]);
    let a = BTreeSet::from([2]);
    assert_eq!(p.required(&a), BTreeSet::from([0, 1]));
    assert_eq!(p.closure(&a), BTreeSet::from([0, 1, 2]));
    assert_eq!(p.needed_by(0, &a), Some(2));
    assert_eq!(p.needed_by(3, &a), None);
    assert_eq!(p.needed_by(3, &BTreeSet::from([2, 4])), Some(4));
    assert_eq!(p.closure(&BTreeSet::from([99])), BTreeSet::new());
}
