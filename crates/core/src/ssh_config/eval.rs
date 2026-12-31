//! What a host name gets from the config: the walk `ssh <name>` does, first value wins.

use std::collections::HashSet;

use super::keyword::Kind;
use super::machine::{FileKind, Machine};
use super::plan::{PlannedAuth, PlannedTunnel};
use super::read::{At, Op, Parsed};
use super::syntax::{Block, Criterion, Forward, Hop, JumpValue, Setting};
use super::{Field, Note, NoteKind, Reason, Refusal, lex};
use crate::config::validate::{self, MAX_TUNNELS};

/// Kept per host; a config with more is not written by hand.
const MAX_NOTES: usize = 100;
const MAX_KEYS: usize = 100;
const MAX_FORWARDS: usize = 256;

/// Whether a block applies. Ordered: a nested block is never more certain than its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Applies {
    No,
    Maybe,
    Yes,
}

pub(super) enum Route {
    Direct {
        /// Said by `ProxyJump none`. OpenSSH before 10 still uses a later `ProxyCommand` then,
        /// newer ones do not.
        by_jump: bool,
    },
    Hops(Vec<Hop>),
}

/// The raw values a walk obtained.
#[derive(Default)]
pub(super) struct Obtained {
    pub(super) hostname: Option<String>,
    pub(super) user: Option<String>,
    pub(super) port: Option<u16>,
    pub(super) route: Option<Route>,
    pub(super) keys: Vec<(String, At)>,
    pub(super) forwards: Vec<(Forward, At)>,
    pubkey: Option<bool>,
    gateway_ports: Option<bool>,
    clear_forwards: Option<bool>,
    canonicalize: Option<bool>,
    max_dots: Option<usize>,
    domains: bool,
    cnames: Option<bool>,
    noted: HashSet<&'static str>,
    notes: Vec<Note>,
    pub(super) refusal: Option<Refusal>,
    /// A block that may apply names the host itself.
    pub(super) named: bool,
    /// `HostName` was given and does not contain the name.
    fixed_address: bool,
    pub(super) address: String,
}

/// The settings of a host, as they will be saved but not escaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Settings {
    pub(super) hostname: String,
    pub(super) user: String,
    pub(super) port: u16,
    pub(super) auth: PlannedAuth,
    pub(super) tunnels: Vec<PlannedTunnel>,
    /// Empty: a direct connection.
    pub(super) hops: Vec<Hop>,
}

pub(super) struct Resolved {
    pub(super) settings: Result<Settings, Refusal>,
    pub(super) notes: Vec<Note>,
    pub(super) named: bool,
    /// The address does not come from the name, so two names can share one host.
    pub(super) fixed_address: bool,
}

/// The values `ssh -l user -p port` sets before the config is read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(super) struct Given {
    pub(super) user: Option<String>,
    pub(super) port: Option<u16>,
}

struct Walk<'a> {
    parsed: &'a Parsed,
    /// As typed: what `originalhost` and `%h` stand for.
    alias: &'a str,
    second: bool,
    got: Obtained,
}

/// `%h` and `%%` in a `HostName`.
fn expand_hostname(value: &str, alias: &str) -> Option<String> {
    expand(value, |token| (token == 'h').then(|| alias.to_owned()))
}

/// Replaces `%x`; `%%` is a percent sign. `None` for a token `value` does not know.
fn expand(text: &str, value: impl Fn(char) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => match chars.next()? {
                '%' => out.push('%'),
                token => out.push_str(&value(token)?),
            },
            c => out.push(c),
        }
    }
    Some(out)
}

