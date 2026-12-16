use std::path::PathBuf;

use tauri::{AppHandle, State};

use super::data_transfer::{blocking, export_target, write_error};
use super::error::CommandError;
use super::resolve::{required, var_key};
use crate::config::model::RequestDefinition;
use crate::config::{ConfigError, ConfigFile, ConfigStore, Environment, Project};
use crate::fsutil;
use crate::http::{Busy, EnvironmentRef, HttpResult, HttpState, MAX_SENDS, SecretValues};
use crate::keys::PickerGuard;
use crate::secrets::SecretStore;
use crate::text::Localized;
use crate::vars::{Layers, RequestResolveError, ResolvedRequest, resolve_request};

type Res<T> = Result<T, CommandError>;

fn invalid(t: crate::text::Text) -> CommandError {
    CommandError::new("invalid_input", t)
}

/// The environment of a send: one of the request's project, never another's; a Home request
/// has none.
fn environment_of<'a>(
    project: Option<&'a Project>,
    environment_id: Option<&str>,
) -> Res<Option<&'a Environment>> {
    let Some(id) = environment_id else {
        return Ok(None);
    };
    required("environmentId", id)?;
    let Some(project) = project else {
        return Err(invalid(crate::text!(
            "errors.http.environmentInHome",
            "requests in Home have no environments"
        )));
    };
    project
        .environment(id)
        .map(Some)
        .ok_or_else(|| ConfigError::NotFound("environment").into())
}

fn resolve_error(e: RequestResolveError, environment: Option<&Environment>) -> CommandError {
    match (&e, environment) {
        (RequestResolveError::Missing(names), Some(env)) => CommandError::new(
            "missing_variables",
            crate::text!(
                "errors.http.missingVariables",
                "missing variables in {env}: {names}",
                count = names.len(),
                names = names.join(", "),
                env = env.name.as_str()
            ),
        ),
        (RequestResolveError::Missing(_), None) => CommandError::new("missing_variables", e.text()),
        (RequestResolveError::SecretInUrl(_), _) => CommandError::new("secret_in_url", e.text()),
        (RequestResolveError::Invalid(_), _) => invalid(e.text()),
    }
}

fn secret_not_set(name: &str, environment: Option<&Environment>) -> CommandError {
    let text = match environment {
        Some(env) => crate::text!(
            "errors.http.secretNotSet",
            "the secret variable {name} has no value in {env}",
            name = name,
            env = env.name.as_str()
        ),
        None => crate::text!(
            "errors.http.secretNotSetNone",
            "the secret variable {name} has no value",
            name = name
        ),
    };
    CommandError::new("secret_not_set", text)
}

pub(super) struct Ready {
    pub request: ResolvedRequest,
    pub secrets: SecretValues,
    pub environment: Option<EnvironmentRef>,
}

/// Resolves the draft in the scope of the saved request `request_id`, with the secret values
/// it sends read from the keychain. Fails before any network call.
pub(super) fn prepare(
    config: &ConfigFile,
    secrets: &SecretStore,
    request_id: &str,
    draft: &RequestDefinition,
    environment_id: Option<&str>,
) -> Res<Ready> {
    crate::config::validate::request_definition(draft)?;
    let saved = config
        .request(request_id)
        .ok_or(ConfigError::NotFound("request"))?;
    let project = match saved.project_id.as_deref() {
        Some(id) => Some(config.project(id).ok_or(ConfigError::NotFound("project"))?),
        None => None,
    };
    let environment = environment_of(project, environment_id)?;
    let request = resolve_request(draft, Layers::of(config, project, environment))
        .map_err(|e| resolve_error(e, environment))?;
    let mut values = SecretValues::default();
    for r in request.secret_refs() {
        let key = var_key(&r.level, &r.name)?;
        let value = secrets
            .get_var(&key)?
            .ok_or_else(|| secret_not_set(&r.name, environment))?;
        values.0.insert(r.clone(), value);
    }
    Ok(Ready {
        request,
        secrets: values,
        environment: environment.map(|e| EnvironmentRef {
            id: e.id.clone(),
            name: e.name.clone(),
            kind: e.kind,
        }),
    })
}

