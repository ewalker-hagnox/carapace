//! Channels of their own for running transfers. An SFTP server answers the requests of one
//! channel in turn, so on the shared one a listing waits behind the data of every transfer.
//!
//! A channel is lent to one job at a time. Once back it waits a little for the next job, as a
//! queue of small files would otherwise open one each, and is closed after that or with its
//! connection.

use std::ops::Deref;
use std::time::Instant;

use tokio::runtime::Handle;

use super::*;

/// How long a free channel waits for the next job. It counts towards the server's `MaxSessions`.
pub const IDLE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// A job waits at most this long for a channel before it uses the shared one.
const OPEN_WAIT: Duration = Duration::from_secs(5);
/// After a server refused one, how long the next jobs go without asking.
const REFUSED_WAIT: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Pool {
    free: Vec<Free>,
    /// Which connection was refused one, and when.
    refused: Option<(ConnectionTag, Instant)>,
}

struct Free {
    remote: Arc<Remote>,
    /// Dropped with it, which ends the task that would close it.
    _waiting: oneshot::Sender<()>,
}

/// By connection id.
type Pools = Mutex<HashMap<String, Pool>>;

#[derive(Default)]
pub struct Lanes(Arc<Pools>);

/// A channel lent to one transfer, closed when dropped unless [`Lane::give_back`] is called.
pub struct Lane {
    remote: Arc<Remote>,
    connection_id: String,
    pools: Arc<Pools>,
}

impl Deref for Lane {
    type Target = Arc<Remote>;
    fn deref(&self) -> &Arc<Remote> {
        &self.remote
    }
}

impl Lane {
    /// Keeps the channel for another transfer. Only for one with no open file and no request
    /// under way.
    pub fn give_back(self) {
        let Self {
            remote,
            connection_id,
            pools,
        } = self;
        let (Ok(runtime), true) = (Handle::try_current(), remote.usable()) else {
            return;
        };
        let (waiting, taken) = oneshot::channel();
        let mut ended = remote.session.ended.clone();
        let (weak, free) = (Arc::downgrade(&pools), Arc::downgrade(&remote));
        lock(&pools)
            .entry(connection_id.clone())
            .or_default()
            .free
            .push(Free {
                remote,
                _waiting: waiting,
            });
        runtime.spawn(async move {
            tokio::select! {
                _ = taken => return,
                _ = ended.wait_for(|e| e.is_some()) => {}
                () = tokio::time::sleep(IDLE) => {}
            }
            let Some(pools) = weak.upgrade() else { return };
            // Closed after the lock is released.
            let _closed = {
                let mut pools = lock(&pools);
                let Some(pool) = pools.get_mut(&connection_id) else {
                    return;
                };
                let at = pool
                    .free
                    .iter()
                    .position(|f| std::ptr::eq(Arc::as_ptr(&f.remote), free.as_ptr()));
                let closed = at.map(|at| pool.free.swap_remove(at));
                if pool.free.is_empty() && pool.refused.is_none() {
                    pools.remove(&connection_id);
                }
                closed
            };
        });
    }
}

fn lock(pools: &Pools) -> std::sync::MutexGuard<'_, HashMap<String, Pool>> {
    pools.lock().unwrap_or_else(|e| e.into_inner())
}

impl Lanes {
    fn lane(&self, connection_id: &str, remote: Arc<Remote>) -> Lane {
        Lane {
            remote,
            connection_id: connection_id.to_owned(),
            pools: self.0.clone(),
        }
    }

    /// The free channel of `connection` used last, or whether to ask the server for one. Those of
    /// an earlier connection with the same id go: it may still be closing, and to another server.
    fn take(&self, connection_id: &str, connection: &ConnectionTag) -> Result<Arc<Remote>, bool> {
        let mut dead = Vec::new();
        let mut pools = lock(&self.0);
        let Some(pool) = pools.get_mut(connection_id) else {
            return Err(true);
        };
        while let Some(free) = pool.free.pop() {
            if free.remote.usable() && free.remote.connection() == *connection {
                return Ok(free.remote);
            }
            dead.push(free);
        }
        let refused = pool
            .refused
            .as_ref()
            .is_some_and(|(on, at)| on == connection && at.elapsed() < REFUSED_WAIT);
        if !refused {
            pools.remove(connection_id);
        }
        drop(pools);
        Err(!refused)
    }

    fn refused(&self, connection_id: &str, connection: ConnectionTag) {
        lock(&self.0)
            .entry(connection_id.to_owned())
            .or_default()
            .refused = Some((connection, Instant::now()));
    }
}

impl SftpManager {
    #[cfg(test)]
    pub fn free_lanes(&self, connection_id: &str) -> usize {
        let pools = lock(&self.lanes.0);
        pools.get(connection_id).map_or(0, |p| p.free.len())
    }

    /// A channel for one transfer on `connection_id`; `None` when the server opens no more, and
    /// the shared one has to do. Never opens an extra connection for it.
    pub async fn lane(&self, ssh: &SshManager, connection_id: &str) -> Option<Lane> {
        let session = ssh.session(connection_id).await?;
        let connection = session.connection();
        match self.lanes.take(connection_id, &connection) {
            Ok(remote) => return Some(self.lanes.lane(connection_id, remote)),
            Err(false) => return None,
            Err(true) => {}
        }
        let (tx, rx) = oneshot::channel();
        let id = connection_id.to_owned();
        // In a task of its own: an open given up midway leaves its channel open on the server.
        // This one ends, and closes the channel if the job is gone.
        tokio::spawn(async move {
            let opened = async {
                let channel = session
                    .open_channel_here(&id)
                    .await
                    .map_err(channel_error)?;
                start(channel, session, &id).await
            };
            let _ = tx.send(opened.await);
        });
        match timeout(OPEN_WAIT, rx).await {
            Ok(Ok(Ok((remote, _)))) => Some(self.lanes.lane(connection_id, Arc::new(remote))),
            Ok(Ok(Err(FsError::NotConnected))) => None,
            _ => {
                self.lanes.refused(connection_id, connection);
                log::info!("connection {connection_id}: transfers use the shared SFTP channel");
                None
            }
        }
    }
}
