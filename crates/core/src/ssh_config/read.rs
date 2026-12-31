use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::keyword::{self, Kind};
use super::machine::{FileKind, Machine};
use super::syntax::{self, Block, Criterion, Pattern, Setting};
use super::work::{Cancel, Work};
use super::{Place, lex};

const MAX_DEPTH: usize = 16;
const MAX_FILES: usize = 64;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ALIASES: usize = 2000;
const MAX_LINE_BYTES: usize = 64 * 1024;
/// What following every `Include` may look at: directory entries, and files checked.
const MAX_ENTRIES: usize = 10_000;
/// Far above 2000 hosts with a block each. The worst configs found take 1 to 3 seconds to get
/// there, in a release build; tests run without optimization and get less.
pub(super) const MAX_STEPS: u64 = if cfg!(test) {
    200_000_000
} else {
    1_000_000_000
};
/// The longest `Include` followed, and its deepest path.
const MAX_INCLUDE_BYTES: usize = 4096;
const MAX_INCLUDE_PARTS: usize = 64;
const MAX_FILE_NAME_BYTES: usize = 255;
/// Unreadable lines listed by number; the rest are counted.
const MAX_BAD_LINES: usize = 200;

/// A limit that was passed; the variants name what was too large or too many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    IncludeDepth,
    Files,
    FileBytes,
    TotalBytes,
    Aliases,
    LineBytes,
    /// Files and directory entries looked at to follow every `Include`.
    Entries,
    /// The work to read the config, or to plan its hosts.
    Steps,
}

