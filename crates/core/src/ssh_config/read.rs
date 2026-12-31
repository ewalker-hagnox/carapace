use std::collections::{BTreeMap, HashSet};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::keyword::{self, Kind};
use super::machine::{FileKind, Machine};
use super::syntax::{self, Block, Criterion, Pattern, Setting};
use super::{Place, lex};

const MAX_DEPTH: usize = 16;
const MAX_FILES: usize = 64;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ALIASES: usize = 2000;
const MAX_LINE_BYTES: usize = 64 * 1024;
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

/// A config that was read, its includes expanded in place.
pub struct Parsed {
    pub(super) ops: Vec<Op>,
    pub(super) aliases: Vec<Alias>,
    /// `Match final` appears: `ssh` reads everything twice.
    pub(super) second_pass: bool,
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
        self.shown.len() - 1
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

/// Reads and parses `path` and the files it includes. Blocking.
pub fn read(path: &Path, machine: &Machine<'_>) -> Result<Parsed, ReadError> {
    let shown = machine.show(path);
    match machine.files.kind(path) {
        FileKind::File => {}
        FileKind::Missing => return Err(ReadError::Missing { path: shown }),
        FileKind::Dir | FileKind::Other => return Err(ReadError::Unreadable { path: shown }),
    }
    let mut reader = Reader {
        machine,
        out: Parsed {
            ops: Vec::new(),
            aliases: Vec::new(),
            second_pass: false,
            shown: Vec::new(),
            never_applied: Vec::new(),
            bad: Vec::new(),
            bad_more: 0,
        },
        seen: HashSet::new(),
        ignore_unknown: None,
        bytes: 0,
    };
    reader.file(path, 0).map_err(|e| match e {
        Failed::Unreadable => ReadError::Unreadable { path: shown },
        Failed::With(e) => e,
    })?;
    if reader.out.aliases.is_empty() {
        return Err(ReadError::NoHosts);
    }
    Ok(reader.out)
}

enum Failed {
    /// This very file; the caller knows how it was named.
    Unreadable,
    With(ReadError),
}

impl From<Limit> for Failed {
    fn from(limit: Limit) -> Self {
        Self::With(ReadError::TooLarge(limit))
    }
}

struct Reader<'a> {
    machine: &'a Machine<'a>,
    out: Parsed,
    seen: HashSet<String>,
    ignore_unknown: Option<String>,
    bytes: u64,
}

impl Reader<'_> {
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
            Failed::Unreadable => Failed::With(ReadError::Include(self.out.place(at))),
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
            if !ignored.is_some_and(|list| lex::matches_list(&word, list)) {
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
            Kind::IgnoreUnknown => match syntax::single(args) {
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
        if arg.contains(['%', '$', '[']) || (cfg!(not(windows)) && arg.contains('\\')) {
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
            under(home.join(".ssh"), arg)?
        };
        let files = self.machine.files;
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
            let mut next = Vec::new();
            for dir in &found {
                match files.kind(dir) {
                    FileKind::Dir => {}
                    FileKind::Missing | FileKind::File => continue,
                    FileKind::Other => return Err(Failed::Unreadable),
                }
                let names = files.list(dir).map_err(|_| Failed::Unreadable)?;
                next.extend(
                    names
                        .into_iter()
                        .filter(|n| lex::matches(n, pattern))
                        .filter(|n| pattern.starts_with('.') || !n.starts_with('.'))
                        .map(|n| dir.join(n)),
                );
            }
            found = next;
        }
        found.sort();
        let mut out = Vec::new();
        for path in found {
            match files.kind(&path) {
                FileKind::File => out.push(path),
                FileKind::Missing | FileKind::Dir => {}
                FileKind::Other => return Err(Failed::Unreadable),
            }
        }
        Ok(out)
    }
}
