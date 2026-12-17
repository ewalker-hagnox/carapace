//! What the screens around external edits need besides the manager: input checks, the editor
//! setting, and the edited files a delete would stop.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{EditedFile, ExternalEdits, Opener, check_app};
use crate::config::{self, ConfigFile, ConfigStore, EditorMode, ExternalEditor, Node};
use crate::error::CommandError;
use crate::files::MAX_PATH_BYTES;

type Res<T> = Result<T, CommandError>;

const MAX_ID_CHARS: usize = 64;
const MAX_APP_PATH_CHARS: usize = 4096;

pub fn required(name: &str, value: &str) -> Res<()> {
    if value.trim().is_empty() || value.chars().count() > MAX_ID_CHARS {
        return Err(CommandError::new(
            "invalid_input",
            crate::text!(
                "errors.external.required",
                "{name} is required (at most {max} characters)",
                name = name,
                max = MAX_ID_CHARS
            ),
        ));
    }
    Ok(())
}

pub fn check_path(path: &str) -> Res<()> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return Err(CommandError::new(
            "invalid_input",
            crate::text!("errors.external.pathInvalid", "path is invalid"),
        ));
    }
    Ok(())
}

/// The opener the settings ask for; a custom mode without an app uses the system default.
pub fn opener_of(cfg: Option<&ExternalEditor>) -> Opener {
    match cfg {
        Some(ExternalEditor {
            mode: EditorMode::Custom,
            app_path: Some(app),
            ..
        }) => Opener::App(PathBuf::from(app)),
        _ => Opener::System,
    }
}

/// The stored setting; a missing or malformed one is the default.
pub fn editor_setting(store: &ConfigStore) -> Res<ExternalEditor> {
    Ok(store.external_editor()?.unwrap_or_default())
}

/// A plain local path to an existing program (no template, no arguments).
pub fn check_app_path(raw: &str) -> Res<String> {
    let path = raw.trim();
    if path.is_empty()
        || path.chars().count() > MAX_APP_PATH_CHARS
        || path.chars().any(char::is_control)
        || path.contains("${")
        || !config::is_local_absolute(path)
    {
        return Err(CommandError::new(
            "invalid_input",
            crate::text!(
                "errors.external.appPathInvalid",
                "the editor app must be an absolute path on this computer"
            ),
        ));
    }
    check_app(Path::new(path))?;
    Ok(path.to_owned())
}

pub fn set_editor(
    store: &ConfigStore,
    mode: EditorMode,
    app_path: Option<String>,
    notice_seen: bool,
) -> Res<ExternalEditor> {
    let app_path = app_path.as_deref().map(check_app_path).transpose()?;
    let value = ExternalEditor {
        mode,
        app_path,
        notice_seen,
    };
    store.set_external_editor(value.clone())?;
    Ok(value)
}

/// Refusal of a second editor app picker while one is open.
pub fn picker_busy() -> CommandError {
    CommandError::new(
        "busy",
        crate::text!(
            "errors.external.pickerBusy",
            "a file picker is already open"
        ),
    )
}

/// Where the editor app picker starts: the folder of the current app when it is valid.
pub fn picker_start(current: Option<&str>) -> Option<PathBuf> {
    current
        .and_then(|c| check_app_path(c).ok())
        .and_then(|p| Path::new(&p).parent().map(Path::to_path_buf))
}

/// What a delete confirmation is about.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DeleteTarget {
    Host { id: String },
    Collection { id: String },
    Project { id: String },
    Environment { id: String },
}

/// Host ids a delete of `target` would remove (none for an environment: its hosts stay).
pub fn hosts_of(cfg: &ConfigFile, target: &DeleteTarget) -> Vec<String> {
    let hosts = |nodes: Vec<&Node>| -> Vec<String> {
        nodes
            .into_iter()
            .filter_map(Node::as_host)
            .map(|h| h.id.clone())
            .collect()
    };
    match target {
        DeleteTarget::Host { id } => vec![id.clone()],
        DeleteTarget::Collection { id } => hosts(cfg.subtree(id)),
        DeleteTarget::Project { id } => hosts(
            cfg.nodes
                .iter()
                .filter(|n| n.project_id() == Some(id.as_str()))
                .collect(),
        ),
        DeleteTarget::Environment { .. } => Vec::new(),
    }
}

/// Edited files that deleting `target` would stop (and delete the copies of): those of its
/// hosts under every environment, or for an environment, those opened under it.
pub fn affected_by(
    store: &ConfigStore,
    edits: &ExternalEdits,
    target: &DeleteTarget,
) -> Res<Vec<EditedFile>> {
    let (DeleteTarget::Host { id }
    | DeleteTarget::Collection { id }
    | DeleteTarget::Project { id }
    | DeleteTarget::Environment { id }) = target;
    required("id", id)?;
    if let DeleteTarget::Environment { id } = target {
        return Ok(edits.affected_environment(id));
    }
    let hosts = hosts_of(&store.snapshot()?, target);
    Ok(edits.affected(&hosts))
}

/// Recovered copies stay uploadable only while their host, and environment, still exist.
pub fn known_host(cfg: &ConfigFile, host_id: &str, environment_id: Option<&str>) -> bool {
    cfg.host(host_id).is_some_and(|h| {
        environment_id.is_none_or(|e| {
            h.project_id
                .as_deref()
                .and_then(|p| cfg.project(p))
                .is_some_and(|p| p.environment(e).is_some())
        })
    })
}

#[cfg(test)]
mod tests;