impl Limit {
    pub fn max(self) -> u64 {
        match self {
            Self::IncludeDepth => MAX_DEPTH as u64,
            Self::Files => MAX_FILES as u64,
            Self::FileBytes => MAX_FILE_BYTES,
            Self::TotalBytes => MAX_TOTAL_BYTES,
            Self::Aliases => MAX_ALIASES as u64,
            Self::LineBytes => MAX_LINE_BYTES as u64,
            Self::Entries => MAX_ENTRIES as u64,
            Self::Steps => MAX_STEPS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    Missing {
        path: String,
    },
    /// Not a regular local file, not text, or not readable.
    Unreadable {
        path: String,
    },
    TooLarge(Limit),
    /// The `Include` at this place cannot be followed. The whole read fails: the file could hold
    /// the proxy of a host.
    Include(Place),
    /// Only blocks such as `Host *`.
    NoHosts,
    /// Stopped by [`Cancel`].
    Cancelled,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { .. } => f.write_str("the file does not exist"),
            Self::Unreadable { .. } => f.write_str("the file could not be read"),
            Self::TooLarge(_) => f.write_str("the config is too large"),
            Self::Include(p) => write!(
                f,
                "an included file cannot be read ({}, line {})",
                p.file, p.line
            ),
            Self::NoHosts => f.write_str("no host in this file"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for ReadError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadLines {
    pub file: Arc<str>,
    pub lines: Vec<usize>,
}

pub(super) enum Op {
    /// `end` is the index of the operation after the block.
    Block {
        block: Block,
        end: usize,
    },
    /// Around the operations of an included file, which starts as active as its `Include`.
    Enter,
    Leave,
    /// The system file starts here, outside every block.
    System,
    Set(Setting, At),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct At {
    file: usize,
    line: usize,
}

pub(super) struct Alias {
    pub(super) name: String,
    /// The first `Host` line naming it.
    pub(super) at: At,
}

/// Which config to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// `~/.ssh/config`, then the system file, as `ssh` does.
    Default,
    /// This file alone, as `ssh -F` does.
    File(PathBuf),
}

/// The config `ssh` reads for every user of the computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFile {
    /// For display.
    pub file: Arc<str>,
    pub state: SystemState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemState {
    Read,
    /// This user may not open it. `ssh` goes on without it, and so does the import.
    Denied,
    /// It cannot be followed to its end. A host it could route is refused.
    Failed,
}

/// A config that was read, its includes expanded in place.
pub struct Parsed {
    pub(super) ops: Vec<Op>,
    pub(super) aliases: Vec<Alias>,
    /// `Match final` appears: `ssh` reads everything twice.
    pub(super) second_pass: bool,
    pub(super) system: Option<SystemFile>,
    shown: Vec<Arc<str>>,
    never_applied: Vec<&'static str>,
    bad: Vec<At>,
    bad_more: usize,
}

/// Values may be anything an `Include` pointed at, so they are never printed.
impl std::fmt::Debug for Parsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parsed")
            .field("files", &self.shown.len())
            .field("aliases", &self.aliases.len())
            .finish_non_exhaustive()
    }
}

impl Parsed {
    /// The file that was read, for display.
    pub fn source(&self) -> &str {
        &self.shown[0]
    }

    /// Files read through `Include`; one included twice counts twice.
    pub fn included_files(&self) -> usize {
        let system = self
            .system
            .as_ref()
            .is_some_and(|s| s.state == SystemState::Read);
        self.shown.len() - 1 - usize::from(system)
    }

    /// The system file, when one was read or should have been.
    pub fn system(&self) -> Option<&SystemFile> {
        self.system.as_ref()
    }

    /// Host key checking options found in the file. None of them is ever applied.
    pub fn never_applied(&self) -> &[&'static str] {
        &self.never_applied
    }

    /// Lines `ssh` or the import cannot read, by file, and how many more there are.
    pub fn bad_lines(&self) -> (Vec<BadLines>, usize) {
        let mut by_file: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for at in &self.bad {
            by_file.entry(at.file).or_default().push(at.line);
        }
        let mut out: Vec<BadLines> = Vec::new();
        for (file, lines) in by_file {
            let file = &self.shown[file];
            match out.iter_mut().find(|b| b.file == *file) {
                Some(b) => b.lines.extend(lines),
                None => out.push(BadLines {
                    file: file.clone(),
                    lines,
                }),
            }
        }
        for b in &mut out {
            b.lines.sort_unstable();
            b.lines.dedup();
        }
        (out, self.bad_more)
    }

    pub(super) fn place(&self, at: At) -> Place {
        Place {
            file: self.shown[at.file].clone(),
            line: at.line,
        }
    }
}

/// `~/.ssh/config`.
pub fn default_path(home: &Path) -> PathBuf {
    home.join(".ssh").join("config")
}

/// Reads and parses `source` and the files it includes. Blocking.
pub fn read(source: &Source, machine: &Machine<'_>, cancel: &Cancel) -> Result<Parsed, ReadError> {
    let path = &match source {
        Source::Default => default_path(&machine.home),
        Source::File(path) => path.clone(),
    };
    let shown = machine.show(path);
    match machine.files.kind(path) {
        FileKind::File => {}
        FileKind::Missing => return Err(ReadError::Missing { path: shown }),
        FileKind::Dir | FileKind::Denied | FileKind::Other => {
            return Err(ReadError::Unreadable { path: shown });
        }
    }
    let mut reader = Reader {
        machine,
        out: Parsed {
            ops: Vec::new(),
            aliases: Vec::new(),
            second_pass: false,
            system: None,
            shown: Vec::new(),
            never_applied: Vec::new(),
            bad: Vec::new(),
            bad_more: 0,
        },
        seen: HashSet::new(),
        ignore_unknown: None,
        bytes: 0,
        work: Work::new(cancel),
        entries: Cell::new(0),
        includes: IncludeRules {
            base: machine.home.join(".ssh"),
            home: true,
        },
    };
    reader.file(path, 0).map_err(|e| match e {
        Failed::Unreadable | Failed::Denied => ReadError::Unreadable { path: shown },
        Failed::With(e) => e,
    })?;
    if reader.out.aliases.is_empty() {
        return Err(ReadError::NoHosts);
    }
    if let (Source::Default, Some(path)) = (source, &machine.system_config) {
        reader.system(path)?;
    }
    if cancel.is_cancelled() {
        return Err(ReadError::Cancelled);
    }
    Ok(reader.out)
}

enum Failed {
    /// This very file; the caller knows how it was named.
    Unreadable,
    /// The same, because the user has no right to open it.
    Denied,
    With(ReadError),
}

impl From<Limit> for Failed {
    fn from(limit: Limit) -> Self {
        Self::With(ReadError::TooLarge(limit))
    }
}

/// How the current file, of the user or of the system, may name another.
struct IncludeRules {
    /// Where relative paths start.
    base: PathBuf,
    /// Whether `~/` is allowed. For the system file `ssh` stops on it.
    home: bool,
}

struct Reader<'a> {
    machine: &'a Machine<'a>,
    out: Parsed,
    seen: HashSet<String>,
    ignore_unknown: Option<String>,
    bytes: u64,
    work: Work,
    /// Counted against [`MAX_ENTRIES`].
    entries: Cell<usize>,
    includes: IncludeRules,
}

impl Reader<'_> {
    /// Adds the system file after everything else. One that fails leaves no trace but its name:
    /// part of it would be worse than nothing.
    fn system(&mut self, path: &Path) -> Result<(), ReadError> {
        let failed = match self.machine.files.kind(path) {
            FileKind::Missing => return Ok(()),
            FileKind::File => None,
            FileKind::Denied => Some(Failed::Denied),
            FileKind::Dir | FileKind::Other => Some(Failed::Unreadable),
        };
        let file: Arc<str> = self.machine.show(path).into();
        let out = &self.out;
        let before = (
            [out.ops.len(), out.shown.len(), out.bad.len()],
            out.never_applied.len(),
            (out.bad_more, out.second_pass),
        );
        self.out.system = Some(SystemFile {
            file,
            state: SystemState::Read,
        });
        self.includes = IncludeRules {
            base: path.parent().unwrap_or(path).to_owned(),
            home: false,
        };
        self.out.ops.push(Op::System);
        let failed = failed.or_else(|| self.file(path, 0).err());
        let Some(failed) = failed else { return Ok(()) };
        let state = match failed {
            Failed::With(e @ ReadError::Cancelled) => return Err(e),
            Failed::Denied => SystemState::Denied,
            _ => SystemState::Failed,
        };
        let ([ops, shown, bad], never_applied, last) = before;
        let out = &mut self.out;
        out.ops.truncate(ops);
        out.shown.truncate(shown);
        out.bad.truncate(bad);
        out.never_applied.truncate(never_applied);
        (out.bad_more, out.second_pass) = last;
        if let Some(system) = &mut out.system {
            system.state = state;
        }
        Ok(())
    }

