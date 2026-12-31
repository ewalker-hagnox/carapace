//! The tokio runtime of the core, and how it ends.

use std::ops::Deref;
use std::time::Duration;

use tokio::runtime::{Handle, Runtime};

/// How long leaving the app waits for blocking work still running: enough for a file being
/// written, not for a download or a drive that no longer answers.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// Dropping a `Runtime` waits for its running blocking work without limit. The process would stay
/// for as long, with no window left and the app home still locked.
pub struct CoreRuntime {
    handle: Handle,
    runtime: Option<Runtime>,
}

impl From<Runtime> for CoreRuntime {
    fn from(runtime: Runtime) -> Self {
        Self {
            handle: runtime.handle().clone(),
            runtime: Some(runtime),
        }
    }
}

impl Deref for CoreRuntime {
    type Target = Handle;

    fn deref(&self) -> &Handle {
        &self.handle
    }
}

impl Drop for CoreRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(EXIT_WAIT);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use carapace_core::config::{self, SettingsPatch};

    use crate::backend::Backend;

    #[test]
    fn quitting_does_not_wait_for_blocked_work() {
        let home = tempfile::tempdir().unwrap();
        let (backend, _) = Backend::for_tests(home.path().to_path_buf());
        let (started, running) = mpsc::channel();
        let (release, blocked) = mpsc::channel::<()>();
        drop(backend.blocking(move || {
            started.send(()).unwrap();
            // Gives up on its own, so a regression fails here instead of hanging the run.
            let _ = blocked.recv_timeout(Duration::from_secs(60));
        }));
        running.recv().unwrap();

        let quitting = Instant::now();
        backend.exit_tasks();
        drop(backend);
        let took = quitting.elapsed();

        drop(release);
        assert!(took < Duration::from_secs(30), "quitting took {took:?}");
    }

    #[test]
    fn a_settings_write_under_way_at_quit_completes() {
        let home = tempfile::tempdir().unwrap();
        let (backend, _) = Backend::for_tests(home.path().to_path_buf());
        let (started, running) = mpsc::channel();
        let store = backend.store.clone();
        drop(backend.blocking(move || {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            store.update_settings(&SettingsPatch {
                terminal_font_size: Some(18),
                ..SettingsPatch::default()
            })
        }));
        running.recv().unwrap();

        backend.exit_tasks();
        drop(backend);

        let written = config::peek_settings(home.path()).unwrap();
        assert_eq!(written.terminal_font_size, Some(18));
    }
}
