use tauri::State;

pub use carapace_core::edit::optional;
use carapace_core::edit::{
    self, ConfigView, DeletedNodes, EnvironmentView, MoveResult, ProjectView, VariableInput,
    VariableView,
};

use super::error::CommandError;
use super::resolve::{self, ResolvedView};
use super::secrets::forget_legacy;
use crate::analytics::Analytics;
use crate::config::{ConfigStore, EnvironmentKind, HostInput, Node, VariableScope};
use crate::external::ExternalEdits;
use crate::secrets::SecretStore;
use crate::ssh::SshManager;

type Res<T> = Result<T, CommandError>;

#[tauri::command]
pub async fn get_config(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
) -> Res<ConfigView> {
    let view = edit::config_view(&store, &secrets);
    forget_legacy(&store, &secrets);
    view
}

#[tauri::command]
pub async fn create_project(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    name: String,
) -> Res<ProjectView> {
    edit::create_project(&store, &secrets, &name)
}

#[tauri::command]
pub async fn rename_project(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    project_id: String,
    name: String,
) -> Res<ProjectView> {
    edit::rename_project(&store, &secrets, &project_id, &name)
}

#[tauri::command]
pub async fn delete_project(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    ssh: State<'_, SshManager>,
    edits: State<'_, ExternalEdits>,
    project_id: String,
) -> Res<()> {
    edit::delete_project(&store, &secrets, &ssh, Some(&edits), &project_id).await
}

#[tauri::command]
pub async fn set_variables(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    analytics: State<'_, Analytics>,
    scope: VariableScope,
    variables: Vec<VariableInput>,
) -> Res<Vec<VariableView>> {
    edit::set_variables_in(&store, &secrets, Some(&analytics), &scope, variables)
}

#[tauri::command]
pub async fn create_collection(
    store: State<'_, ConfigStore>,
    project_id: Option<String>,
    parent_id: Option<String>,
    name: String,
) -> Res<Node> {
    edit::create_collection(&store, project_id.as_deref(), parent_id.as_deref(), &name)
}

#[tauri::command]
pub async fn rename_collection(
    store: State<'_, ConfigStore>,
    collection_id: String,
    name: String,
) -> Res<Node> {
    edit::rename_collection(&store, &collection_id, &name)
}

#[tauri::command]
pub async fn delete_collection(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    ssh: State<'_, SshManager>,
    edits: State<'_, ExternalEdits>,
    collection_id: String,
) -> Res<DeletedNodes> {
    edit::delete_collection(&store, &secrets, &ssh, Some(&edits), &collection_id).await
}

#[tauri::command]
pub async fn move_node(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    ssh: State<'_, SshManager>,
    node_id: String,
    project_id: Option<String>,
    parent_id: Option<String>,
) -> Res<MoveResult> {
    edit::move_node(
        &store,
        &secrets,
        &ssh,
        &node_id,
        project_id.as_deref(),
        parent_id.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn create_host(
    store: State<'_, ConfigStore>,
    analytics: State<'_, Analytics>,
    project_id: Option<String>,
    parent_id: Option<String>,
    host: HostInput,
) -> Res<Node> {
    edit::create_host_in(
        &store,
        Some(&analytics),
        project_id.as_deref(),
        parent_id.as_deref(),
        &host,
    )
}

#[tauri::command]
pub async fn update_host(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    host_id: String,
    host: HostInput,
) -> Res<Node> {
    edit::update_host(&store, &secrets, &host_id, &host)
}

#[tauri::command]
pub async fn delete_host(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    ssh: State<'_, SshManager>,
    edits: State<'_, ExternalEdits>,
    host_id: String,
) -> Res<()> {
    edit::delete_host(&store, &secrets, &ssh, Some(&edits), &host_id).await
}

/// `environmentId` absent or null resolves without environment.
#[tauri::command]
pub async fn resolve_host(
    store: State<'_, ConfigStore>,
    host_id: String,
    environment_id: Option<String>,
) -> Res<ResolvedView> {
    let environment_id = optional("environmentId", &environment_id)?;
    resolve::view(&store, &host_id, environment_id)
}

#[tauri::command]
pub async fn create_environment(
    store: State<'_, ConfigStore>,
    project_id: String,
    name: String,
    kind: EnvironmentKind,
) -> Res<EnvironmentView> {
    edit::create_environment(&store, &project_id, &name, kind)
}

#[tauri::command]
pub async fn update_environment(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    project_id: String,
    environment_id: String,
    name: String,
    kind: EnvironmentKind,
) -> Res<EnvironmentView> {
    edit::update_environment(&store, &secrets, &project_id, &environment_id, &name, kind)
}

#[tauri::command]
pub async fn duplicate_environment(
    store: State<'_, ConfigStore>,
    project_id: String,
    environment_id: String,
    name: String,
    kind: EnvironmentKind,
) -> Res<EnvironmentView> {
    edit::duplicate_environment(&store, &project_id, &environment_id, &name, kind)
}

#[tauri::command]
pub async fn delete_environment(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    ssh: State<'_, SshManager>,
    edits: State<'_, ExternalEdits>,
    project_id: String,
    environment_id: String,
) -> Res<()> {
    edit::delete_environment(
        &store,
        &secrets,
        &ssh,
        Some(&edits),
        &project_id,
        &environment_id,
    )
    .await
}

/// `environmentId` null is "no environment".
#[tauri::command]
pub async fn set_active_environment(
    store: State<'_, ConfigStore>,
    project_id: String,
    environment_id: Option<String>,
) -> Res<()> {
    edit::set_active_environment(&store, &project_id, environment_id.as_deref())
}
