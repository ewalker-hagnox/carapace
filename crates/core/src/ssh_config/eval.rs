//! What a host name gets from the config: the walk `ssh <name>` does, first value wins.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::keyword::Kind;
use super::machine::{FileKind, Machine};
use super::plan::{PlannedAuth, PlannedTunnel};
use super::read::{At, Op, Parsed, SystemFile, SystemState};
use super::syntax::{Block, Criterion, Forward, Hop, JumpValue, Setting};
use super::work::Work;
use super::{Field, Note, NoteKind, Reason, Refusal, apply, is_hidden, lex};
use crate::config::validate::{self, MAX_HOSTNAME_CHARS, MAX_TUNNELS};
use crate::vars;

/// Kept per host; a config with more is not written by hand.
const MAX_NOTES: usize = 100;
const MAX_KEYS: usize = 100;
const MAX_FORWARDS: usize = 256;
const MAX_KEY_PATH_BYTES: usize = 4096;
/// A look at a file, in steps, for each part of its path: about 0.1 ms on Windows.
const FILE_CHECK_STEPS: usize = 25_000;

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
    /// A block that may apply turns canonicalization off.
    maybe_not_canonicalized: bool,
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

/// What the hosts of one plan share.
pub(super) struct Context<'a> {
    pub(super) machine: &'a Machine<'a>,
    pub(super) work: &'a Work,
    /// Key files already looked for, by path.
    files: RefCell<HashMap<String, bool>>,
}

impl<'a> Context<'a> {
    pub(super) fn new(machine: &'a Machine<'a>, work: &'a Work) -> Self {
        Self {
            machine,
            work,
            files: RefCell::default(),
        }
    }

    pub(super) fn is_file(&self, path: &str) -> bool {
        if let Some(known) = self.files.borrow().get(path) {
            return *known;
        }
        let file = self.machine.locate(path);
        let found = self
            .work
            .spend(FILE_CHECK_STEPS * file.components().count())
            && self.machine.files.kind(&file) == FileKind::File;
        self.files.borrow_mut().insert(path.to_owned(), found);
        found
    }
}

struct Walk<'a> {
    parsed: &'a Parsed,
    work: &'a Work,
    /// As typed: what `originalhost` and `%h` stand for.
    alias: &'a str,
    second: bool,
    got: Obtained,
}

#[derive(Debug, PartialEq, Eq)]
enum Unexpanded {
    /// A token with no value.
    Token,
    TooLong,
}

/// Replaces `%x` and stops past `max` bytes; `%%` is a percent sign.
fn expand(
    text: &str,
    max: usize,
    value: impl Fn(char) -> Option<String>,
) -> Result<String, Unexpanded> {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => match chars.next().ok_or(Unexpanded::Token)? {
                '%' => out.push('%'),
                token => out.push_str(&value(token).ok_or(Unexpanded::Token)?),
            },
            c => out.push(c),
        }
        if out.len() > max {
            return Err(Unexpanded::TooLong);
        }
    }
    Ok(out)
}