    /// Counts one more file or directory entry looked at.
    fn visit(&self) -> Result<(), Failed> {
        let seen = self.entries.get() + 1;
        self.entries.set(seen);
        if !self.work.spend(1) {
            self.work.check().map_err(Failed::With)?;
        }
        match seen > MAX_ENTRIES {
            true => Err(Limit::Entries.into()),
            false => Ok(()),
        }
    }

    fn kind(&self, path: &Path) -> Result<FileKind, Failed> {
        self.visit()?;
        Ok(self.machine.files.kind(path))
    }

    fn file(&mut self, path: &Path, depth: usize) -> Result<(), Failed> {
        if depth > MAX_DEPTH {
            return Err(Limit::IncludeDepth.into());
        }
        if self.out.shown.len() >= MAX_FILES {
            return Err(Limit::Files.into());
        }
        let bytes = self
            .machine
            .files
            .read(path, MAX_FILE_BYTES)
            .map_err(|e| match e.kind() {
                ErrorKind::FileTooLarge => Limit::FileBytes.into(),
                ErrorKind::PermissionDenied => Failed::Denied,
                _ => Failed::Unreadable,
            })?;
        self.bytes += bytes.len() as u64;
        if self.bytes > MAX_TOTAL_BYTES {
            return Err(Limit::TotalBytes.into());
        }
        let text = String::from_utf8(bytes).map_err(|_| Failed::Unreadable)?;
        if text.contains('\0') {
            return Err(Failed::Unreadable);
        }
        let file = self.out.shown.len();
        self.out.shown.push(self.machine.show(path).into());
        let mut open = None;
        // ssh refuses a byte order mark, which some Windows editors add.
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        for (i, line) in text.split('\n').enumerate() {
            if line.len() > MAX_LINE_BYTES {
                return Err(Limit::LineBytes.into());
            }
            if !self.work.spend(1) {
                self.work.check().map_err(Failed::With)?;
            }
            self.line(line, At { file, line: i + 1 }, depth, &mut open)?;
        }
        self.close(&mut open);
        Ok(())
    }