impl Walk<'_> {
    fn refuse(&mut self, reason: Reason, at: Option<At>) {
        if self.got.refusal.is_none() {
            self.got.refusal = Some(Refusal {
                reason,
                place: at.map(|a| self.parsed.place(a)),
            });
        }
    }

    fn unsupported(&mut self, keyword: &'static str, at: At) {
        self.refuse(Reason::Unsupported { keyword }, Some(at));
    }

    fn note(&mut self, kind: NoteKind, at: At) {
        if self.got.notes.len() < MAX_NOTES {
            let place = Some(self.parsed.place(at));
            self.got.notes.push(Note { kind, place });
        }
    }

    /// One note for a keyword, for its first value.
    fn ignored(&mut self, keyword: &'static str, off: bool, at: At) {
        if self.got.noted.insert(keyword) && !off {
            self.note(NoteKind::Ignored { keyword }, at);
        }
    }

    fn criterion(&self, c: &Criterion, subject: &str) -> Applies {
        let sure = |yes: bool| if yes { Applies::Yes } else { Applies::No };
        match c {
            Criterion::All => Applies::Yes,
            Criterion::Canonical | Criterion::Final => sure(self.second),
            Criterion::Host(list) => {
                let host = match &self.got.hostname {
                    Some(h) => expand_hostname(h, self.alias),
                    None => Some(subject.to_owned()),
                };
                host.map_or(Applies::Maybe, |h| sure(lex::matches_list(&h, list)))
            }
            Criterion::OriginalHost(list) => sure(lex::matches_list(self.alias, list)),
            Criterion::Unknown => Applies::Maybe,
        }
    }

    fn block(&mut self, block: &Block, subject: &str) -> Applies {
        match block {
            Block::Broken => Applies::Maybe,
            Block::Host(patterns) => {
                let mut found = Applies::No;
                let mut named = false;
                for p in patterns {
                    if !lex::matches(subject, &p.text) {
                        continue;
                    }
                    if p.negated {
                        return Applies::No;
                    }
                    found = Applies::Yes;
                    named |= p.text == self.alias;
                }
                self.got.named |= named;
                found
            }
            Block::Match(criteria) => {
                let mut out = Applies::Yes;
                let mut fixed = true;
                for (c, negated) in criteria {
                    let applies = match (self.criterion(c, subject), negated) {
                        (Applies::Yes, true) => Applies::No,
                        (Applies::No, true) => Applies::Yes,
                        (a, _) => a,
                    };
                    fixed &= matches!(c, Criterion::All | Criterion::Canonical | Criterion::Final);
                    out = out.min(applies);
                }
                // A block with criteria is ruled out or left open, never applied.
                if fixed { out } else { out.min(Applies::Maybe) }
            }
        }
    }

    /// `subject`: what the patterns of `Host` are compared with.
    fn run(&mut self, subject: &str) {
        let parsed = self.parsed;
        let mut outer = Applies::Yes;
        let mut active = Applies::Yes;
        let mut stack = Vec::new();
        let mut i = 0;
        while let Some(op) = parsed.ops.get(i) {
            i += 1;
            match op {
                Op::Block { block, end, .. } => {
                    active = self.block(block, subject).min(outer);
                    if active == Applies::No {
                        i = *end;
                    }
                }
                Op::Enter => {
                    stack.push((outer, active));
                    outer = active;
                }
                Op::Leave => {
                    if let Some(state) = stack.pop() {
                        (outer, active) = state;
                    }
                }
                Op::Set(setting, at) if active == Applies::Yes => self.set(setting, *at),
                Op::Set(setting, at) => self.may_set(setting, *at),
            }
        }
    }

    fn set(&mut self, setting: &Setting, at: At) {
        match setting {
            Setting::HostName(v) => {
                self.got.hostname.get_or_insert_with(|| v.clone());
            }
            Setting::User(v) => {
                if self.got.user.is_none() {
                    self.got.user = Some(v.clone());
                    // ssh expands these, with a set of tokens that depends on its version.
                    match expand(v, |_| None) {
                        Some(user) if !v.contains("${") => self.got.user = Some(user),
                        _ => self.unsupported("User", at),
                    }
                }
            }
            Setting::Port(v) => {
                if self.got.port.is_none() {
                    match v {
                        Some(p) => self.got.port = Some(*p),
                        None => self.refuse(Reason::Invalid { field: Field::Port }, Some(at)),
                    }
                }
            }
            Setting::ProxyJump(v) if self.got.route.is_none() => match v {
                JumpValue::None => self.got.route = Some(Route::Direct { by_jump: true }),
                JumpValue::Hops(hops) => self.got.route = Some(Route::Hops(hops.clone())),
                JumpValue::Unusable => self.unsupported("ProxyJump", at),
            },
            Setting::ProxyJump(_) => {}
            Setting::ProxyCommand { none } => match (&self.got.route, none) {
                (None, true) | (Some(Route::Direct { by_jump: true }), true) => {
                    self.got.route = Some(Route::Direct { by_jump: false });
                }
                (None, false) | (Some(Route::Direct { by_jump: true }), false) => {
                    self.refuse(Reason::ProxyCommand, Some(at));
                }
                _ => {}
            },
            Setting::IdentityFile(v) => {
                if self.got.keys.len() < MAX_KEYS && !self.got.keys.iter().any(|(k, _)| k == v) {
                    self.got.keys.push((v.clone(), at));
                }
            }
            Setting::LocalForward(v) => {
                if self.got.forwards.len() >= MAX_FORWARDS {
                    return;
                }
                let known = match v {
                    Forward::Local { .. } => self.got.forwards.iter().any(|(f, _)| f == v),
                    Forward::Other => self.got.forwards.iter().any(|(_, a)| *a == at),
                };
                if !known {
                    self.got.forwards.push((v.clone(), at));
                }
            }
            Setting::Pubkey(v) => {
                self.got.pubkey.get_or_insert(*v);
            }
            Setting::GatewayPorts(v) => {
                self.got.gateway_ports.get_or_insert(*v);
            }
            Setting::ClearForwards(v) => {
                self.got.clear_forwards.get_or_insert(*v);
            }
            Setting::Canonicalize(v) => {
                self.got.canonicalize.get_or_insert(*v);
            }
            Setting::CanonicalMaxDots(v) => {
                self.got.max_dots.get_or_insert(*v);
            }
            Setting::CanonicalDomains => self.got.domains = true,
            Setting::PermittedCnames(v) => {
                if *self.got.cnames.get_or_insert(*v) {
                    self.unsupported("CanonicalizePermittedCNAMEs", at);
                }
            }
            Setting::Noted { keyword, off } => self.ignored(keyword, *off, at),
            Setting::Broken { keyword, kind } => {
                if self.open(*kind) {
                    self.unsupported(keyword, at);
                }
            }
        }
    }

    /// Whether a value for a keyword that decides the address or route would still count.
    fn open(&self, kind: Kind) -> bool {
        match kind {
            Kind::HostName => self.got.hostname.is_none(),
            Kind::User => self.got.user.is_none(),
            Kind::Port => self.got.port.is_none(),
            Kind::ProxyJump => self.got.route.is_none(),
            Kind::ProxyCommand => {
                matches!(self.got.route, None | Some(Route::Direct { by_jump: true }))
            }
            Kind::CanonicalizeHostname => self.got.canonicalize.is_none(),
            Kind::CanonicalizePermittedCnames => self.got.cnames.is_none(),
            _ => true,
        }
    }

    /// A setting of a block that may apply: refused when it decides where the host connects,
    /// otherwise not applied and noted.
    fn may_set(&mut self, setting: &Setting, at: At) {
        let kind = match setting {
            Setting::HostName(_) => Kind::HostName,
            Setting::Port(_) => Kind::Port,
            Setting::ProxyJump(_) => Kind::ProxyJump,
            Setting::ProxyCommand { .. } => Kind::ProxyCommand,
            Setting::Canonicalize(true) => Kind::CanonicalizeHostname,
            Setting::CanonicalMaxDots(_) => Kind::CanonicalizeMaxDots,
            Setting::CanonicalDomains => Kind::CanonicalDomains,
            Setting::PermittedCnames(true) => Kind::CanonicalizePermittedCnames,
            Setting::Broken { kind, .. } => *kind,
            Setting::User(_) => {
                if self.got.user.is_none() {
                    self.note(NoteKind::Ignored { keyword: "User" }, at);
                }
                return;
            }
            Setting::IdentityFile(_) => {
                let keyword = "IdentityFile";
                return self.note(NoteKind::Ignored { keyword }, at);
            }
            Setting::LocalForward(_) => return self.note(NoteKind::Tunnel, at),
            Setting::Pubkey(false) => {
                let keyword = "PubkeyAuthentication";
                return self.note(NoteKind::Ignored { keyword }, at);
            }
            Setting::Noted { keyword, off } => {
                if !off {
                    self.note(NoteKind::Ignored { keyword }, at);
                }
                return;
            }
            // Without these Carapace opens no more than ssh does.
            Setting::GatewayPorts(_)
            | Setting::ClearForwards(_)
            | Setting::Pubkey(true)
            | Setting::Canonicalize(false)
            | Setting::PermittedCnames(false) => return,
        };
        if self.open(kind) {
            self.refuse(Reason::Match, Some(at));
        }
    }

    /// The address so far, lower case as `ssh` uses it.
    fn hostname(&self) -> Option<String> {
        match &self.got.hostname {
            Some(h) => expand_hostname(h, self.alias).map(|h| h.to_ascii_lowercase()),
            None => Some(self.alias.to_ascii_lowercase()),
        }
    }

    /// Whether the resolver may turn the name into another one, which no file can tell.
    fn may_be_canonicalized(&self, hostname: &str) -> bool {
        let dots = hostname.matches('.').count();
        self.got.canonicalize == Some(true)
            && hostname.parse::<std::net::IpAddr>().is_err()
            && (dots == 0 || (self.got.domains && dots <= self.got.max_dots.unwrap_or(1)))
    }
}