/// Up to [`MAX_NOTES`], once each: `ssh` may read a line twice, and so does the walk.
fn add_note(work: &Work, notes: &mut Vec<Note>, note: Note) {
    if notes.len() < MAX_NOTES && work.spend(notes.len() + 1) && !notes.contains(&note) {
        notes.push(note);
    }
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
        if self.got.notes.len() >= MAX_NOTES {
            return;
        }
        let place = Some(self.parsed.place(at));
        add_note(self.work, &mut self.got.notes, Note { kind, place });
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
                let host = self.got.hostname.as_deref().unwrap_or(subject);
                sure(lex::matches_list(self.work, host, list))
            }
            Criterion::OriginalHost(list) => sure(lex::matches_list(self.work, self.alias, list)),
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
                    if !lex::matches(self.work, subject, &p.text) {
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
            if !self.work.spend(1) {
                return;
            }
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
                Op::System => {
                    outer = Applies::Yes;
                    active = Applies::Yes;
                }
                Op::Set(setting, at) if active == Applies::Yes => self.set(setting, *at),
                Op::Set(setting, at) => self.may_set(setting, *at),
            }
        }
    }

    fn set(&mut self, setting: &Setting, at: At) {
        match setting {
            Setting::HostName(v) => {
                if self.got.hostname.is_none() {
                    self.got.fixed_address = !v.contains("%h");
                    let value = |token| (token == 'h').then(|| self.alias.to_owned());
                    let expanded = expand(v, MAX_HOSTNAME_CHARS, value);
                    match &expanded {
                        Ok(_) => {}
                        Err(Unexpanded::Token) => self.unsupported("HostName", at),
                        Err(Unexpanded::TooLong) => {
                            let field = Field::HostName;
                            self.refuse(Reason::Invalid { field }, Some(at));
                        }
                    }
                    self.got.hostname = Some(expanded.unwrap_or_default());
                }
            }
            Setting::User(v) => {
                if self.got.user.is_none() {
                    self.got.user = Some(v.clone());
                    // Recent versions of ssh expand these, older ones send them as they are.
                    if v.contains('%') || v.contains("${") {
                        self.unsupported("User", at);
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
                JumpValue::TooMany => self.refuse(Reason::TooManyJumps, Some(at)),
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
                self.work.spend(self.got.keys.len() + v.len());
                if self.got.keys.len() < MAX_KEYS && !self.got.keys.iter().any(|(k, _)| k == v) {
                    self.got.keys.push((v.clone(), at));
                }
            }
            Setting::LocalForward(v) => {
                if self.got.forwards.len() >= MAX_FORWARDS {
                    return;
                }
                self.work.spend(self.got.forwards.len());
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
                if self.got.canonicalize.is_none() && *v && self.got.maybe_not_canonicalized {
                    self.refuse(Reason::Match, Some(at));
                }
                self.got.canonicalize.get_or_insert(*v);
            }
            Setting::RefuseConnection => self.unsupported("RefuseConnection", at),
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
            // Whether ssh connects at all is not known.
            Setting::RefuseConnection => return self.unsupported("RefuseConnection", at),
            Setting::Canonicalize(false) => {
                self.got.maybe_not_canonicalized = true;
                return;
            }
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
            | Setting::PermittedCnames(false) => return,
        };
        if self.open(kind) {
            self.refuse(Reason::Match, Some(at));
        }
    }

    /// The system file could not be read. What it could still route is refused, unless `ssh` does
    /// without the file too; the rest is told.
    fn system_unread(&mut self, file: &Arc<str>, state: SystemState) {
        let file = file.clone();
        let routes = [Kind::HostName, Kind::ProxyJump, Kind::ProxyCommand];
        if state == SystemState::Failed && routes.into_iter().any(|kind| self.open(kind)) {
            self.refuse(Reason::System { file }, None);
        } else {
            let kind = NoteKind::System { file };
            // Past the limit too: nothing else says that the file was not read.
            self.got.notes.push(Note { kind, place: None });
        }
    }

    /// The address so far, lower case as `ssh` uses it.
    fn hostname(&self) -> String {
        let host = self.got.hostname.as_deref().unwrap_or(self.alias);
        host.to_ascii_lowercase()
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
pub(super) fn obtain(parsed: &Parsed, alias: &str, given: &Given, work: &Work) -> Obtained {
    let mut walk = Walk {
        parsed,
        work,
        alias,
        second: false,
        got: Obtained {
            user: given.user.clone(),
            port: given.port,
            ..Obtained::default()
        },
    };
    walk.run(alias);
    let unread = |s: &&SystemFile| s.state != SystemState::Read;
    if let Some(system) = parsed.system().filter(unread) {
        walk.system_unread(&system.file, system.state);
    }
    let address = walk.hostname();
    if walk.may_be_canonicalized(&address) {
        let keyword = "CanonicalizeHostname";
        walk.refuse(Reason::Unsupported { keyword }, None);
    }
    // From here on a HostName no longer counts, as for ssh.
    walk.got.hostname = Some(address.clone());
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
    context: &Context<'_>,
) -> Resolved {
    let mut got = obtain(parsed, alias, given, context.work);
    let mut notes = std::mem::take(&mut got.notes);
    Resolved {
        named: got.named,
        fixed_address: got.fixed_address,
        settings: settings(got, parsed, alias, context, &mut notes),
        notes,
    }
}

fn settings(
    got: Obtained,
    parsed: &Parsed,
    alias: &str,
    context: &Context<'_>,
    notes: &mut Vec<Note>,
) -> Result<Settings, Refusal> {
    let machine = context.machine;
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
    let plain = validate::username(&user).is_ok() && !user.contains(is_hidden);
    check(plain, Field::User)?;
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
        key(&got.keys, tokens, parsed, context, notes)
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
            _ => {
                let place = Some(parsed.place(at));
                let kind = NoteKind::Tunnel;
                add_note(context.work, notes, Note { kind, place });
            }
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
    context: &Context<'_>,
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
            Some(path) => {
                context.work.spend(path.len());
                usable.push(path);
            }
            None => {
                let place = Some(parsed.place(*at));
                let kind = NoteKind::KeyPath;
                add_note(context.work, notes, Note { kind, place });
            }
        }
    }
    if usable.is_empty() {
        return if none {
            PlannedAuth::Agent
        } else {
            PlannedAuth::NoKey
        };
    }
    let found = usable.iter().position(|p| context.is_file(p));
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
    let path = expand(&raw, MAX_KEY_PATH_BYTES, tokens).ok()?;
    // Saved as a template, where `$` is doubled and the length is limited.
    let fits = vars::parse(&apply::escape(&path)).is_ok();
    (fits && validate::key_path(&path).is_ok() && !path.contains(is_hidden)).then_some(path)
}
