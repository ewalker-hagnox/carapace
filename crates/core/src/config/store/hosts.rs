//! Creating several linked hosts in one write.

use std::collections::HashSet;

use super::super::jump;
use super::super::model::{Collection, Host, HostInput, Node, Tunnel, TunnelInput};
use super::super::validate::{self, MAX_DEPTH, MAX_NODES};
use super::nodes::{Names, location_depth, too_deep, too_many_nodes};
use super::{ConfigError, ConfigStore, new_id};

#[derive(Debug, Clone)]
pub(crate) enum NewJump {
    /// Another host of the batch, by index.
    New(usize),
    Existing(String),
}

/// `input.jump_host_id` is not read: `jump` says it.
#[derive(Debug, Clone)]
pub(crate) struct NewHost {
    pub(crate) input: HostInput,
    pub(crate) jump: Option<NewJump>,
    pub(crate) tunnels: Vec<TunnelInput>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct NewHosts {
    /// Put the hosts in a new collection with this name.
    pub(crate) collection: Option<String>,
    pub(crate) hosts: Vec<NewHost>,
    /// Saved hosts the batch connects through, as the caller knew them. If one connects
    /// elsewhere now, nothing is written.
    pub(crate) relies_on: Vec<Host>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AddedHosts {
    pub(crate) collection: Option<Collection>,
    pub(crate) hosts: Vec<Host>,
}

fn connects_the_same(a: &Host, b: &Host) -> bool {
    a.project_id == b.project_id
        && a.hostname == b.hostname
        && a.port == b.port
        && a.username == b.username
        && a.jump_host_id == b.jump_host_id
}

impl ConfigStore {
    /// Creates every host of `batch` under the location, or nothing. A name a sibling already
    /// has gets a ` (2)`, ` (3)`... suffix.
    pub(crate) fn add_hosts(
        &self,
        project_id: Option<&str>,
        parent_id: Option<&str>,
        batch: &NewHosts,
    ) -> Result<AddedHosts, ConfigError> {
        let mut checked = Vec::with_capacity(batch.hosts.len());
        for new in &batch.hosts {
            checked.push((
                validate::host(&new.input)?,
                validate::tunnels(&new.tunnels)?,
            ));
        }
        let collection = batch
            .collection
            .as_deref()
            .map(validate::name)
            .transpose()?;
        self.mutate(|cfg| {
            let depth = location_depth(cfg, project_id, parent_id)?;
            if depth + usize::from(collection.is_some()) > MAX_DEPTH {
                return Err(too_deep());
            }
            let total = batch.hosts.len() + usize::from(collection.is_some());
            if cfg.nodes.len() + total > MAX_NODES {
                return Err(too_many_nodes());
            }
            for known in &batch.relies_on {
                if !cfg
                    .host(&known.id)
                    .is_some_and(|h| connects_the_same(h, known))
                {
                    return Err(ConfigError::Changed);
                }
            }
            let mut names = Names::default();
            let mut collections = Names::default();
            for n in &cfg.nodes {
                if n.project_id() == project_id && n.parent_id() == parent_id {
                    match n {
                        Node::Collection(c) => collections.take(&c.name),
                        Node::Host(h) if collection.is_none() => names.take(&h.name),
                        _ => {}
                    }
                }
            }
            let collection = collection.map(|name| Collection {
                id: new_id(),
                name: collections.claim_numbered(&name),
                project_id: project_id.map(str::to_owned),
                parent_id: parent_id.map(str::to_owned),
            });
            let parent = collection
                .as_ref()
                .map(|c| c.id.clone())
                .or_else(|| parent_id.map(str::to_owned));
            let ids: Vec<String> = batch.hosts.iter().map(|_| new_id()).collect();
            let mut hosts = Vec::with_capacity(ids.len());
            for ((new, (v, tunnels)), id) in batch.hosts.iter().zip(checked).zip(&ids) {
                let jump_host_id = match &new.jump {
                    None => None,
                    Some(NewJump::Existing(id)) => Some(id.clone()),
                    Some(NewJump::New(i)) => {
                        Some(ids.get(*i).ok_or(ConfigError::NotFound("host"))?.clone())
                    }
                };
                hosts.push(Host {
                    id: id.clone(),
                    name: names.claim_numbered(&v.name),
                    project_id: project_id.map(str::to_owned),
                    parent_id: parent.clone(),
                    hostname: v.hostname,
                    port: v.port,
                    username: v.username,
                    auth: v.auth,
                    jump_host_id,
                    tunnels: tunnels
                        .into_iter()
                        .map(|t| Tunnel {
                            id: new_id(),
                            label: t.label,
                            local_port: t.local_port,
                            remote_host: t.remote_host,
                            remote_port: t.remote_port,
                            start_at_connect: t.start_at_connect,
                        })
                        .collect(),
                });
            }
            cfg.nodes.extend(collection.clone().map(Node::Collection));
            cfg.nodes.extend(hosts.iter().cloned().map(Node::Host));
            let created: HashSet<&str> = ids.iter().map(String::as_str).collect();
            jump::validate_all(cfg, |h| created.contains(h.id.as_str()))?;
            Ok(AddedHosts { collection, hosts })
        })
    }
}

#[cfg(test)]
mod tests;