/// Walks the config for `alias`, twice when `ssh` does.
pub(super) fn obtain(parsed: &Parsed, alias: &str, given: &Given) -> Obtained {
    let mut walk = Walk {
        parsed,
        alias,
        second: false,
        got: Obtained {
            user: given.user.clone(),
            port: given.port,
            ..Obtained::default()
        },
    };
    walk.run(alias);
    let address = walk.hostname();
    walk.got.fixed_address = walk
        .got
        .hostname
        .as_deref()
        .is_some_and(|h| !h.contains("%h"));
    let Some(address) = address else {
        let keyword = "HostName";
        walk.refuse(Reason::Unsupported { keyword }, None);
        return walk.got;
    };
    if walk.may_be_canonicalized(&address) {
        let keyword = "CanonicalizeHostname";
        walk.refuse(Reason::Unsupported { keyword }, None);
    }
    // From here on a HostName no longer counts, as for ssh.
    walk.got.hostname = Some(address.replace('%', "%%"));
    if parsed.second_pass || walk.got.canonicalize == Some(true) {
        walk.second = true;
        walk.run(&address);
    }
    walk.got.address = address;
    walk.got
}

/// The settings of `alias`, or why it cannot be imported.
pub(super) fn resolve(
    parsed: &Parsed,
    alias: &str,
    given: &Given,
    machine: &Machine<'_>,
) -> Resolved {
    let mut got = obtain(parsed, alias, given);
    let mut notes = std::mem::take(&mut got.notes);
    Resolved {
        named: got.named,
        fixed_address: got.fixed_address,
        settings: settings(got, parsed, alias, machine, &mut notes),
        notes,
    }
}

