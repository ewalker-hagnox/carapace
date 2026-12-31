//! What the user picked in the preview, and what follows from it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use carapace_core::ssh_config::{ApplyOptions, NoKey, Plan, PlannedHost, Reason};

use crate::i18n::t;

/// What the right side of a row says. The rest is in the notes.
#[derive(Debug, PartialEq, Eq)]
pub enum Status<'a> {
    Ready,
    /// Imported, with this many differences from `ssh`.
    Check(usize),
    Exists,
    /// Checked and locked: this selected host connects through it. With its own differences
    /// from `ssh`.
    NeededBy(&'a str, usize),
    Refused(&'a Reason),
}

pub struct Choice {
    pub plan: Arc<Plan>,
    /// The user's own choice; locked jump hosts are not added to it.
    selected: BTreeSet<usize>,
    /// Each jump host the selection needs, with the first host that needs it.
    needed: BTreeMap<usize, usize>,
    created: BTreeSet<usize>,
    names: BTreeMap<usize, String>,
    /// `None` until the user touches the checkbox: on for two hosts or more.
    collection: Option<bool>,
    pub no_key: NoKey,
}

impl Choice {
    pub fn new(plan: Plan) -> Self {
        let selected = plan.default_selection();
        let mut out = Self {
            plan: Arc::new(plan),
            selected,
            needed: BTreeMap::new(),
            created: BTreeSet::new(),
            names: BTreeMap::new(),
            collection: None,
            no_key: NoKey::Agent,
        };
        out.refresh();
        out
    }

    /// The same choices on a plan made again from the same file. A host may have moved: a jump
    /// host that now exists in the target scope has no row any more.
    pub fn carried_to(&self, plan: Plan) -> Self {
        let before: BTreeMap<&str, usize> = self
            .plan
            .hosts
            .iter()
            .enumerate()
            .map(|(i, h)| (h.name.as_str(), i))
            .collect();
        let fresh = plan.default_selection();
        let selected = plan
            .hosts
            .iter()
            .enumerate()
            .filter(|(i, h)| {
                h.importable()
                    && match before.get(h.name.as_str()) {
                        Some(old) => self.selected.contains(old),
                        None => fresh.contains(i),
                    }
            })
            .map(|(i, _)| i)
            .collect();
        let mut out = Self {
            selected,
            collection: self.collection,
            no_key: self.no_key,
            ..Self::new(plan)
        };
        out.refresh();
        out
    }

    fn refresh(&mut self) {
        self.needed.clear();
        for &host in &self.selected {
            for jump in self.plan.required(&BTreeSet::from([host])) {
                self.needed.entry(jump).or_insert(host);
            }
        }
        self.created = self.plan.closure(&self.selected);
        self.names = self.plan.names(&self.selected, self.collection());
    }

    /// How many hosts the import creates.
    pub fn count(&self) -> usize {
        self.created.len()
    }

    pub fn is_checked(&self, index: usize) -> bool {
        self.created.contains(&index)
    }

    pub fn is_locked(&self, index: usize) -> bool {
        self.needed.contains_key(&index)
    }

    /// Whether the user can change the row.
    pub fn can_toggle(&self, index: usize) -> bool {
        self.plan
            .hosts
            .get(index)
            .is_some_and(PlannedHost::importable)
            && !self.is_locked(index)
    }

    pub fn toggle(&mut self, index: usize) {
        if !self.can_toggle(index) {
            return;
        }
        if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
        self.refresh();
    }

    /// The rows **Select all** checks: not the hosts already here, nor a jump host that nothing
    /// selected needs.
    fn candidates(&self, shown: &[usize]) -> impl Iterator<Item = usize> {
        shown.iter().copied().filter(|&i| {
            let host = &self.plan.hosts[i];
            host.importable() && !host.exists && !host.helper
        })
    }

    /// The state of **Select all** over the rows shown: `None` when mixed. The second value is
    /// whether it has any row to act on.
    pub fn all(&self, shown: &[usize]) -> (Option<bool>, bool) {
        let (mut on, mut off) = (0, 0);
        for i in self.candidates(shown) {
            match self.is_checked(i) {
                true => on += 1,
                false => off += 1,
            }
        }
        let state = match (on, off) {
            (0, _) => Some(false),
            (_, 0) => Some(true),
            _ => None,
        };
        (state, on + off > 0)
    }

    pub fn set_all(&mut self, shown: &[usize], on: bool) {
        if on {
            let add: Vec<usize> = self.candidates(shown).collect();
            self.selected.extend(add);
        } else {
            for i in shown {
                self.selected.remove(i);
            }
        }
        self.refresh();
    }

    pub fn collection(&self) -> bool {
        self.collection.unwrap_or(self.created.len() >= 2)
    }

    pub fn set_collection(&mut self, on: bool) {
        self.collection = Some(on);
        self.refresh();
    }

    pub fn collection_name(&self) -> String {
        self.plan
            .collection_name(&t("sshImport.collectionName", "SSH config"))
    }

    pub fn asks_for_key(&self) -> bool {
        self.plan.asks_for_key(&self.selected)
    }

    /// The name the host gets when it is not the one of the file.
    pub fn renamed(&self, index: usize) -> Option<&str> {
        self.names
            .get(&index)
            .map(String::as_str)
            .filter(|name| *name != self.plan.hosts[index].name.trim())
    }

    pub fn status(&self, index: usize) -> Status<'_> {
        let host = &self.plan.hosts[index];
        if let Some(refusal) = &host.refusal {
            return Status::Refused(&refusal.reason);
        }
        let differences = host.notes.len() + usize::from(self.renamed(index).is_some());
        if let Some(by) = self.needed.get(&index) {
            return Status::NeededBy(&self.plan.hosts[*by].name, differences);
        }
        if host.exists {
            return Status::Exists;
        }
        match differences {
            0 => Status::Ready,
            n => Status::Check(n),
        }
    }

    /// Nothing is selected because there is nothing new to import.
    pub fn nothing_new(&self) -> bool {
        self.created.is_empty()
            && self.plan.hosts.iter().any(|h| h.exists)
            && self
                .plan
                .hosts
                .iter()
                .all(|h| h.exists || h.helper || !h.importable())
    }

    /// The rows matching `query` (name, alias, hostname, user), in file order.
    pub fn matching(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let hit = |text: &str| text.to_lowercase().contains(&query);
        self.plan
            .hosts
            .iter()
            .enumerate()
            .filter(|(_, h)| {
                query.is_empty()
                    || hit(&h.name)
                    || hit(&h.hostname)
                    || hit(&h.user)
                    || h.also.iter().any(|a| hit(a))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The hosts to create and how, for the core.
    pub fn order(&self) -> (Arc<Plan>, BTreeSet<usize>, ApplyOptions) {
        (
            self.plan.clone(),
            self.selected.clone(),
            ApplyOptions {
                no_key: self.no_key,
                collection: self.collection().then(|| self.collection_name()),
            },
        )
    }
}
