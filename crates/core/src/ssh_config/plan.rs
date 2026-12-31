//! The hosts a config gives: one per alias, plus the jump hosts it names without an alias.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::eval::{self, Context, Given, Resolved, Settings};
use super::machine::Machine;
use super::read::{BadLines, Parsed, ReadError, SystemFile};
use super::syntax::Hop;
use super::work::{Cancel, Work};
use super::{Field, Note, NoteKind, Place, Reason, Refusal, is_hidden, visible};
use crate::config::jump::{MAX_JUMPS, Routes};
use crate::config::{ConfigFile, Host, Names, Node};
use crate::vars::{self, Segment};

const MAX_NAME_CHARS: usize = 100;
/// Jump hosts of jump hosts followed before giving up; far above what a route may hold, so a
/// loop is reported as a loop.
const MAX_NESTING: usize = 64;
const DEFAULT_KEYS: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// Where the hosts go: `None`, `None` is the root of Home.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlannedAuth {
    /// No `IdentityFile`: [`super::NoKey`] decides.
    NoKey,
    Agent,
    Key {
        path: String,
    },
    /// Asked on connect.
    Password,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTunnel {
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jump {
    /// Another host of the plan, by index.
    Planned(usize),
    /// A host already in the target scope, by id.
    Existing(String),
}

/// A row of the preview. Values are literal, not templates; the address is empty when the host
/// is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedHost {
    pub name: String,
    /// Other aliases of the same `Host` line that give the same host.
    pub also: Vec<String>,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub auth: PlannedAuth,
    pub tunnels: Vec<PlannedTunnel>,
    pub jump: Option<Jump>,
    /// The names of all its jump hosts, in connect order.
    pub via: Vec<String>,
    /// Only here because another host needs it as jump host; not an alias of the file.
    pub helper: bool,
    pub notes: Vec<Note>,
    /// The target scope has a host with the same address and route.
    pub exists: bool,
    pub refusal: Option<Refusal>,
    /// The `Host` line that names it.
    pub place: Option<Place>,
}

impl PlannedHost {
    pub fn importable(&self) -> bool {
        self.refusal.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    /// In file order, a helper just before the first host that needs it.
    pub hosts: Vec<PlannedHost>,
    pub source: String,
    pub system: Option<SystemFile>,
    pub included_files: usize,
    pub never_applied: Vec<&'static str>,
    pub bad_lines: Vec<BadLines>,
    pub bad_lines_more: usize,
    /// The key file `ssh` would try for a host without `IdentityFile`, if there is one.
    pub default_key: Option<String>,
    pub target: Target,
    host_names: Vec<String>,
    collection_names: Vec<String>,
    /// The hosts of [`Jump::Existing`] with their jump hosts, as they were.
    pub(super) existing: HashMap<String, Vec<Host>>,
}

impl Plan {
    /// Every host of the file that can be imported and is not there yet. Helpers are left out:
    /// [`Self::required`] adds them.
    pub fn default_selection(&self) -> BTreeSet<usize> {
        self.indices(|h| h.importable() && !h.exists && !h.helper)
    }

    fn indices(&self, keep: impl Fn(&PlannedHost) -> bool) -> BTreeSet<usize> {
        let hosts = self.hosts.iter().enumerate();
        hosts.filter(|(_, h)| keep(h)).map(|(i, _)| i).collect()
    }

    /// The planned jump hosts the selection cannot do without, whether selected or not.
    pub fn required(&self, selected: &BTreeSet<usize>) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        for &i in selected {
            let mut next = self.jump(i);
            while let Some(j) = next.filter(|j| out.insert(*j)) {
                next = self.jump(j);
            }
        }
        out
    }

    fn jump(&self, index: usize) -> Option<usize> {
        match self.hosts.get(index)?.jump {
            Some(Jump::Planned(j)) => Some(j),
            _ => None,
        }
    }

    /// The first selected host that connects through `index`, directly or not.
    pub fn needed_by(&self, index: usize, selected: &BTreeSet<usize>) -> Option<usize> {
        selected
            .iter()
            .copied()
            .find(|&i| i != index && self.required(&BTreeSet::from([i])).contains(&index))
    }

    /// What an import of `selected` creates: the hosts that can be, and their jump hosts.
    pub fn closure(&self, selected: &BTreeSet<usize>) -> BTreeSet<usize> {
        let known = |i: &&usize| self.hosts.get(**i).is_some_and(PlannedHost::importable);
        let mut out: BTreeSet<usize> = selected.iter().filter(known).copied().collect();
        out.extend(self.required(&out));
        out
    }

