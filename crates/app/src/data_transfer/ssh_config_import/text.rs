//! The words of the preview: statuses, reasons, notes and errors. They name files, lines and
//! known keywords, never the text of a line.

use carapace_core::ssh_config::{
    Field, Limit, Note, NoteKind, Place, PlannedHost, ReadError, Reason,
};
use gpui_kit::SharedString;

use super::choice::{Choice, Status};
use crate::files::listing::format_size;
use crate::i18n::{t, tf};

/// Unreadable lines named per file; an ellipsis stands for the rest.
const MAX_LINES: usize = 20;

pub fn reason(reason: &Reason) -> SharedString {
    match reason {
        Reason::ProxyCommand => t("sshImport.reason.proxyCommand", "uses ProxyCommand"),
        Reason::Match => t(
            "sshImport.reason.match",
            "a Match block may change how it connects",
        ),
        Reason::Jump { name } => tf(
            "sshImport.reason.jump",
            "its jump host {name} is not imported",
            &[("name", name)],
        ),
        Reason::Loop => t("sshImport.reason.loop", "the jump hosts form a loop"),
        Reason::TooManyJumps => tf(
            "sshImport.reason.tooLong",
            "more than {max} jump hosts",
            &[("max", &Reason::MAX_JUMPS.to_string())],
        ),
        Reason::Invalid { field } => tf(
            "sshImport.reason.invalid",
            "{field} is not valid",
            &[("field", &field_name(*field))],
        ),
        Reason::Unsupported { keyword } => tf(
            "sshImport.reason.unsupported",
            "{keyword} cannot be applied",
            &[("keyword", keyword)],
        ),
        Reason::System { file } => tf(
            "sshImport.reason.system",
            "{file} cannot be read and may change how it connects",
            &[("file", file)],
        ),
    }
}

fn field_name(field: Field) -> SharedString {
    match field {
        Field::Name => t("sshImport.field.name", "the name"),
        Field::HostName => t("sshImport.field.hostname", "the hostname"),
        Field::User => t("sshImport.field.user", "the user"),
        Field::Port => t("sshImport.field.port", "the port"),
    }
}

/// `None` for a host with nothing to say.
pub fn status(status: &Status<'_>) -> Option<SharedString> {
    Some(match status {
        Status::Ready => return None,
        Status::Check(n) => tf(
            "sshImport.status.check",
            "Check ({count})",
            &[("count", &n.to_string())],
        ),
        Status::Exists => t("sshImport.status.exists", "Already here"),
        Status::NeededBy(name, 0) => tf(
            "sshImport.status.neededBy",
            "Needed by {name}",
            &[("name", name)],
        ),
        Status::NeededBy(name, n) => {
            let parts = [Status::NeededBy(name, 0), Status::Check(*n)];
            let parts: Vec<SharedString> = parts.iter().filter_map(self::status).collect();
            parts.join(" · ").into()
        }
        Status::Refused(why) => tf(
            "sshImport.status.blocked",
            "Not imported: {reason}",
            &[("reason", &reason(why))],
        ),
    })
}

/// "deploy@10.0.0.5:22 via bastion"; empty for a refused host.
pub fn address(host: &PlannedHost) -> SharedString {
    if !host.importable() {
        return SharedString::default();
    }
    let hostname = if host.hostname.contains(':') {
        format!("[{}]", host.hostname)
    } else {
        host.hostname.clone()
    };
    let address = format!("{}@{hostname}:{}", host.user, host.port);
    if host.via.is_empty() {
        return address.into();
    }
    tf(
        "jumpHost.addressVia",
        "{address} via {jump}",
        &[("address", &address), ("jump", &host.via.join(" → "))],
    )
}

fn place(place: &Place) -> SharedString {
    tf(
        "sshImport.place",
        "{file}, line {line}",
        &[("file", &place.file), ("line", &place.line.to_string())],
    )
}

fn note(note: &Note) -> SharedString {
    let (file, line) = match &note.place {
        Some(p) => (p.file.to_string(), p.line.to_string()),
        None => Default::default(),
    };
    let at = [("file", file.as_str()), ("line", line.as_str())];
    match &note.kind {
        NoteKind::Ignored { keyword } => tf(
            "sshImport.note.ignored",
            "{keyword} is not applied ({file}, line {line})",
            &[("keyword", keyword), at[0], at[1]],
        ),
        NoteKind::LocalUser { user } => tf(
            "sshImport.note.localUser",
            "No User in the file: {user} is used.",
            &[("user", user)],
        ),
        NoteKind::ExtraKeys { count } => tf(
            "sshImport.note.extraKeys",
            "{count, plural, one {# other key file is} other {# other key files are}} not used.",
            &[("count", &count.to_string())],
        ),
        NoteKind::KeyPath => tf(
            "sshImport.note.keyPath",
            "The IdentityFile path cannot be used ({file}, line {line}).",
            &at,
        ),
        NoteKind::Tunnel => tf(
            "sshImport.note.tunnel",
            "Forward on line {line} is not imported.",
            &at,
        ),
        NoteKind::SameAddress => t(
            "sshImport.note.sameAddress",
            "A host with this address exists with another route.",
        ),
        NoteKind::System { file } => tf(
            "sshImport.note.system",
            "{file} cannot be read: what it sets is not known.",
            &[("file", file)],
        ),
    }
}

