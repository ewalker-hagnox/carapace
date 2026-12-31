use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::*;
use crate::config::model::AuthMethod;
use crate::config::{ConfigError, ConfigFile, ConfigStore, Host, HostInput};

mod blocks;
mod bounds;
mod includes;
mod routes;
mod ssh_g;
mod system;
mod values;
mod writing;

/// A home directory holding `.ssh/config`.
struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new(config: &str) -> Self {
        let home = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        home.file(".ssh/config", config);
        home
    }

    fn path(&self) -> PathBuf {
        crate::fsutil::canonical(self.dir.path()).unwrap()
    }

    fn file(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn machine(&self) -> Machine<'static> {
        Machine {
            home: self.path(),
            user: "me".into(),
            system_config: None,
            files: &Disk,
        }
    }

    fn read(&self) -> Result<Parsed, ReadError> {
        read(&Source::Default, &self.machine(), &Cancel::default())
    }

    fn plan_in(&self, config: &ConfigFile, target: Target) -> Plan {
        let (parsed, machine) = (self.read().unwrap(), self.machine());
        plan(&parsed, config, target, &machine, &Cancel::default()).unwrap()
    }

    fn plan(&self) -> Plan {
        self.plan_in(&ConfigFile::default(), Target::default())
    }
}

fn plan_of(config: &str) -> Plan {
    Home::new(config).plan()
}

fn names(plan: &Plan) -> Vec<&str> {
    plan.hosts.iter().map(|h| h.name.as_str()).collect()
}

fn host<'a>(plan: &'a Plan, name: &str) -> &'a PlannedHost {
    plan.hosts
        .iter()
        .find(|h| h.name == name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", names(plan)))
}

/// `user@host:port` of an importable host.
fn address(plan: &Plan, name: &str) -> String {
    let h = host(plan, name);
    assert_eq!(h.refusal, None, "{name}");
    format!("{}@{}:{}", h.user, h.hostname, h.port)
}

fn reason(plan: &Plan, name: &str) -> Reason {
    let h = host(plan, name);
    let refusal = h.refusal.clone();
    refusal
        .unwrap_or_else(|| panic!("{name} is importable"))
        .reason
}

fn unsupported(keyword: &'static str) -> Reason {
    Reason::Unsupported { keyword }
}

/// The keywords noted as ignored.
fn ignored(h: &PlannedHost) -> Vec<&'static str> {
    h.notes
        .iter()
        .filter_map(|n| match n.kind {
            NoteKind::Ignored { keyword } => Some(keyword),
            _ => None,
        })
        .collect()
}

fn tunnel_notes(h: &PlannedHost) -> Vec<usize> {
    h.notes
        .iter()
        .filter(|n| n.kind == NoteKind::Tunnel)
        .map(|n| n.place.as_ref().unwrap().line)
        .collect()
}

fn input(hostname: &str, user: &str, port: &str) -> HostInput {
    HostInput {
        name: hostname.into(),
        hostname: hostname.into(),
        port: port.into(),
        username: user.into(),
        auth: AuthMethod::Agent,
        jump_host_id: None,
    }
}