    /// Whether the import has a host the choice between agent and key file applies to.
    pub fn asks_for_key(&self, selected: &BTreeSet<usize>) -> bool {
        self.default_key.is_some()
            && self
                .closure(selected)
                .iter()
                .any(|&i| self.hosts[i].auth == PlannedAuth::NoKey)
    }

    /// The name each host of [`Self::closure`] gets; it differs from the planned one when a
    /// sibling has it.
    pub fn names(&self, selected: &BTreeSet<usize>, collection: bool) -> BTreeMap<usize, String> {
        let mut names = Names::default();
        if !collection {
            self.host_names.iter().for_each(|n| names.take(n));
        }
        self.closure(selected)
            .into_iter()
            .map(|i| (i, names.claim_numbered(self.hosts[i].name.trim())))
            .collect()
    }

    /// `base`, or `base (2)`... when the target has a collection with that name.
    pub fn collection_name(&self, base: &str) -> String {
        let mut names = Names::default();
        self.collection_names.iter().for_each(|n| names.take(n));
        names.claim_numbered(base.trim())
    }
}

/// User, lower-case hostname and port.
type Address = (String, String, u16);

/// The hosts of the target scope whose address is written without variables.
struct Scope<'a> {
    /// By addresses from the first jump host to the host itself.
    routes: HashMap<Vec<Address>, &'a Host>,
    addresses: HashSet<Address>,
    all: Routes<'a>,
}

fn literal(template: &str) -> Option<String> {
    let segments = vars::parse(template).ok()?;
    segments
        .iter()
        .map(|s| match s {
            Segment::Literal(l) => Some(l.as_str()),
            Segment::Reference(_) => None,
        })
        .collect()
}

fn address(host: &Host) -> Option<Address> {
    Some((
        literal(&host.username)?,
        literal(&host.hostname)?.to_ascii_lowercase(),
        literal(&host.port)?.parse().ok()?,
    ))
}

impl<'a> Scope<'a> {
    fn of(config: &'a ConfigFile, project_id: Option<&str>) -> Self {
        let mut out = Self {
            routes: HashMap::new(),
            addresses: HashSet::new(),
            all: Routes::of(config),
        };
        let hosts = config.nodes.iter().filter_map(Node::as_host);
        for host in hosts.filter(|h| h.project_id.as_deref() == project_id) {
            let Some(own) = address(host) else { continue };
            out.addresses.insert(own);
            let Ok(jumps) = out.all.jumps(host) else {
                continue;
            };
            let route = jumps.into_iter().chain([host]).map(address).collect();
            if let Some(route) = route {
                out.routes.entry(route).or_insert(host);
            }
        }
        out
    }

    fn with_jumps(&self, host: &'a Host) -> Vec<Host> {
        let jumps = self.all.jumps(host).unwrap_or_default();
        jumps.into_iter().chain([host]).cloned().collect()
    }
}

/// A host name as `ssh` would be given it, with the user and port written next to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    host: String,
    given: Given,
}

struct Entry {
    name: String,
    settings: Settings,
    notes: Vec<Note>,
    jump: Option<usize>,
    /// How many jump hosts its route holds.
    jumps: usize,
    helper: bool,
}

struct Planner<'a> {
    parsed: &'a Parsed,
    context: &'a Context<'a>,
    /// Alias to the alias that stands for it (itself, unless two gave the same host).
    aliases: HashMap<&'a str, &'a str>,
    resolved: HashMap<Key, Rc<Resolved>>,
    known: HashMap<Key, Result<usize, Refusal>>,
    /// The copy of a host reached through another jump host than its own.
    copies: HashMap<(usize, usize), usize>,
    names: HashSet<String>,
    entries: Vec<Entry>,
    /// The hosts whose route is being worked out.
    walking: Vec<String>,
}

fn shorten(name: String) -> String {
    match name.char_indices().nth(MAX_NAME_CHARS) {
        Some((end, _)) => name[..end].to_owned(),
        None => name,
    }
}

fn refusal(reason: Reason) -> Refusal {
    Refusal {
        reason,
        place: None,
    }
}

