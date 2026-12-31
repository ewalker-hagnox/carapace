//! Import of hosts from an OpenSSH client config.
//!
//! [`read`] reads the file and what it includes, [`plan`] turns its aliases into the hosts to
//! create (or says why one is refused), [`apply`] writes a selection in one go. Values follow
//! ssh_config(5): for each alias the whole file, then the system file, is walked and the first
//! value obtained wins. A picked file is read alone, as `ssh -F` does.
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
mod work;

use std::sync::Arc;

use crate::config::jump::MAX_JUMPS;
use crate::external::is_format;

pub use apply::{Applied, ApplyOptions, NoKey, apply};
pub use machine::{Disk, FileKind, Files, Machine};
pub use plan::{Jump, Plan, PlannedAuth, PlannedHost, PlannedTunnel, Target, plan};
pub use read::{
    BadLines, Limit, Parsed, ReadError, Source, SystemFile, SystemState, default_path, read,
};
pub use work::Cancel;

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
    /// The system file could not be read, and could set the address or a proxy.
    System {
        file: Arc<str>,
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
    /// The system file could not be read: what it sets for this host is not known.
    System { file: Arc<str> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub kind: NoteKind,
    pub place: Option<Place>,
}

/// Whether `c` does not show, or changes how the text around it shows: two names could look the
/// same, or one like another.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || is_format(c)
        || matches!(
            c as u32,
            // Separators, joiners and fillers outside the format category.
            0x34F | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x2028 | 0x2029 | 0x3164
                | 0xFFA0 | 0xE0100..=0xE01EF
        )
}

/// `text` for display, with a mark where a character would not show.
fn visible(text: &str) -> String {
    text.chars()
        .map(|c| match is_hidden(c) {
            true => char::REPLACEMENT_CHARACTER,
            false => c,
        })
        .collect()
}