fn settings(
    got: Obtained,
    parsed: &Parsed,
    alias: &str,
    machine: &Machine<'_>,
    notes: &mut Vec<Note>,
) -> Result<Settings, Refusal> {
    if let Some(refusal) = got.refusal {
        return Err(refusal);
    }
    let check = |ok: bool, field: Field| {
        let reason = Reason::Invalid { field };
        ok.then_some(()).ok_or(Refusal {
            reason,
            place: None,
        })
    };
    let hostname = got.address;
    check(validate::hostname(&hostname).is_ok(), Field::HostName)?;
    let user = match got.user {
        Some(user) => user,
        None => {
            let user = machine.user.clone();
            notes.push(Note {
                kind: NoteKind::LocalUser { user: user.clone() },
                place: None,
            });
            user
        }
    };
    check(validate::username(&user).is_ok(), Field::User)?;
    let port = got.port.unwrap_or(22);
    let tokens = |token: char| {
        Some(match token {
            'd' => machine.home.to_str()?.to_owned(),
            'h' => hostname.clone(),
            'n' => alias.to_owned(),
            'p' => port.to_string(),
            'r' => user.clone(),
            'u' => machine.user.clone(),
            _ => return None,
        })
    };
    let auth = if got.pubkey == Some(false) {
        PlannedAuth::Password
    } else {
        key(&got.keys, tokens, parsed, machine, notes)
    };
    let mut tunnels: Vec<PlannedTunnel> = Vec::new();
    let forwards = match got.clear_forwards {
        Some(true) => Vec::new(),
        _ => got.forwards,
    };
    for (forward, at) in forwards {
        match forward {
            Forward::Local {
                port,
                default_bind,
                host,
                remote_port,
            } if !(default_bind && got.gateway_ports == Some(true))
                && validate::hostname(&host).is_ok()
                && tunnels.len() < MAX_TUNNELS
                && tunnels.iter().all(|t| t.local_port != port) =>
            {
                tunnels.push(PlannedTunnel {
                    local_port: port,
                    remote_host: host,
                    remote_port,
                });
            }
            _ if notes.len() < MAX_NOTES => notes.push(Note {
                kind: NoteKind::Tunnel,
                place: Some(parsed.place(at)),
            }),
            _ => {}
        }
    }
    Ok(Settings {
        hostname,
        user,
        port,
        auth,
        tunnels,
        hops: match got.route {
            Some(Route::Hops(hops)) => hops,
            _ => Vec::new(),
        },
    })
}