impl<'a> Planner<'a> {
    fn resolve(&mut self, key: &Key) -> Rc<Resolved> {
        if let Some(found) = self.resolved.get(key) {
            return found.clone();
        }
        let found = Rc::new(eval::resolve(
            self.parsed,
            &key.host,
            &key.given,
            self.context,
        ));
        self.resolved.insert(key.clone(), found.clone());
        found
    }

    fn plain(&self, host: &str) -> Key {
        let host = self.aliases.get(host).copied().unwrap_or(host);
        Key {
            host: host.to_owned(),
            given: Given::default(),
        }
    }

    /// A hop that writes the user or port the name has anyway is that very host.
    fn key(&mut self, hop: &Hop) -> Key {
        let mut key = self.plain(&hop.host);
        let mut given = Given {
            user: hop.user.clone(),
            port: hop.port,
        };
        if let Ok(own) = &self.resolve(&key).settings {
            given.user = given.user.filter(|u| *u != own.user);
            given.port = given.port.filter(|p| *p != own.port);
        }
        key.given = given;
        key
    }

    fn helper_name(&mut self, host: &str, settings: &Settings) -> String {
        let plain = shorten(host.to_owned());
        if self.names.insert(plain.to_lowercase()) {
            return plain;
        }
        let host = match host.contains(':') {
            true => format!("[{host}]"),
            false => host.to_owned(),
        };
        let full = shorten(format!("{}@{host}:{}", settings.user, settings.port));
        self.names.insert(full.to_lowercase());
        full
    }

    /// The entry for a host with the route its own settings give.
    fn own(&mut self, key: &Key) -> Result<usize, Refusal> {
        if let Some(known) = self.known.get(key) {
            return known.clone();
        }
        if self.walking.contains(&key.host) {
            return Err(refusal(Reason::Loop));
        }
        if self.walking.len() >= MAX_NESTING {
            return Err(refusal(Reason::TooManyJumps));
        }
        self.walking.push(key.host.clone());
        let result = self.build(key);
        self.walking.pop();
        self.known.insert(key.clone(), result.clone());
        result
    }

    fn build(&mut self, key: &Key) -> Result<usize, Refusal> {
        let helper = key.given != Given::default() || !self.aliases.contains_key(&*key.host);
        if key.host.contains(is_hidden) || (!helper && !valid_name(&key.host)) {
            return Err(refusal(Reason::Invalid { field: Field::Name }));
        }
        let resolved = self.resolve(key);
        let mut settings = resolved.settings.clone()?;
        let jump = self.route(&settings.hops)?;
        let mut notes = resolved.notes.clone();
        if helper {
            clear_forwards(&mut settings, &mut notes);
        }
        let name = match helper {
            true => self.helper_name(&key.host, &settings),
            false => key.host.clone(),
        };
        self.add(Entry {
            name,
            settings,
            notes,
            jump,
            jumps: 0,
            helper,
        })
    }

    fn add(&mut self, mut entry: Entry) -> Result<usize, Refusal> {
        entry.jumps = entry.jump.map_or(0, |j| self.entries[j].jumps + 1);
        if entry.jumps > MAX_JUMPS {
            return Err(refusal(Reason::TooManyJumps));
        }
        self.entries.push(entry);
        Ok(self.entries.len() - 1)
    }

    /// The last jump host of `a,b,c`: `a` keeps its own route, `b` is reached through `a`, `c`
    /// through `b`.
    fn route(&mut self, hops: &[Hop]) -> Result<Option<usize>, Refusal> {
        let mut last = None;
        for hop in hops {
            let key = self.key(hop);
            let own = self.own(&key).map_err(|e| match e.reason {
                Reason::Loop | Reason::TooManyJumps => e,
                _ => refusal(Reason::Jump {
                    name: visible(&hop.host),
                }),
            })?;
            last = Some(match last {
                Some(previous) if self.entries[own].jump != Some(previous) => {
                    self.copy(own, previous)?
                }
                _ => own,
            });
        }
        Ok(last)
    }

    fn copy(&mut self, of: usize, via: usize) -> Result<usize, Refusal> {
        if let Some(known) = self.copies.get(&(of, via)) {
            return Ok(*known);
        }
        let original = &self.entries[of];
        let name = format!("{} via {}", original.name, self.entries[via].name);
        let mut settings = original.settings.clone();
        let mut notes = original.notes.clone();
        clear_forwards(&mut settings, &mut notes);
        let copy = self.add(Entry {
            name: shorten(name),
            settings,
            notes,
            jump: Some(via),
            jumps: 0,
            helper: true,
        })?;
        self.copies.insert((of, via), copy);
        Ok(copy)
    }