    /// Ends the block opened at `open`, if any, before the next operation.
    fn close(&mut self, open: &mut Option<usize>) {
        let next = self.out.ops.len();
        if let Some(at) = open.take()
            && let Op::Block { end, .. } = &mut self.out.ops[at]
        {
            *end = next;
        }
    }

    fn block(&mut self, block: Block, at: At, open: &mut Option<usize>) {
        if matches!(block, Block::Broken) {
            self.bad(at);
        }
        self.close(open);
        *open = Some(self.out.ops.len());
        self.out.ops.push(Op::Block { block, end: 0 });
    }

    fn bad(&mut self, at: At) {
        if self.out.bad.len() < MAX_BAD_LINES {
            self.out.bad.push(at);
        } else {
            self.out.bad_more += 1;
        }
    }

    fn include_failed(&self, e: Failed, at: At) -> Failed {
        match e {
            Failed::Unreadable | Failed::Denied => {
                Failed::With(ReadError::Include(self.out.place(at)))
            }
            e => e,
        }
    }

    fn line(
        &mut self,
        line: &str,
        at: At,
        depth: usize,
        open: &mut Option<usize>,
    ) -> Result<(), Failed> {
        let (word, rest) = match lex::keyword(line) {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(()),
            Err(()) => {
                self.bad(at);
                return Ok(());
            }
        };
        let Some((name, kind)) = keyword::find(&word) else {
            let ignored = self.ignore_unknown.as_deref();
            let known = |list| {
                word.len() <= lex::MAX_PATTERN_BYTES && lex::matches_list(&self.work, &word, list)
            };
            if !ignored.is_some_and(known) {
                self.bad(at);
            }
            return Ok(());
        };
        let args = lex::arguments(rest).unwrap_or_default();
        match kind {
            Kind::Host => {
                let block = syntax::host_block(&args).unwrap_or(Block::Broken);
                if let Block::Host(patterns) = &block {
                    self.name_aliases(patterns, at)?;
                }
                self.block(block, at, open);
            }
            Kind::Match => {
                let block = syntax::match_block(&args).unwrap_or(Block::Broken);
                if let Block::Match(criteria) = &block {
                    self.out.second_pass |=
                        criteria.iter().any(|(c, _)| matches!(c, Criterion::Final));
                }
                self.block(block, at, open);
            }
            Kind::Include => {
                if args.is_empty() || args.iter().any(String::is_empty) {
                    return Err(self.include_failed(Failed::Unreadable, at));
                }
                self.include(&args, at, depth)?;
            }
            Kind::IgnoreUnknown => match syntax::single(args).filter(|l| lex::list_fits(l)) {
                Some(list) => {
                    self.ignore_unknown.get_or_insert(list);
                }
                None => self.bad(at),
            },
            Kind::HostKeyCheck => {
                if !self.out.never_applied.contains(&name) {
                    self.out.never_applied.push(name);
                }
            }
            Kind::Silent => {}
            _ => match syntax::setting(name, kind, rest, args) {
                Some(s) => self.out.ops.push(Op::Set(s, at)),
                None => {
                    self.bad(at);
                    if syntax::decides_route(kind) {
                        let broken = Setting::Broken {
                            keyword: name,
                            kind,
                        };
                        self.out.ops.push(Op::Set(broken, at));
                    }
                }
            },
        }
        Ok(())
    }

