//! The core managers and the tokio runtime they run on. The core spawns tokio tasks, so its
//! futures run on this runtime and their results come back to GPUI through oneshot channels,
//! which any executor can await.

use std::future::Future;
use std::sync::Arc;

use carapace_core::analytics::{self, Analytics};
use carapace_core::config::{self, ConfigStore};
use carapace_core::data_transfer::pending::PendingImports;
use carapace_core::secrets::SecretStore;
use carapace_core::sftp::SftpManager;
use carapace_core::ssh::{SshManager, Target};
use carapace_core::terminal::TerminalManager;
use carapace_core::transfer::{self, Connections, RemoteFuture, TransferManager};
use carapace_core::updates::ops::{self as updates, AppUpdates};
use carapace_core::{keychain, native_text, resolve};
use futures::channel::oneshot;
use gpui_kit::{App, Global};
use tokio::runtime::Runtime;

pub struct Backend {
    runtime: Runtime,
    pub store: Arc<ConfigStore>,
    pub secrets: SecretStore,
    pub ssh: Arc<SshManager>,
    pub terminals: Arc<TerminalManager>,
    pub sftp: Arc<SftpManager>,
    pub transfers: Arc<TransferManager>,
    pub analytics: Analytics,
    pub updates: Arc<AppUpdates>,
    pub pending_imports: Arc<PendingImports>,
}

/// The version the analytics, the exports and the update check report.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Hands transfer jobs the SFTP channel of a live connection. Jobs outlive the call that
/// queued them, so they hold the managers rather than borrowing them.
struct AppConnections {
    ssh: Arc<SshManager>,
    sftp: Arc<SftpManager>,
}

impl Connections for AppConnections {
    fn remote<'a>(&'a self, connection_id: &'a str) -> RemoteFuture<'a> {
        Box::pin(self.sftp.channel(&self.ssh, connection_id))
    }
}

impl Global for Backend {}

impl Backend {
    pub fn start() -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("carapace-core")
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?;
        let home = config::resolve_home().map_err(|e| format!("app home: {e}"))?;
        let secrets = SecretStore::keychain();
        // Loading migrates older files; their keychain entries move under the store's lock.
        let store = Arc::new(keychain::config_store(home.clone(), &secrets));
        native_text::remember(store.settings().ok().and_then(|s| s.language));
        keychain::forget_legacy(&store, &secrets);
        // Read before any window opens; a failed read keeps analytics off and silent until a
        // later read succeeds.
        let analytics = Analytics::for_app(store.analytics(), VERSION);
        analytics.set_crash_dir(home.clone());
        analytics::crash::install(analytics.crashes());
        analytics.launched();
        analytics.resume_crash_report();
        carapace_core::updates::native::clean_up();

        let _guard = runtime.enter();
        let current = store.clone();
        let ssh = Arc::new(SshManager::new(
            &home,
            secrets.clone(),
            Arc::new(move |target: &Target| {
                resolve::target(&current, &target.host_id, target.environment_id.as_deref())
                    .is_ok_and(|now| &now == target)
            }),
        ));
        drop(_guard);
        let sftp = Arc::new(SftpManager::default());
        let transfers = Arc::new(TransferManager::with_observer(
            Arc::new(AppConnections {
                ssh: ssh.clone(),
                sftp: sftp.clone(),
            }),
            transfer::observer(analytics.clone()),
        ));

        Ok(Self {
            runtime,
            store,
            secrets,
            ssh,
            terminals: Arc::new(TerminalManager::default()),
            sftp,
            transfers,
            analytics,
            updates: Arc::new(updates::app_updates(VERSION)),
            pending_imports: Arc::new(PendingImports::default()),
        })
    }

    /// A backend on `home` with an in-memory keychain, for tests.
    #[cfg(test)]
    pub fn for_tests(
        home: std::path::PathBuf,
    ) -> (Self, Arc<carapace_core::secrets::MemoryBackend>) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let (secrets, memory) = carapace_core::secrets::MemoryBackend::store();
        let store = Arc::new(ConfigStore::new(home.clone()));
        let _guard = runtime.enter();
        let ssh = Arc::new(SshManager::new(
            &home,
            secrets.clone(),
            Arc::new(|_: &Target| true),
        ));
        drop(_guard);
        let sftp = Arc::new(SftpManager::default());
        let transfers = Arc::new(TransferManager::with_observer(
            Arc::new(AppConnections {
                ssh: ssh.clone(),
                sftp: sftp.clone(),
            }),
            Arc::new(|_| {}),
        ));
        let backend = Self {
            runtime,
            store,
            secrets,
            ssh,
            terminals: Arc::new(TerminalManager::default()),
            sftp,
            transfers,
            analytics: Analytics::granted_for_tests(),
            updates: Arc::new(AppUpdates::new(
                VERSION,
                carapace_core::updates::InstallKind::DownloadOnly,
            )),
            pending_imports: Arc::new(PendingImports::default()),
        };
        (backend, memory)
    }

    /// The periodic analytics work and the daily update check, on the core runtime.
    pub fn start_background(&self) {
        let (analytics, store) = (self.analytics.clone(), self.store.clone());
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(analytics::FLUSH_INTERVAL).await;
                analytics.expire_attempts(analytics::ATTEMPT_TTL);
                let (sender, store) = (analytics.clone(), store.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    sender.reload(|| store.analytics());
                    sender.resume_crash_report();
                    sender.retry_save(|w| store.update_analytics(w));
                    sender.flush(analytics::PERIODIC_FLUSH);
                })
                .await;
            }
        });
        // Dev builds have nothing to update and must not reach GitHub on their own.
        if cfg!(debug_assertions) {
            return;
        }
        let (updates, store) = (self.updates.clone(), self.store.clone());
        self.runtime.spawn(async move {
            tokio::time::sleep(carapace_core::updates::FIRST_CHECK_DELAY).await;
            loop {
                let (updates, store) = (updates.clone(), store.clone());
                let _ = tokio::task::spawn_blocking(move || updates::auto_check(&store, &updates))
                    .await;
                tokio::time::sleep(carapace_core::updates::CHECK_INTERVAL).await;
            }
        });
    }

    /// Work done once when the app leaves: saves refusals not saved yet, sends what is queued.
    pub fn exit_tasks(&self) {
        self.analytics
            .retry_save(|w| self.store.update_analytics(w));
        self.analytics.shutdown();
    }

    /// Runs `future` on the core runtime. `None` when the runtime dropped it (app quitting).
    pub fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> impl Future<Output = Option<T>> + 'static {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(future.await);
        });
        async move { rx.await.ok() }
    }

    /// Runs blocking work (file and keychain I/O) off the UI thread.
    pub fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> impl Future<Output = Option<T>> + 'static {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn_blocking(move || {
            let _ = tx.send(work());
        });
        async move { rx.await.ok() }
    }
}

pub trait BackendExt {
    fn backend(&self) -> &Backend;
}

impl BackendExt for App {
    fn backend(&self) -> &Backend {
        self.global::<Backend>()
    }
}
