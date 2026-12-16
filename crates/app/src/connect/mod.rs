//! Opening a host's SSH connection from the UI: resolves the host, runs the core connect and
//! answers its prompts (unknown host key, missing secret). One connection per (host,
//! environment), shared by every terminal and files tab of that host.
//!
//! Screens call [`connect`] and [`status`]; nothing else in this module is their concern.

use std::sync::Arc;

use carapace_core::error::CommandError;
use carapace_core::resolve;
use carapace_core::ssh::{ConnectEvent, ConnectionInfo, Emit, SshError};
use gpui_kit::{App, AsyncApp, Task, Window};

use crate::backend::BackendExt;
use crate::ui::DotStatus;

/// Connects `host_id` under `environment_id` (none: no environment), or returns the open
/// connection. Prompts the user when the core asks.
pub fn connect(
    host_id: String,
    environment_id: Option<String>,
    _window: &mut Window,
    cx: &mut App,
) -> Task<Result<ConnectionInfo, CommandError>> {
    let backend = cx.backend();
    let store = backend.store.clone();
    let ssh = backend.ssh.clone();
    let events = ssh.clone();
    let emit: Emit = Arc::new(move |event| {
        // Prompts are not shown yet: an unknown key is refused rather than trusted.
        if let ConnectEvent::HostKeyPrompt { request_id, .. } = event {
            let _ = events.answer_host_key(&request_id, false);
        }
    });
    let run = backend.spawn(async move {
        let env = environment_id.as_deref();
        let target = resolve::target(&store, &host_id, env)?;
        let current = || resolve::target(&store, &host_id, env).is_ok_and(|now| now == target);
        let connected = ssh.connect_timed(&target, None, &current, emit).await?;
        Ok::<_, CommandError>(connected.info)
    });
    cx.spawn(async move |_: &mut AsyncApp| run.await.unwrap_or_else(|| Err(cancelled())))
}

/// The state shown for a host's connection (the dot in the sidebar and on its tabs).
pub fn status(_host_id: &str, _cx: &App) -> DotStatus {
    DotStatus::Idle
}

fn cancelled() -> CommandError {
    CommandError::from(SshError::Cancelled)
}