    fn name_aliases(&mut self, patterns: &[Pattern], at: At) -> Result<(), Failed> {
        // The hosts to import are those of the user.
        if self.out.system.is_some() {
            return Ok(());
        }
        for p in patterns {
            if p.negated || p.text.contains(['*', '?', '!']) || self.seen.contains(&p.text) {
                continue;
            }
            if self.out.aliases.len() >= MAX_ALIASES {
                return Err(Limit::Aliases.into());
            }
            self.seen.insert(p.text.clone());
            self.out.aliases.push(Alias {
                name: p.text.clone(),
                at,
            });
        }
        Ok(())
    }

    fn include(&mut self, args: &[String], at: At, depth: usize) -> Result<(), Failed> {
        for arg in args {
            let files = self.expand(arg).map_err(|e| self.include_failed(e, at))?;
            for path in files {
                self.out.ops.push(Op::Enter);
                self.file(&path, depth + 1)
                    .map_err(|e| self.include_failed(e, at))?;
                self.out.ops.push(Op::Leave);
            }
        }
        Ok(())
    }

    /// The files an `Include` argument names, sorted. A directory is skipped: `ssh` reads
    /// nothing from it either.
    fn expand(&self, arg: &str) -> Result<Vec<PathBuf>, Failed> {
        // Tokens, environment variables, and glob syntax beyond `*` and `?`.
        if arg.contains(['%', '$', '['])
            || (cfg!(not(windows)) && arg.contains('\\'))
            || (arg.starts_with('~') && !self.includes.home)
            || arg.len() > MAX_INCLUDE_BYTES
        {
            return Err(Failed::Unreadable);
        }
        let home = &self.machine.home;
        let under = |base: PathBuf, rest: &str| {
            crate::fsutil::is_home_relative(rest)
                .then(|| base.join(rest))
                .ok_or(Failed::Unreadable)
        };
        let path = if let Some(rest) = arg.strip_prefix("~/").or_else(|| arg.strip_prefix("~\\")) {
            under(home.clone(), rest)?
        } else if arg.starts_with('~') {
            return Err(Failed::Unreadable);
        } else if crate::fsutil::is_local_path(Path::new(arg)) {
            PathBuf::from(arg)
        } else {
            under(self.includes.base.clone(), arg)?
        };
        if path.components().count() > MAX_INCLUDE_PARTS + self.includes.base.components().count() {
            return Err(Failed::Unreadable);
        }
        let mut found = vec![PathBuf::new()];
        for part in path.components() {
            let pattern = match part {
                Component::Normal(name) => name.to_str().filter(|n| n.contains(['*', '?'])),
                _ => None,
            };
            let Some(pattern) = pattern else {
                for p in &mut found {
                    p.push(part);
                }
                continue;
            };
            if pattern.len() > MAX_FILE_NAME_BYTES {
                return Err(Failed::Unreadable);
            }
            let mut next = Vec::new();
            for dir in &found {
                match self.kind(dir)? {
                    FileKind::Dir => {}
                    FileKind::Missing | FileKind::File => continue,
                    FileKind::Denied | FileKind::Other => return Err(Failed::Unreadable),
                }
                let mut stopped = None;
                let listed = self.machine.files.list(dir, &mut |name| {
                    if let Err(e) = self.visit() {
                        stopped = Some(e);
                        return Err(io::ErrorKind::Other.into());
                    }
                    let hidden = name.starts_with('.') && !pattern.starts_with('.');
                    if !hidden && lex::matches(&self.work, &name, pattern) {
                        next.push(dir.join(name));
                    }
                    Ok(())
                });
                match (listed, stopped) {
                    (_, Some(e)) => return Err(e),
                    (Err(_), None) => return Err(Failed::Unreadable),
                    (Ok(()), None) => {}
                }
            }
            found = next;
        }
        found.sort();
        let mut out = Vec::new();
        for path in found {
            match self.kind(&path)? {
                FileKind::File => out.push(path),
                FileKind::Missing | FileKind::Dir => {}
                FileKind::Denied | FileKind::Other => return Err(Failed::Unreadable),
            }
        }
        Ok(out)
    }
}
