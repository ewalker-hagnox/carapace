//! What a line says: blocks, settings, jump hosts and forwards, before any host is considered.

use super::keyword::Kind;
use super::lex::{self, MAX_PATTERN_BYTES};
use crate::config::jump::MAX_JUMPS;
use crate::config::validate::MAX_HOSTNAME_CHARS;

pub(super) struct Pattern {
    pub(super) negated: bool,
    pub(super) text: String,
}

pub(super) enum Criterion {
    All,
    /// Both are true in the second pass only; `final` asks for one.
    Canonical,
    Final,
    Host(String),
    OriginalHost(String),
    /// Depends on something the import does not evaluate, `exec` included.
    Unknown,
}

pub(super) enum Block {
    Host(Vec<Pattern>),
    /// Each criterion and whether it is negated.
    Match(Vec<(Criterion, bool)>),
    /// `Host` or `Match` whose line cannot be read: it may apply to any host.
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hop {
    pub(super) user: Option<String>,
    pub(super) host: String,
    pub(super) port: Option<u16>,
}

pub(super) enum JumpValue {
    None,
    Hops(Vec<Hop>),
    /// More hops than a route may hold. They are not kept: a line has room for thousands, and
    /// every host could get them.
    TooMany,
    /// Tokens, or a form `ssh` versions disagree on.
    Unusable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Forward {
    Local {
        port: u16,
        /// No bind address: `GatewayPorts` decides.
        default_bind: bool,
        host: String,
        remote_port: u16,
    },
    /// Valid for `ssh`, not for Carapace.
    Other,
}

pub(super) enum Setting {
    HostName(String),
    User(String),
    /// `None`: a service name, which the import does not look up.
    Port(Option<u16>),
    ProxyJump(JumpValue),
    ProxyCommand {
        none: bool,
    },
    IdentityFile(String),
    Pubkey(bool),
    LocalForward(Forward),
    GatewayPorts(bool),
    ClearForwards(bool),
    Canonicalize(bool),
    CanonicalMaxDots(usize),
    CanonicalDomains,
    PermittedCnames(bool),
    RefuseConnection,
    /// `off`: the value is the one Carapace behaves like.
    Noted {
        keyword: &'static str,
        off: bool,
    },
    /// A line of a [`decides_route`] keyword that cannot be read.
    Broken {
        keyword: &'static str,
        kind: Kind,
    },
}

/// Whether an unreadable line of this kind leaves the address or route of a host unknown.
pub(super) fn decides_route(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::HostName
            | Kind::User
            | Kind::Port
            | Kind::ProxyJump
            | Kind::ProxyCommand
            | Kind::CanonicalizeHostname
            | Kind::CanonicalDomains
            | Kind::CanonicalizeMaxDots
            | Kind::CanonicalizePermittedCnames
            | Kind::RefuseConnection
    )
}

pub(super) fn host_block(args: &[String]) -> Option<Block> {
    let unusable = |a: &String| a.is_empty() || a.len() > MAX_PATTERN_BYTES;
    if args.is_empty() || args.iter().any(unusable) {
        return None;
    }
    let patterns = args.iter().map(|a| {
        let bare = a.strip_prefix('!');
        Pattern {
            negated: bare.is_some(),
            text: bare.unwrap_or(a).to_owned(),
        }
    });
    Some(Block::Host(patterns.collect()))
}

pub(super) fn match_block(args: &[String]) -> Option<Block> {
    let mut out = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let bare = arg.strip_prefix('!');
        let (word, joined) = match bare.unwrap_or(arg).split_once('=') {
            Some((word, value)) => (word, Some(value.to_owned())),
            None => (bare.unwrap_or(arg), None),
        };
        let criterion = match word.to_ascii_lowercase().as_str() {
            "all" => Criterion::All,
            "canonical" => Criterion::Canonical,
            "final" => Criterion::Final,
            word => {
                let value = joined.or_else(|| args.next().cloned());
                let value = value.filter(|v| !v.is_empty())?;
                match word {
                    "host" | "originalhost" if !lex::list_fits(&value) => return None,
                    "host" => Criterion::Host(value),
                    "originalhost" => Criterion::OriginalHost(value),
                    "exec" | "user" | "localuser" | "localnetwork" | "tagged" | "version"
                    | "command" | "sessiontype" => Criterion::Unknown,
                    _ => return None,
                }
            }
        };
        out.push((criterion, bare.is_some()));
    }
    // "all" stands alone, or beside "canonical" or "final".
    let all = out.iter().any(|(c, _)| matches!(c, Criterion::All));
    let others = out
        .iter()
        .any(|(c, _)| !matches!(c, Criterion::All | Criterion::Canonical | Criterion::Final));
    (!out.is_empty() && !(all && others)).then_some(Block::Match(out))
}

