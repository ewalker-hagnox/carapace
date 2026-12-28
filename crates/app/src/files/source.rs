//! Where a pane's entries come from: the local disk, or a connection's SFTP channel. Local calls
//! block, so they run on the background executor; remote ones run on the core runtime.

use std::future::Future;
use std::sync::Arc;

use carapace_core::error::CommandError;
use carapace_core::files::{FileEntry, FsError, Listing};
use carapace_core::localfs;
use carapace_core::sftp::SftpManager;
use carapace_core::ssh::SshManager;
use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use gpui_kit::App;

use super::path::Side;
use crate::backend::BackendExt;

pub type Op<T> = LocalBoxFuture<'static, Result<T, CommandError>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Local,
    Remote { connection_id: String },
}

pub fn interrupted() -> CommandError {
    CommandError::from(FsError::NotConnected)
}

/// What a remote call answers without a connection, without asking the server.
pub fn not_connected<T: 'static>() -> Op<T> {
    futures::future::ready(Err(interrupted())).boxed_local()
}

impl Source {
    pub fn side(&self) -> Side {
        match self {
            Self::Local => Side::Local,
            Self::Remote { .. } => Side::Remote,
        }
    }

    pub fn connection_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote { connection_id } => Some(connection_id),
        }
    }

    fn local<T: Send + 'static>(
        work: impl FnOnce() -> Result<T, FsError> + Send + 'static,
        cx: &App,
    ) -> Op<T> {
        cx.background_executor()
            .spawn(async move { work().map_err(CommandError::from) })
            .boxed_local()
    }

    /// Runs `op` with the SFTP manager of the connection, on the core runtime.
    fn remote<T, Fut>(
        &self,
        cx: &App,
        op: impl FnOnce(Arc<SshManager>, Arc<SftpManager>, String) -> Fut,
    ) -> Op<T>
    where
        T: Send + 'static,
        Fut: Future<Output = Result<T, FsError>> + Send + 'static,
    {
        let backend = cx.backend();
        let id = self.connection_id().unwrap_or_default().to_owned();
        let work = op(backend.ssh.clone(), backend.sftp.clone(), id);
        let run = backend.spawn(async move { work.await.map_err(CommandError::from) });
        async move { run.await.unwrap_or_else(|| Err(interrupted())) }.boxed_local()
    }

    /// The starting directory: the user's home locally, the login directory remotely.
    pub fn home(&self, cx: &App) -> Op<String> {
        match self {
            Self::Local => Self::local(localfs::home, cx),
            Self::Remote { .. } => {
                let list = self.list(String::new(), cx);
                async move { list.await.map(|l| l.path) }.boxed_local()
            }
        }
    }

    pub fn list(&self, path: String, cx: &App) -> Op<Listing> {
        match self {
            Self::Local => Self::local(move || localfs::list(&path), cx),
            Self::Remote { .. } => self.remote(cx, move |ssh, sftp, id| async move {
                sftp.list(&ssh, &id, &path).await
            }),
        }
    }

    pub fn mkdir(&self, parent: String, name: String, cx: &App) -> Op<FileEntry> {
        match self {
            Self::Local => Self::local(move || localfs::mkdir(&parent, &name), cx),
            Self::Remote { .. } => self.remote(cx, move |ssh, sftp, id| async move {
                sftp.mkdir(&ssh, &id, &parent, &name).await
            }),
        }
    }

    pub fn rename(&self, path: String, new_name: String, cx: &App) -> Op<FileEntry> {
        match self {
            Self::Local => Self::local(move || localfs::rename(&path, &new_name), cx),
            Self::Remote { .. } => self.remote(cx, move |ssh, sftp, id| async move {
                sftp.rename(&ssh, &id, &path, &new_name).await
            }),
        }
    }

    pub fn delete(&self, path: String, recursive: bool, cx: &App) -> Op<()> {
        match self {
            Self::Local => Self::local(move || localfs::delete(&path, recursive), cx),
            Self::Remote { .. } => self.remote(cx, move |ssh, sftp, id| async move {
                sftp.delete(&ssh, &id, &path, recursive).await
            }),
        }
    }
}