    /// The jump hosts of an entry, nearest first.
    fn jumps(&self, entry: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.entries[entry].jump, |&j| self.entries[j].jump)
    }

    fn addresses(&self, entry: usize) -> Vec<Address> {
        let mut out: Vec<Address> = std::iter::once(entry)
            .chain(self.jumps(entry))
            .map(|i| {
                let s = &self.entries[i].settings;
                (s.user.clone(), s.hostname.clone(), s.port)
            })
            .collect();
        out.reverse();
        out
    }
}

/// `ssh` opens no forward on a jump host.
fn clear_forwards(settings: &mut Settings, notes: &mut Vec<Note>) {
    settings.tunnels.clear();
    notes.retain(|n| {
        !matches!(
            n.kind,
            NoteKind::Tunnel
                | NoteKind::Ignored {
                    keyword: "LocalForward" | "RemoteForward" | "DynamicForward" | "RemoteCommand"
                }
        )
    });
}

fn valid_name(name: &str) -> bool {
    let len = name.trim().chars().count();
    (1..=MAX_NAME_CHARS).contains(&len) && !name.contains(is_hidden)
}

/// The hosts of `parsed` for `target`, compared with what `config` holds. Checks which key files
/// exist: blocking. Fails when `cancel` is set, or with a [`super::Limit`] when the config needs
/// too much work.
pub fn plan(
    parsed: &Parsed,
    config: &ConfigFile,
    target: Target,
    machine: &Machine<'_>,
    cancel: &Cancel,
) -> Result<Plan, ReadError> {
    let work = Work::new(cancel);
    let context = Context::new(machine, &work);
    let mut planner = Planner {
        parsed,
        context: &context,
        aliases: parsed
            .aliases
            .iter()
            .map(|a| (&*a.name, &*a.name))
            .collect(),
        resolved: HashMap::new(),
        known: HashMap::new(),
        copies: HashMap::new(),
        names: parsed
            .aliases
            .iter()
            .map(|a| a.name.to_lowercase())
            .collect(),
        entries: Vec::new(),
        walking: Vec::new(),
    };
    let rows = merge(&mut planner);
    let scope = Scope::of(config, target.project_id.as_deref());
    let mut existing = HashMap::new();
    let built: Vec<Result<usize, Refusal>> = rows
        .iter()
        .map(|row| {
            let key = planner.plain(row.name);
            planner.own(&key)
        })
        .collect();
    work.check()?;

    let matched: Vec<Option<&Host>> = (0..planner.entries.len())
        .map(|i| scope.routes.get(&planner.addresses(i)).copied())
        .collect();
    let mut order: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    let mut index: HashMap<usize, usize> = HashMap::new();
    for (row, entry) in built.iter().enumerate() {
        let Ok(entry) = *entry else {
            order.push((Some(row), None));
            continue;
        };
        let mut helpers: Vec<usize> = planner
            .jumps(entry)
            // What an existing jump host is reached through is there too.
            .take_while(|&j| matched[j].is_none())
            .filter(|&j| planner.entries[j].helper)
            .collect();
        helpers.reverse();
        for j in helpers {
            index.entry(j).or_insert_with(|| {
                order.push((None, Some(j)));
                order.len() - 1
            });
        }
        index.insert(entry, order.len());
        order.push((Some(row), Some(entry)));
    }

    let mut hosts = Vec::with_capacity(order.len());
    for (row, entry) in order {
        let row_of = row.map(|r| &rows[r]);
        let Some(entry) = entry else {
            let refused = row.and_then(|r| built[r].clone().err());
            hosts.push(refused_host(row_of, refused));
            continue;
        };
        let e = &planner.entries[entry];
        let mut notes = e.notes.clone();
        let own = planner.addresses(entry).pop();
        if matched[entry].is_none() && own.is_some_and(|a| scope.addresses.contains(&a)) {
            notes.push(Note {
                kind: NoteKind::SameAddress,
                place: None,
            });
        }
        let jump = e.jump.and_then(|j| match matched[j] {
            Some(host) => {
                existing
                    .entry(host.id.clone())
                    .or_insert_with(|| scope.with_jumps(host));
                Some(Jump::Existing(host.id.clone()))
            }
            None => index.get(&j).copied().map(Jump::Planned),
        });
        let mut via: Vec<String> = planner
            .jumps(entry)
            .map(|j| match matched[j] {
                Some(host) => host.name.clone(),
                None => planner.entries[j].name.clone(),
            })
            .collect();
        via.reverse();
        let s = e.settings.clone();
        hosts.push(PlannedHost {
            name: e.name.clone(),
            also: row_of.map(|r| r.also.clone()).unwrap_or_default(),
            hostname: s.hostname,
            user: s.user,
            port: s.port,
            auth: s.auth,
            tunnels: s.tunnels,
            // A route that lost its jump host is refused, never direct.
            refusal: (e.jump.is_some() && jump.is_none()).then(|| refusal(Reason::Loop)),
            jump,
            via,
            helper: e.helper,
            notes,
            exists: matched[entry].is_some(),
            place: row_of.map(|r| r.place.clone()),
        });
    }

    let (bad_lines, bad_lines_more) = parsed.bad_lines();
    let siblings = |collections: bool| -> Vec<String> {
        let here = config.nodes.iter().filter(|n| {
            n.project_id() == target.project_id.as_deref()
                && n.parent_id() == target.parent_id.as_deref()
        });
        here.filter(|n| match collections {
            true => n.is_collection(),
            false => n.as_host().is_some(),
        })
        .map(|n| n.name().to_owned())
        .collect()
    };
    let default_key = DEFAULT_KEYS
        .iter()
        .map(|name| format!("~/.ssh/{name}"))
        .find(|p| context.is_file(p));
    work.check()?;
    Ok(Plan {
        hosts,
        system: parsed.system().cloned(),
        source: parsed.source().to_owned(),
        included_files: parsed.included_files(),
        never_applied: parsed.never_applied().to_vec(),
        bad_lines,
        bad_lines_more,
        default_key,
        host_names: siblings(false),
        collection_names: siblings(true),
        existing,
        target,
    })
}

