use tauri::State;

use super::config::optional;
use super::error::CommandError;
use super::resolve::required;
use crate::config::model::RequestDefinition;
use crate::config::{ConfigStore, Node};

type Res<T> = Result<T, CommandError>;

/// `definition` absent: GET, empty URL, defaults.
#[tauri::command]
pub async fn create_request(
    store: State<'_, ConfigStore>,
    project_id: Option<String>,
    parent_id: Option<String>,
    name: String,
    definition: Option<RequestDefinition>,
) -> Res<Node> {
    create_in(&store, project_id, parent_id, &name, definition.as_ref())
}

pub(super) fn create_in(
    store: &ConfigStore,
    project_id: Option<String>,
    parent_id: Option<String>,
    name: &str,
    definition: Option<&RequestDefinition>,
) -> Res<Node> {
    let project_id = optional("projectId", &project_id)?;
    let parent_id = optional("parentId", &parent_id)?;
    Ok(Node::Request(
        store.create_request(project_id, parent_id, name, definition)?,
    ))
}

#[tauri::command]
pub async fn update_request(
    store: State<'_, ConfigStore>,
    request_id: String,
    definition: RequestDefinition,
) -> Res<Node> {
    required("requestId", &request_id)?;
    Ok(Node::Request(
        store.update_request(&request_id, &definition)?,
    ))
}

#[tauri::command]
pub async fn rename_request(
    store: State<'_, ConfigStore>,
    request_id: String,
    name: String,
) -> Res<Node> {
    required("requestId", &request_id)?;
    Ok(Node::Request(store.rename_request(&request_id, &name)?))
}

#[tauri::command]
pub async fn duplicate_request(
    store: State<'_, ConfigStore>,
    request_id: String,
    name: String,
) -> Res<Node> {
    required("requestId", &request_id)?;
    Ok(Node::Request(store.duplicate_request(&request_id, &name)?))
}

/// Kept responses of the request stay until the frontend drops them.
#[tauri::command]
pub async fn delete_request(store: State<'_, ConfigStore>, request_id: String) -> Res<()> {
    required("requestId", &request_id)?;
    store.delete_request(&request_id)?;
    Ok(())
}
