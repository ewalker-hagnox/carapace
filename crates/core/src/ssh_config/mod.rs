//! Import of hosts from an OpenSSH client config.
//!
//! [`read`] reads the file and what it includes, [`plan`] turns its aliases into the hosts to
//! create (or says why one is refused), [`apply`] writes a selection in one go. Values follow
//! ssh_config(5): for each alias the whole file is walked and the first value obtained wins.
//!
//! Nothing in the file is ever run, key files are only checked for existence, and a host whose
//! route is not certain is refused, never made direct. An `Include` may name a private key:
//! errors and notes hold a file, a line number and a keyword from [`keyword`], never the text of
//! a line.

mod apply;
mod eval;
mod keyword;
mod lex;
mod machine;
mod plan;
mod read;
mod syntax;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::config::jump::MAX_JUMPS;

pub use apply::{Applied, ApplyOptions, NoKey, apply};
pub use machine::{Disk, FileKind, Files, Machine};
pub use plan::{Jump, Plan, PlannedAuth, PlannedHost, PlannedTunnel, Target, plan};
pub use read::{BadLines, Limit, Parsed, ReadError, default_path, read};

/// A line of the config or of a file it includes. `file` is for display (`~/.ssh/config`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub file: Arc<str>,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    HostName,
    User,
    Port,
}

/// Why a host cannot be imported: Carapace would connect somewhere else, or another way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    ProxyCommand,
    /// A `Match` block (or a block whose first line cannot be read) may set the address or route.
    Match,
    /// The jump host `name` is itself refused.
    Jump {
        name: String,
    },
    Loop,
    TooManyJumps,
    Invalid {
        field: Field,
    },
    /// The value of this keyword cannot be carried over.
    Unsupported {
        keyword: &'static str,
    },
}

impl Reason {
    /// The limit named by [`Reason::TooManyJumps`].
    pub const MAX_JUMPS: usize = MAX_JUMPS;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub reason: Reason,
    pub place: Option<Place>,
}

/// Something that differs from what `ssh` does for an imported host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteKind {
    /// The option has no effect in Carapace.
    Ignored { keyword: &'static str },
    /// No `User`: the local user name is used, as `ssh` does.
    LocalUser { user: String },
    /// Usable `IdentityFile` entries beyond the one kept.
    ExtraKeys { count: usize },
    /// The `IdentityFile` path cannot be used.
    KeyPath,
    /// The `LocalForward` is not imported.
    Tunnel,
    /// A host of the target scope has this address and another route.
    SameAddress,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub kind: NoteKind,
    pub place: Option<Place>,
}