fn refused_host(row: Option<&Row<'_>>, refusal: Option<Refusal>) -> PlannedHost {
    PlannedHost {
        name: row
            .map(|r| visible(&shorten(r.name.to_owned())))
            .unwrap_or_default(),
        also: Vec::new(),
        hostname: String::new(),
        user: String::new(),
        port: 0,
        auth: PlannedAuth::NoKey,
        tunnels: Vec::new(),
        jump: None,
        via: Vec::new(),
        helper: false,
        notes: Vec::new(),
        exists: false,
        refusal,
        place: row.map(|r| r.place.clone()),
    }
}

struct Row<'a> {
    name: &'a str,
    also: Vec<String>,
    place: Place,
}

/// The steps to compare a host with another one.
fn weight(host: &Resolved) -> usize {
    let settings = host.settings.as_ref();
    1 + host.notes.len() + settings.map_or(0, |s| s.tunnels.len() + s.hops.len())
}

/// The aliases that a block really names, those of one line with the same result as one row.
/// Stops with [`Work`], whose check comes after.
fn merge<'a>(planner: &mut Planner<'a>) -> Vec<Row<'a>> {
    let parsed = planner.parsed;
    let mut rows: Vec<Row<'a>> = Vec::new();
    let mut line: Vec<(usize, Rc<Resolved>)> = Vec::new();
    let mut last = None;
    for alias in &parsed.aliases {
        if last != Some(alias.at) {
            line.clear();
            last = Some(alias.at);
        }
        let key = Key {
            host: alias.name.clone(),
            given: Given::default(),
        };
        if !valid_name(&alias.name) {
            rows.push(Row {
                name: &alias.name,
                also: Vec::new(),
                place: parsed.place(alias.at),
            });
            continue;
        }
        let found = planner.resolve(&key);
        if !found.named {
            planner.aliases.remove(&*alias.name);
            continue;
        }
        let work = planner.context.work;
        if !work.spend(1) {
            return rows;
        }
        let same = line.iter().find(|(_, other)| {
            work.spend(weight(other))
                && found.fixed_address
                && matches!((&found.settings, &other.settings), (Ok(a), Ok(b)) if a == b)
                && found.notes == other.notes
        });
        if let Some((row, _)) = same {
            planner.aliases.insert(&alias.name, rows[*row].name);
            rows[*row].also.push(alias.name.clone());
            continue;
        }
        if found.fixed_address {
            line.push((rows.len(), found));
        }
        rows.push(Row {
            name: &alias.name,
            also: Vec::new(),
            place: parsed.place(alias.at),
        });
    }
    rows
}