/// Everything to know about a row, one line each.
pub fn notes(choice: &Choice, index: usize) -> Vec<SharedString> {
    let host = &choice.plan.hosts[index];
    let mut lines = Vec::new();
    if let Some(refusal) = &host.refusal {
        lines.extend(status(&Status::Refused(&refusal.reason)));
        if refusal.reason == Reason::ProxyCommand {
            lines.push(t(
                "sshImport.note.proxyCommand",
                "Use ProxyJump in the file to import it.",
            ));
        }
        lines.extend(refusal.place.as_ref().map(place));
        return lines;
    }
    if let Some(name) = choice.renamed(index) {
        lines.push(tf(
            "sshImport.note.renamed",
            "The name is taken. Imported as {name}.",
            &[("name", name)],
        ));
    }
    if !host.also.is_empty() {
        lines.push(tf(
            "sshImport.note.alias",
            "Also: {names}",
            &[("names", &host.also.join(", "))],
        ));
    }
    lines.extend(host.notes.iter().map(note));
    if lines.is_empty() {
        lines.push(t("sshImport.note.none", "Nothing to check."));
    }
    lines
}

/// One line per file with lines that could not be read; `None` when there is none.
pub fn bad_lines(choice: &Choice) -> Option<String> {
    let plan = &choice.plan;
    if plan.bad_lines.is_empty() {
        return None;
    }
    let last = plan.bad_lines.len() - 1;
    let lines = plan.bad_lines.iter().enumerate().map(|(n, bad)| {
        let mut numbers: Vec<String> = bad
            .lines
            .iter()
            .take(MAX_LINES)
            .map(usize::to_string)
            .collect();
        if bad.lines.len() > MAX_LINES || (n == last && plan.bad_lines_more > 0) {
            numbers.push("…".into());
        }
        tf(
            "sshImport.badLines",
            "{file}: lines that could not be read: {lines}",
            &[("file", &bad.file), ("lines", &numbers.join(", "))],
        )
        .to_string()
    });
    Some(lines.collect::<Vec<_>>().join("\n"))
}

fn limit(limit: Limit) -> SharedString {
    let max = limit.max();
    let (count, bytes) = (max.to_string(), format_size(max));
    let max = [("max", count.as_str())];
    let size = [("size", bytes.as_str())];
    match limit {
        Limit::IncludeDepth => tf(
            "sshImport.limit.includeDepth",
            "more than {max} levels of Include",
            &max,
        ),
        Limit::Files => tf("sshImport.limit.files", "more than {max} files", &max),
        Limit::FileBytes => tf("sshImport.limit.fileBytes", "a file over {size}", &size),
        Limit::TotalBytes => tf(
            "sshImport.limit.totalBytes",
            "more than {size} in total",
            &size,
        ),
        Limit::Aliases => tf("sshImport.limit.aliases", "more than {max} hosts", &max),
        Limit::LineBytes => tf("sshImport.limit.lineBytes", "a line over {size}", &size),
        Limit::Entries => tf(
            "sshImport.limit.entries",
            "more than {max} files and folders to look at for Include",
            &max,
        ),
        Limit::Steps => t(
            "sshImport.limit.steps",
            "too many hosts and patterns to compare",
        ),
    }
}

/// For work that ended without a result.
pub fn stopped() -> SharedString {
    t(
        "sshImport.error.stopped",
        "Reading the config stopped before it finished.",
    )
}

/// `default`: the file read was `~/.ssh/config`, not one the user picked.
pub fn read_error(error: &ReadError, default: bool) -> SharedString {
    match error {
        ReadError::Missing { .. } if default => t(
            "sshImport.error.missing",
            "~/.ssh/config does not exist. Choose another file.",
        ),
        ReadError::Missing { path } | ReadError::Unreadable { path } => tf(
            "sshImport.error.read",
            "The file could not be read: {path}",
            &[("path", path)],
        ),
        ReadError::TooLarge(which) => tf(
            "sshImport.error.tooLarge",
            "The config is too large: {limit}.",
            &[("limit", &limit(*which))],
        ),
        ReadError::Include(p) => tf(
            "sshImport.error.include",
            "An included file cannot be read ({file}, line {line}).",
            &[("file", &p.file), ("line", &p.line.to_string())],
        ),
        ReadError::NoHosts => t(
            "sshImport.error.noHosts",
            "No host in this file. Blocks such as Host * only set defaults.",
        ),
        ReadError::Cancelled => stopped(),
    }
}
