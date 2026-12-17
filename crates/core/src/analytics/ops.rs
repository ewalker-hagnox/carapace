//! What the interface calls to read and change the analytics choices.

use super::{Analytics, AnalyticsChoices, AnalyticsState, Category, Counts};
use crate::config::{ConfigFile, ConfigStore};
use crate::error::CommandError;

type Res<T> = Result<T, CommandError>;

pub const PRIVACY_URL: &str = "https://github.com/tbounsiar/carapace/blob/main/PRIVACY.md";

pub fn counts_of(cfg: &ConfigFile) -> Counts {
    Counts {
        hosts: cfg.nodes.iter().filter(|n| n.as_host().is_some()).count(),
        projects: cfg.projects.len(),
        keys: cfg.keys.len(),
    }
}

/// Read when the event is built; an unreadable config counts as empty.
pub fn counts(store: &ConfigStore) -> Counts {
    store.snapshot().map(|c| counts_of(&c)).unwrap_or(Counts {
        hosts: 0,
        projects: 0,
        keys: 0,
    })
}

/// The dialog answers for all four categories, so it is refused while the stored choices are
/// unknown: it could only have been built without them, and saving it would overwrite answers
/// the user never saw. The file is read again instead.
pub fn set_choices(
    store: &ConfigStore,
    analytics: &Analytics,
    choices: AnalyticsChoices,
) -> Res<AnalyticsState> {
    if analytics.is_unread() {
        let stored = store.analytics()?;
        analytics.reload(|| Ok::<_, ()>(stored));
        return Err(CommandError::new(
            "conflict",
            crate::text!(
                "errors.analytics.choicesUnknown",
                "the analytics choices were not known; check them again"
            ),
        ));
    }
    analytics
        .set_choices(choices, |w| store.update_analytics(w), || counts(store))
        .map_err(CommandError::from)
}

pub fn set_category(
    store: &ConfigStore,
    analytics: &Analytics,
    category: Category,
    granted: bool,
) -> Res<AnalyticsState> {
    analytics
        .set_category(
            category,
            granted,
            |w| store.update_analytics(w),
            || counts(store),
        )
        .map_err(CommandError::from)
}

/// While the startup read of the choices has not succeeded, each call tries again.
pub fn state_of(store: &ConfigStore, analytics: &Analytics) -> AnalyticsState {
    analytics.reload(|| store.analytics());
    analytics.status()
}

/// Opens the fixed privacy page in the system browser; the webview never navigates there.
/// Blocking.
pub fn open_privacy_page() -> Res<()> {
    open::that_detached(PRIVACY_URL).map_err(|_| {
        CommandError::new(
            "io",
            crate::text!(
                "errors.analytics.browserFailed",
                "the browser could not be opened"
            ),
        )
    })
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
