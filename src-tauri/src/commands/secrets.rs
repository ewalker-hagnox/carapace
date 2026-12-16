use tauri::State;

pub use carapace_core::keychain::*;

use super::error::CommandError;
use crate::config::ConfigStore;
use crate::secrets::SecretStore;

type Res<T> = Result<T, CommandError>;

#[tauri::command]
pub async fn forget_saved_secrets(
    store: State<'_, ConfigStore>,
    secrets: State<'_, SecretStore>,
    host_id: String,
) -> Res<()> {
    forget_saved_of(&store, &secrets, &host_id)
}