pub(super) fn single(mut args: Vec<String>) -> Option<String> {
    let one = args.pop().filter(|a| !a.is_empty())?;
    args.is_empty().then_some(one)
}

fn flag(args: Vec<String>, on: &[&str]) -> Option<bool> {
    let word = single(args)?.to_ascii_lowercase();
    if on.contains(&word.as_str()) {
        Some(true)
    } else {
        ["no", "false"].contains(&word.as_str()).then_some(false)
    }
}

const YES: &[&str] = &["yes", "true"];

/// The setting of a line, `None` when `ssh` would refuse it. `rest` is the line after the
/// keyword; `args` is empty when it has no argument or an unclosed quote.
pub(super) fn setting(
    name: &'static str,
    kind: Kind,
    rest: &str,
    args: Vec<String>,
) -> Option<Setting> {
    if args.is_empty() {
        return None;
    }
    Some(match kind {
        Kind::HostName => Setting::HostName(single(args)?),
        Kind::User => Setting::User(single(args)?),
        Kind::Port => {
            let text = single(args)?;
            match text.parse::<u64>() {
                Ok(n) => Setting::Port(Some(u16::try_from(n).ok().filter(|p| *p != 0)?)),
                Err(_) => Setting::Port(None),
            }
        }
        // These two take the raw text: quotes and comments are part of it.
        Kind::ProxyCommand => Setting::ProxyCommand {
            none: raw(rest).eq_ignore_ascii_case("none"),
        },
        Kind::ProxyJump => Setting::ProxyJump(jump_value(raw(rest))?),
        Kind::IdentityFile => Setting::IdentityFile(single(args)?),
        Kind::PubkeyAuthentication => {
            Setting::Pubkey(flag(args, &["yes", "true", "unbound", "host-bound"])?)
        }
        Kind::LocalForward => match args.as_slice() {
            [from, to] => Setting::LocalForward(forward(from, to)?),
            _ => return None,
        },
        Kind::GatewayPorts => Setting::GatewayPorts(flag(args, YES)?),
        Kind::ClearAllForwardings => Setting::ClearForwards(flag(args, YES)?),
        Kind::CanonicalizeHostname => {
            Setting::Canonicalize(flag(args, &["yes", "true", "always"])?)
        }
        Kind::CanonicalizeMaxDots => Setting::CanonicalMaxDots(single(args)?.parse().ok()?),
        Kind::CanonicalDomains => Setting::CanonicalDomains,
        Kind::CanonicalizePermittedCnames => {
            Setting::PermittedCnames(!args.iter().all(|a| a.eq_ignore_ascii_case("none")))
        }
        Kind::RefuseConnection => Setting::RefuseConnection,
        Kind::Noted => {
            let off: &[&str] = match name {
                "AddressFamily" => &["any"],
                "IdentityAgent" => &["SSH_AUTH_SOCK"],
                "HostKeyAlias" | "BindAddress" | "BindInterface" | "RemoteForward"
                | "DynamicForward" => &[],
                _ => &["no", "none", "false"],
            };
            Setting::Noted {
                keyword: name,
                off: off.iter().any(|o| o.eq_ignore_ascii_case(&args[0])),
            }
        }
        _ => return None,
    })
}

