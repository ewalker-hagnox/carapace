use std::collections::{BTreeSet, HashMap, HashSet};

use super::plan::{Jump, Plan, PlannedAuth, PlannedHost};
use crate::config::model::{AuthMethod, Collection};
use crate::config::{
    AddedHosts, ConfigError, ConfigStore, Host, HostInput, NewHost, NewHosts, NewJump, TunnelInput,
};

/// How hosts without `IdentityFile` sign in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoKey {
    #[default]
    Agent,
    /// [`Plan::default_key`]; the agent when there is none.
    DefaultKey,
}

#[derive(Debug, Clone, Default)]
pub struct ApplyOptions {
    pub no_key: NoKey,
    /// Put the hosts in a new collection with this name, numbered when it is taken.
    pub collection: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub collection: Option<Collection>,
    pub hosts: Vec<Host>,
    pub tunnels: usize,
}

/// Creates [`Plan::closure`] of `selected` in one write, or nothing: no variable, no secret, no
/// key entry. Fails with [`ConfigError::Changed`] when an existing jump host connects elsewhere
/// since the plan was made. An empty selection writes nothing.
pub fn apply(
    store: &ConfigStore,
    plan: &Plan,
    selected: &BTreeSet<usize>,
    options: &ApplyOptions,
) -> Result<Applied, ConfigError> {
    let indices = plan.closure(selected);
    if indices.is_empty() {
        return Ok(Applied {
            collection: None,
            hosts: Vec::new(),
            tunnels: 0,
        });
    }
    let position: HashMap<usize, usize> =
        indices.iter().enumerate().map(|(n, &i)| (i, n)).collect();
    let mut batch = NewHosts {
        collection: options.collection.clone(),
        ..NewHosts::default()
    };
    let mut relied = HashSet::new();
    for &i in &indices {
        let host = &plan.hosts[i];
        let jump = match &host.jump {
            None => None,
            Some(Jump::Existing(id)) => {
                let known = plan.existing.get(id).ok_or(ConfigError::NotFound("host"))?;
                if relied.insert(id) {
                    batch.relies_on.extend(known.iter().cloned());
                }
                Some(NewJump::Existing(id.clone()))
            }
            Some(Jump::Planned(j)) => {
                let n = position.get(j).ok_or(ConfigError::NotFound("host"))?;
                Some(NewJump::New(*n))
            }
        };
        batch.hosts.push(NewHost {
            input: input(host, plan, options.no_key),
            jump,
            tunnels: host
                .tunnels
                .iter()
                .map(|t| TunnelInput {
                    id: None,
                    label: None,
                    local_port: t.local_port,
                    remote_host: escape(&t.remote_host),
                    remote_port: t.remote_port.to_string(),
                    start_at_connect: false,
                })
                .collect(),
        });
    }
    let AddedHosts { collection, hosts } = store.add_hosts(
        plan.target.project_id.as_deref(),
        plan.target.parent_id.as_deref(),
        &batch,
    )?;
    Ok(Applied {
        collection,
        tunnels: hosts.iter().map(|h| h.tunnels.len()).sum(),
        hosts,
    })
}

/// A value of the file as a template that means exactly that value.
pub(super) fn escape(value: &str) -> String {
    value.replace('$', "$$")
}

fn input(host: &PlannedHost, plan: &Plan, no_key: NoKey) -> HostInput {
    let key = |path: &str| AuthMethod::Key {
        key_path: escape(path),
        passphrase: None,
    };
    let auth = match (&host.auth, no_key, &plan.default_key) {
        (PlannedAuth::Key { path }, _, _) => key(path),
        (PlannedAuth::NoKey, NoKey::DefaultKey, Some(path)) => key(path),
        (PlannedAuth::NoKey | PlannedAuth::Agent, _, _) => AuthMethod::Agent,
        (PlannedAuth::Password, _, _) => AuthMethod::Password { password: None },
    };
    HostInput {
        name: host.name.clone(),
        hostname: escape(&host.hostname),
        port: host.port.to_string(),
        username: escape(&host.user),
        auth,
        jump_host_id: None,
    }
}