/// The first `IdentityFile` that exists, else the first that could.
fn key(
    keys: &[(String, At)],
    tokens: impl Fn(char) -> Option<String>,
    parsed: &Parsed,
    machine: &Machine<'_>,
    notes: &mut Vec<Note>,
) -> PlannedAuth {
    let mut usable = Vec::new();
    let mut none = false;
    for (raw, at) in keys {
        if raw.eq_ignore_ascii_case("none") {
            none = true;
            continue;
        }
        match key_path(raw, &tokens) {
            Some(path) => usable.push(path),
            None => notes.push(Note {
                kind: NoteKind::KeyPath,
                place: Some(parsed.place(*at)),
            }),
        }
    }
    if usable.is_empty() {
        return if none {
            PlannedAuth::Agent
        } else {
            PlannedAuth::NoKey
        };
    }
    let found = usable
        .iter()
        .position(|p| machine.files.kind(&machine.locate(p)) == FileKind::File);
    if usable.len() > 1 {
        notes.push(Note {
            kind: NoteKind::ExtraKeys {
                count: usable.len() - 1,
            },
            place: None,
        });
    }
    PlannedAuth::Key {
        path: usable.swap_remove(found.unwrap_or(0)),
    }
}

/// An `IdentityFile` as a key path of a host: absolute, or under `~/`.
fn key_path(raw: &str, tokens: impl Fn(char) -> Option<String>) -> Option<String> {
    if raw.contains("${") {
        return None;
    }
    let raw = match raw
        .strip_prefix("~\\")
        .or_else(|| raw.strip_prefix("%d/"))
        .or_else(|| raw.strip_prefix("%d\\"))
    {
        Some(rest) => format!("~/{rest}"),
        None => raw.to_owned(),
    };
    let path = expand(&raw, tokens)?;
    validate::key_path(&path).is_ok().then_some(path)
}