fn raw(rest: &str) -> &str {
    rest.trim_start_matches([' ', '\t', '='])
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn port(text: &str) -> Option<u16> {
    is_number(text)
        .then(|| text.parse().ok())
        .flatten()
        .filter(|p| *p != 0)
}

/// `host`, `host:port`, `[address]` or `[address]:port`, cut at the port.
fn host_port(text: &str) -> Option<(&str, Option<&str>)> {
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        return match after.strip_prefix(':') {
            Some(port) => Some((host, Some(port))),
            None => after.is_empty().then_some((host, None)),
        };
    }
    match text.split_once(':') {
        Some((_, port)) if port.contains(':') => None,
        Some((host, port)) => Some((host, Some(port))),
        None => Some((text, None)),
    }
}

/// Room for a user, a full host name and a port.
const MAX_HOP_BYTES: usize = 512;

/// `None` for a value every `ssh` refuses.
fn jump_value(value: &str) -> Option<JumpValue> {
    if value.eq_ignore_ascii_case("none") {
        return Some(JumpValue::None);
    }
    let value = value.split('#').next().unwrap_or_default().trim_end();
    // `none # comment` is a jump host called "none" for ssh, surely not what was meant.
    if value.eq_ignore_ascii_case("none")
        || value.contains(['%', '$', '"', '\''])
        || value.contains(char::is_whitespace)
        || value.split(',').any(|hop| hop.len() > MAX_HOP_BYTES)
    {
        return Some(JumpValue::Unusable);
    }
    if value.split(',').nth(MAX_JUMPS).is_some() {
        return Some(JumpValue::TooMany);
    }
    let hops: Option<Vec<Hop>> = value.split(',').map(hop).collect();
    Some(JumpValue::Hops(hops?))
}

fn hop(text: &str) -> Option<Hop> {
    let uri = text
        .get(..6)
        .filter(|s| s.eq_ignore_ascii_case("ssh://"))
        .map(|scheme| &text[scheme.len()..]);
    let rest = match uri {
        Some(rest) => rest.strip_suffix('/').unwrap_or(rest),
        None => text,
    };
    let (user, rest) = match rest.rsplit_once('@') {
        Some((user, rest)) => {
            let user = match uri {
                Some(_) => user.split(';').next().unwrap_or_default(),
                None => user,
            };
            if user.is_empty() {
                return None;
            }
            (Some(user.to_owned()), rest)
        }
        None => (None, rest),
    };
    let (host, number) = host_port(rest)?;
    if host.is_empty() || host.contains('/') {
        return None;
    }
    Some(Hop {
        user,
        host: host.to_owned(),
        port: match number {
            Some(n) => Some(port(n)?),
            None => None,
        },
    })
}

/// A `LocalForward`; `None` for what `ssh` refuses.
fn forward(from: &str, to: &str) -> Option<Forward> {
    // Any slash makes it a Unix socket path for ssh.
    if from.contains('/') || to.contains('/') {
        return Some(Forward::Other);
    }
    let (bind, local) = match host_port(from)? {
        (host, None) => (None, host),
        (host, Some(local)) => (Some(host), local),
    };
    let (host, remote) = host_port(to)?;
    let remote = remote?;
    let (Some(local_port), Some(remote_port)) = (port(local), port(remote)) else {
        // A service name is valid for ssh; zero or a number out of range is not.
        let refused = |t: &str| t.is_empty() || (is_number(t) && port(t).is_none());
        return (!refused(local) && !refused(remote)).then_some(Forward::Other);
    };
    if host.len() > MAX_HOSTNAME_CHARS {
        return Some(Forward::Other);
    }
    if bind.is_some_and(|b| b != "127.0.0.1" && !b.eq_ignore_ascii_case("localhost")) {
        return Some(Forward::Other);
    }
    Some(Forward::Local {
        port: local_port,
        default_bind: bind.is_none(),
        host: host.to_owned(),
        remote_port,
    })
}