pub(super) async fn send_in(
    store: &ConfigStore,
    secrets: &SecretStore,
    http: &HttpState,
    request_id: &str,
    draft: &RequestDefinition,
    environment_id: Option<&str>,
    send_id: &str,
) -> Res<HttpResult> {
    required("requestId", request_id)?;
    required("sendId", send_id)?;
    let mut guard = http.sends.begin(send_id).map_err(|busy| {
        CommandError::new(
            "conflict",
            match busy {
                Busy::Running => crate::text!(
                    "errors.http.sendRunning",
                    "this request is already being sent"
                ),
                Busy::TooMany => crate::text!(
                    "errors.http.tooManySends",
                    "{max} requests are already being sent; wait for one to finish",
                    max = MAX_SENDS
                ),
            },
        )
    })?;
    let config = store.snapshot()?;
    let ready = prepare(&config, secrets, request_id, draft, environment_id)?;
    let mut result = crate::http::run(
        &http.client,
        &ready.request,
        &ready.secrets,
        &http.responses,
        &mut guard.cancelled,
    )
    .await?;
    result.environment = ready.environment;
    Ok(result)
}

/// Sends the draft (saved or not) of `requestId`, resolved in its scope under
/// `environmentId`. `sendId` is chosen by the caller, for `cancel_request`.
#[tauri::command]
pub async fn send_request(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    http: State<'_, HttpState>,
    request_id: String,
    draft: RequestDefinition,
    environment_id: Option<String>,
    send_id: String,
) -> Res<HttpResult> {
    send_in(
        &store,
        &secrets,
        &http,
        &request_id,
        &draft,
        environment_id.as_deref(),
        &send_id,
    )
    .await
}

/// Unknown or finished ids are ignored.
#[tauri::command]
pub async fn cancel_request(http: State<'_, HttpState>, send_id: String) -> Res<()> {
    http.sends.cancel(&send_id);
    Ok(())
}

#[tauri::command]
pub async fn drop_response(http: State<'_, HttpState>, response_id: String) -> Res<()> {
    http.responses.drop_one(&response_id);
    Ok(())
}

#[cfg(feature = "e2e-pickers")]
async fn pick_save(
    _app: &AppHandle,
    _name: String,
    _cancelled: tokio::sync::oneshot::Receiver<()>,
) -> Res<Option<PathBuf>> {
    log::info!("e2e picker: save dialog skipped");
    Ok(std::env::var_os("CARAPACE_E2E_PICKED_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from))
}

#[cfg(not(feature = "e2e-pickers"))]
async fn pick_save(
    app: &AppHandle,
    name: String,
    cancelled: tokio::sync::oneshot::Receiver<()>,
) -> Res<Option<PathBuf>> {
    use tauri::Manager;
    let start = app
        .path()
        .download_dir()
        .ok()
        .filter(|d| d.is_dir())
        .or_else(std::env::home_dir);
    use crate::native_text::{self, NativeText};
    let title = native_text::get(NativeText::SaveResponseBody);
    let build = move |d: rfd::AsyncFileDialog| -> super::keys::Picked {
        let mut d = d.set_title(title).set_file_name(name);
        if let Some(start) = start {
            d = d.set_directory(start);
        }
        Box::pin(d.save_file())
    };
    super::keys::native_dialog(app, build, cancelled).await
}

/// Opens the save dialog itself and writes the body as received and decoded, not masked,
/// owner-only. Returns the file's base name; `null` = cancelled.
#[tauri::command]
pub async fn save_response_body(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    http: State<'_, HttpState>,
    response_id: String,
) -> Res<Option<String>> {
    required("responseId", &response_id)?;
    let kept = http.responses.get(&response_id).ok_or_else(|| {
        CommandError::new(
            "not_found",
            crate::text!(
                "errors.http.responseGone",
                "the response is no longer available"
            ),
        )
    })?;
    let (_open, cancelled) = PickerGuard::acquire().ok_or_else(super::keys::busy)?;
    let Some(path) = pick_save(&app, kept.file_name.clone(), cancelled).await? else {
        return Ok(None);
    };
    drop(_open);
    let home = store.dir().to_path_buf();
    blocking(move || {
        let (dir, name) = export_target(path, &home)?;
        fsutil::write_replace(&dir, &name, &kept.bytes).map_err(|e| write_error(&e))?;
        Ok(Some(name))
    })
    .await
}

#[cfg(test)]
mod tests;
