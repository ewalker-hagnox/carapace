use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use super::cleanup;
use super::job;
use super::journal::Journal;
use super::side::Meta;
use super::types::{
    ConflictPolicy, Decision, Direction, EnqueueRequest, TransferError, TransferEvent,
    TransferState, TransferView,
};
use crate::files::{self, FsError};
use crate::localfs;
use crate::sftp::{self, Lane, Remote};
use crate::ssh::{ConnectionTag, SessionEnd};

pub const MAX_RUNNING: usize = 3;
/// Jobs not finished yet (queued, running or waiting for a decision).
pub const MAX_PENDING: usize = 1000;
/// Finished jobs kept for display; the oldest go first.
pub const MAX_FINISHED: usize = 1000;
pub const MAX_SOURCES: usize = 500;
pub const MAX_FILES: usize = 100_000;
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Delivers an event; `false` means the receiver is gone and the subscription is dropped.
/// Called with the queue locked, so it must not call back into the manager.
pub type Emit = Arc<dyn Fn(TransferEvent) -> bool + Send + Sync>;

pub type RemoteFuture<'a> = Pin<Box<dyn Future<Output = Result<Arc<Remote>, FsError>> + Send + 'a>>;

pub type LaneFuture<'a> = Pin<Box<dyn Future<Output = Option<Lane>> + Send + 'a>>;

pub trait Connections: Send + Sync + 'static {
    /// The shared SFTP channel of a live connection (`NotConnected` otherwise).
    fn remote<'a>(&'a self, connection_id: &'a str) -> RemoteFuture<'a>;

    /// A channel for one running job. `None`: the job uses the shared one.
    fn lane<'a>(&'a self, _connection_id: &'a str) -> LaneFuture<'a> {
        Box::pin(std::future::ready(None))
    }
}

/// Told about every job that reached done, failed or cancelled, outside the queue lock.
pub type Finished = Arc<dyn Fn(&TransferView) + Send + Sync>;

pub struct TransferManager {
    inner: Arc<Inner>,
}

pub(super) struct Inner {
    pub(super) conns: Arc<dyn Connections>,
    state: Mutex<State>,
    finished: Option<Finished>,
    pub(super) journal: Arc<Journal>,
}

/// A temporary file name held by the cleanup, so that no job uses it meanwhile.
pub(super) struct Claim<'a> {
    inner: &'a Inner,
    key: String,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        lock(self.inner).claims.remove(&self.key);
    }
}

impl Inner {
    /// `None` while a job writes the file.
    pub(super) fn claim(&self, key: String) -> Option<Claim<'_>> {
        claim(&mut lock(self), &key, CLEANUP_OWNER).then(|| Claim { inner: self, key })
    }

    /// Keeps `remote` as the channel to clean `server` (a `server_key`) with.
    pub(super) fn reached(&self, server: &str, remote: &Arc<Remote>) {
        let mut st = lock(self);
        st.servers.retain(|_, r| r.strong_count() > 0);
        st.servers.insert(server.to_owned(), Arc::downgrade(remote));
    }

    pub(super) fn channel(&self, server: &str) -> Option<Arc<Remote>> {
        lock(self).servers.get(server)?.upgrade()
    }

    /// Empties the journal of what finished, unless a job is still writing: the last one does.
    pub(super) async fn settle(&self) {
        let idle = lock(self).claims.is_empty();
        let journal = self.journal.clone();
        let _ = tokio::task::spawn_blocking(move || journal.settle(idle)).await;
    }
}

/// Owner of the names the cleanup claims; job ids are UUIDs.
const CLEANUP_OWNER: &str = "cleanup";

fn claim(st: &mut State, key: &str, owner: &str) -> bool {
    if st.claims.contains_key(key) {
        return false;
    }
    st.claims.insert(key.to_owned(), owner.to_owned());
    true
}

#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    emit: Option<Emit>,
    running: usize,
    queued: VecDeque<String>,
    /// Jobs coming back from a conflict decision; served before new ones.
    resuming: VecDeque<String>,
    /// Temporary files and destinations being written, with the job writing each.
    claims: HashMap<String, String>,
    /// The channel last opened to each server, by `server_key`.
    servers: HashMap<String, Weak<Remote>>,
}

struct Job {
    view: TransferView,
    cancel: watch::Sender<bool>,
    go: Option<oneshot::Sender<()>>,
    answer: Option<oneshot::Sender<Answer>>,
    conflict: Option<TransferEvent>,
    /// Id of the latest conflict, which an answer must name.
    conflict_seq: u64,
    holds_slot: bool,
    last_emit: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
pub struct Answer {
    pub decision: Decision,
    pub apply_to_all: bool,
}

/// Why a job stopped before completing.
#[derive(Debug)]
pub enum Stop {
    Cancelled,
    Failed(FsError),
}

impl From<FsError> for Stop {
    fn from(e: FsError) -> Self {
        Self::Failed(e)
    }
}

pub struct Spec {
    pub connection_id: String,
    pub direction: Direction,
    pub source: String,
    pub target_dir: String,
    pub name: String,
    pub conflict: ConflictPolicy,
}

pub fn progress_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.duration_since(t) >= PROGRESS_INTERVAL)
}

fn lock(inner: &Inner) -> MutexGuard<'_, State> {
    // Critical sections only update in-memory bookkeeping and cannot leave it half-done.
    inner.state.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    fn job(&mut self, id: &str) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.view.id == id)
    }

    fn emit(&mut self, event: TransferEvent) {
        if let Some(emit) = &self.emit
            && !emit(event)
        {
            self.emit = None;
        }
    }

    fn emit_job(&mut self, id: &str) {
        let Some(job) = self.job(id) else { return };
        job.last_emit = Some(Instant::now());
        let transfer = job.view.clone();
        self.emit(TransferEvent::Updated {
            transfer: Box::new(transfer),
        });
    }

    fn pump(&mut self) {
        while self.running < MAX_RUNNING {
            let Some(id) = self
                .resuming
                .pop_front()
                .or_else(|| self.queued.pop_front())
            else {
                return;
            };
            let Some(job) = self.job(&id) else { continue };
            let Some(go) = job.go.take() else { continue };
            if go.send(()).is_err() {
                continue;
            }
            job.holds_slot = true;
            job.view.state = TransferState::Running;
            self.running += 1;
            self.emit_job(&id);
        }
    }

    fn release(&mut self, id: &str) {
        if let Some(job) = self.job(id)
            && std::mem::take(&mut job.holds_slot)
        {
            self.running -= 1;
        }
    }

    fn evict(&mut self) {
        let finished = self.jobs.iter().filter(|j| j.view.state.finished()).count();
        if finished <= MAX_FINISHED {
            return;
        }
        let mut excess = finished - MAX_FINISHED;
        let mut removed = Vec::new();
        self.jobs.retain(|j| {
            if excess > 0 && j.view.state.finished() {
                excess -= 1;
                removed.push(j.view.id.clone());
                return false;
            }
            true
        });
        self.emit(TransferEvent::Removed { job_ids: removed });
    }
}

/// A running job's handle on the queue: progress, conflict prompts, and stop signals.
pub struct Ctl {
    pub id: String,
    inner: Arc<Inner>,
    cancel: watch::Receiver<bool>,
    ended: watch::Receiver<Option<SessionEnd>>,
    /// The connection the job was queued on.
    connection: ConnectionTag,
}

impl Ctl {
    /// The shared channel. Fails when it is on another connection: one made with the same id may
    /// reach another server, before the end of the old one is known.
    pub async fn remote(&self, connection_id: &str) -> Result<Arc<Remote>, Stop> {
        let remote = self.check(self.conns().remote(connection_id)).await??;
        self.mine(&remote)?;
        Ok(remote)
    }

    /// A channel for this job, under the same rule.
    pub async fn lane(&self, connection_id: &str) -> Result<Option<Lane>, Stop> {
        let lane = self.check(self.conns().lane(connection_id)).await?;
        if let Some(lane) = &lane {
            self.mine(lane)?;
        }
        Ok(lane)
    }

    fn mine(&self, remote: &Remote) -> Result<(), Stop> {
        if remote.connection() == self.connection {
            Ok(())
        } else {
            Err(Stop::Failed(FsError::NotConnected))
        }
    }

    /// Runs `fut` unless the job is cancelled or its connection ends first.
    pub async fn check<F: Future>(&self, fut: F) -> Result<F::Output, Stop> {
        let mut cancel = self.cancel.clone();
        let mut ended = self.ended.clone();
        tokio::select! {
            biased;
            _ = cancel.wait_for(|c| *c) => Err(Stop::Cancelled),
            // An error means the sender is gone, which also means the connection is.
            _ = ended.wait_for(|e| e.is_some()) => Err(Stop::Failed(FsError::NotConnected)),
            v = fut => Ok(v),
        }
    }

    /// The stop a `check` would report now, for code that awaits without `check` because
    /// dropping its future would leave something behind.
    pub fn stopped(&self) -> Result<(), Stop> {
        if *self.cancel.borrow() {
            return Err(Stop::Cancelled);
        }
        if self.ended.borrow().is_some() || self.ended.has_changed().is_err() {
            return Err(Stop::Failed(FsError::NotConnected));
        }
        Ok(())
    }

    pub fn conns(&self) -> &Arc<dyn Connections> {
        &self.inner.conns
    }

    /// Applies `f` to the job's view and emits it, at most every `PROGRESS_INTERVAL`.
    pub fn progress(&self, f: impl FnOnce(&mut TransferView)) {
        let mut st = lock(&self.inner);
        let Some(job) = st.job(&self.id) else { return };
        f(&mut job.view);
        if progress_due(job.last_emit, Instant::now()) {
            st.emit_job(&self.id);
        }
    }

    /// Claims a path; `false` if it is claimed already.
    pub fn claim(&self, key: &str) -> bool {
        claim(&mut lock(&self.inner), key, &self.id)
    }

    pub fn journal(&self) -> &Arc<Journal> {
        &self.inner.journal
    }

    pub fn unclaim(&self, key: &str) {
        lock(&self.inner).claims.remove(key);
    }

    /// Cleans `server` once more, for a file this job left there and no longer claims: a
    /// connection made meanwhile was cleaned before the claim ended.
    pub fn left_on(&self, server: &str) {
        tokio::spawn(cleanup::on_server(self.inner.clone(), server.to_owned()));
    }

    /// Pauses the job until the user decides, giving its slot to the queue meanwhile.
    pub async fn ask(&self, path: &str, existing: &Meta, incoming: &Meta) -> Result<Answer, Stop> {
        let (tx, rx) = oneshot::channel();
        {
            let mut st = lock(&self.inner);
            st.release(&self.id);
            let Some(job) = st.job(&self.id) else {
                return Err(Stop::Cancelled);
            };
            job.conflict_seq += 1;
            let event = TransferEvent::Conflict {
                job_id: self.id.clone(),
                conflict_id: job.conflict_seq,
                path: path.to_owned(),
                existing_size: existing.size,
                existing_modified: existing.modified,
                incoming_size: incoming.size,
                incoming_modified: incoming.modified,
            };
            job.view.state = TransferState::WaitingConflict;
            job.answer = Some(tx);
            job.conflict = Some(event.clone());
            st.emit_job(&self.id);
            st.emit(event);
            st.pump();
        }
        let answer = self.check(rx).await?.map_err(|_| Stop::Cancelled)?;
        let (go_tx, go_rx) = oneshot::channel();
        {
            let mut st = lock(&self.inner);
            if let Some(job) = st.job(&self.id) {
                job.go = Some(go_tx);
            }
            st.resuming.push_back(self.id.clone());
            st.pump();
        }
        self.check(go_rx).await?.map_err(|_| Stop::Cancelled)?;
        Ok(answer)
    }
}

impl TransferManager {
    #[cfg(test)]
    pub fn new(conns: Arc<dyn Connections>) -> Self {
        Self::build(conns, None, None)
    }

    /// A queue whose journal of temporary files lives in `home`.
    #[cfg(test)]
    pub fn with_home(conns: Arc<dyn Connections>, home: &Path) -> Self {
        Self::build(conns, None, Some(home))
    }

    /// `home` is the app home, where the journal of temporary files is kept.
    pub fn with_observer(conns: Arc<dyn Connections>, finished: Finished, home: &Path) -> Self {
        Self::build(conns, Some(finished), Some(home))
    }

    fn build(conns: Arc<dyn Connections>, finished: Option<Finished>, home: Option<&Path>) -> Self {
        Self {
            inner: Arc::new(Inner {
                conns,
                state: Mutex::new(State::default()),
                finished,
                journal: Arc::new(Journal::new(home)),
            }),
        }
    }

    /// Removes the local temporary files interrupted runs left. For the start of the app.
    pub fn clean_local(&self) -> impl Future<Output = ()> + Send + use<> {
        cleanup::local(self.inner.clone())
    }

    /// Removes the temporary files interrupted uploads left on the server `remote` reached.
    pub fn clean_remote(&self, remote: Arc<Remote>) -> impl Future<Output = ()> + Send + use<> {
        cleanup::remote(self.inner.clone(), remote)
    }

    /// Replaces the subscription (a reloaded page subscribes again) and returns every job.
    /// Pending conflicts are sent again so the new page can answer them.
    pub fn subscribe(&self, emit: Emit) -> Vec<TransferView> {
        let mut st = lock(&self.inner);
        st.emit = Some(emit);
        let views = st.jobs.iter().map(|j| j.view.clone()).collect();
        let pending: Vec<TransferEvent> =
            st.jobs.iter().filter_map(|j| j.conflict.clone()).collect();
        for event in pending {
            st.emit(event);
        }
        views
    }

    pub fn unsubscribe(&self) {
        lock(&self.inner).emit = None;
    }

    /// Some job is queued, running or waiting for a conflict answer.
    pub fn has_active(&self) -> bool {
        lock(&self.inner)
            .jobs
            .iter()
            .any(|j| !j.view.state.finished())
    }

    /// Jobs queued, running or waiting for a conflict answer.
    pub fn active_count(&self) -> usize {
        lock(&self.inner)
            .jobs
            .iter()
            .filter(|j| !j.view.state.finished())
            .count()
    }

    #[cfg(test)]
    pub fn list(&self) -> Vec<TransferView> {
        lock(&self.inner)
            .jobs
            .iter()
            .map(|j| j.view.clone())
            .collect()
    }

    pub async fn enqueue(&self, req: EnqueueRequest) -> Result<Vec<String>, FsError> {
        if req.connection_id.trim().is_empty() {
            return Err(FsError::invalid(crate::text!(
                "errors.transfer.required",
                "{name} is required",
                name = "connectionId"
            )));
        }
        if req.sources.is_empty() || req.sources.len() > MAX_SOURCES {
            return Err(FsError::invalid(crate::text!(
                "errors.transfer.sourceCount",
                "a transfer takes 1 to {max} sources",
                max = MAX_SOURCES
            )));
        }
        let mut sources = Vec::with_capacity(req.sources.len());
        for raw in &req.sources {
            sources.push(source(req.direction, raw)?);
        }
        let local_target = match req.direction {
            Direction::Download => Some(local_dir(&req.target_dir)?),
            Direction::Upload => {
                sftp::normalize(&req.target_dir)?;
                None
            }
        };
        let remote = self.inner.conns.remote(&req.connection_id).await?;
        let ended = remote.ended();
        if ended.borrow().is_some() {
            return Err(FsError::NotConnected);
        }
        let target_dir = match local_target {
            Some(t) => t,
            None => remote.absolute(&req.target_dir)?,
        };
        let connection = remote.connection();
        drop(remote);

        let mut st = lock(&self.inner);
        let pending = st.jobs.iter().filter(|j| !j.view.state.finished()).count();
        if pending + sources.len() > MAX_PENDING {
            return Err(FsError::Other {
                code: "too_large",
                text: crate::text!(
                    "errors.transfer.queueFull",
                    "the transfer queue is too large to process"
                ),
            });
        }
        let mut ids = Vec::with_capacity(sources.len());
        for (path, name) in sources {
            let id = Uuid::new_v4().to_string();
            let (cancel, cancel_rx) = watch::channel(false);
            let (go, go_rx) = oneshot::channel();
            let view = TransferView {
                id: id.clone(),
                connection_id: req.connection_id.clone(),
                direction: req.direction,
                source: path.clone(),
                target_dir: target_dir.clone(),
                name: name.clone(),
                dest_name: name.clone(),
                state: TransferState::Queued,
                total_bytes: None,
                done_bytes: 0,
                total_files: None,
                done_files: 0,
                skipped: 0,
                error: None,
            };
            st.jobs.push(Job {
                view,
                cancel,
                go: Some(go),
                answer: None,
                conflict: None,
                conflict_seq: 0,
                holds_slot: false,
                last_emit: None,
            });
            st.queued.push_back(id.clone());
            st.emit_job(&id);
            let ctl = Ctl {
                id: id.clone(),
                inner: self.inner.clone(),
                cancel: cancel_rx,
                ended: ended.clone(),
                connection: connection.clone(),
            };
            let spec = Spec {
                connection_id: req.connection_id.clone(),
                direction: req.direction,
                source: path,
                target_dir: target_dir.clone(),
                name,
                conflict: req.conflict,
            };
            tokio::spawn(run_job(ctl, spec, go_rx));
            ids.push(id);
        }
        st.pump();
        Ok(ids)
    }

    /// Unknown ids are `not_found`; cancelling a finished job does nothing.
    pub fn cancel(&self, id: &str) -> Result<(), FsError> {
        let st = lock(&self.inner);
        let job = st
            .jobs
            .iter()
            .find(|j| j.view.id == id)
            .ok_or_else(|| FsError::Other {
                code: "not_found",
                text: crate::text!("errors.transfer.notFound", "the transfer was not found"),
            })?;
        if !job.view.state.finished() {
            job.cancel.send_replace(true);
        }
        Ok(())
    }

    /// `conflict_id` must name the conflict the job is waiting on, so a late answer to an
    /// earlier prompt never decides a later one.
    pub fn answer(
        &self,
        id: &str,
        conflict_id: u64,
        decision: Decision,
        apply_to_all: bool,
    ) -> Result<(), FsError> {
        let mut st = lock(&self.inner);
        let job = st.job(id).ok_or_else(|| FsError::Other {
            code: "not_found",
            text: crate::text!("errors.transfer.notFound", "the transfer was not found"),
        })?;
        let Some(tx) = job.answer.take_if(|_| job.conflict_seq == conflict_id) else {
            return Err(FsError::invalid(crate::text!(
                "errors.transfer.notWaiting",
                "the transfer is not waiting for this decision"
            )));
        };
        job.conflict = None;
        job.view.state = TransferState::Queued;
        let _ = tx.send(Answer {
            decision,
            apply_to_all,
        });
        st.emit_job(id);
        Ok(())
    }

    pub fn clear_finished(&self) {
        let mut st = lock(&self.inner);
        let mut removed = Vec::new();
        st.jobs.retain(|j| {
            let finished = j.view.state.finished();
            if finished {
                removed.push(j.view.id.clone());
            }
            !finished
        });
        if !removed.is_empty() {
            st.emit(TransferEvent::Removed { job_ids: removed });
        }
    }
}

/// Checked source path and its name, which becomes the name at the destination.
fn source(direction: Direction, raw: &str) -> Result<(String, String), FsError> {
    match direction {
        Direction::Upload => {
            let path = localfs::resolve(raw)?.ok_or_else(|| {
                FsError::invalid(crate::text!(
                    "errors.transfer.required",
                    "{name} is required",
                    name = "source"
                ))
            })?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| {
                    FsError::invalid(crate::text!(
                        "errors.transfer.localRoot",
                        "cannot transfer a root"
                    ))
                })?
                .to_owned();
            files::name(&name)?;
            Ok((localfs::display(&path)?, name))
        }
        Direction::Download => {
            let path = sftp::normalize(raw)?.ok_or_else(|| {
                FsError::invalid(crate::text!(
                    "errors.transfer.required",
                    "{name} is required",
                    name = "source"
                ))
            })?;
            if path == "/" {
                return Err(FsError::invalid(crate::text!(
                    "errors.transfer.remoteRoot",
                    "cannot transfer /"
                )));
            }
            let name = sftp::file_name(&path).to_owned();
            localfs::name(&name)?;
            Ok((path, name))
        }
    }
}

fn local_dir(raw: &str) -> Result<String, FsError> {
    let path = localfs::resolve(raw)?.ok_or_else(|| {
        FsError::invalid(crate::text!(
            "errors.transfer.required",
            "{name} is required",
            name = "targetDir"
        ))
    })?;
    localfs::display(&path)
}

async fn run_job(ctl: Ctl, spec: Spec, go: oneshot::Receiver<()>) {
    let (inner, id) = (ctl.inner.clone(), ctl.id.clone());
    let body = tokio::spawn(async move {
        match ctl.check(go).await {
            Ok(Ok(())) => job::run(&ctl, &spec).await,
            Ok(Err(_)) => Err(Stop::Cancelled),
            Err(stop) => Err(stop),
        }
    });
    // Run separately so a panic in the job still frees its slot and temp names below.
    let result = body.await.unwrap_or_else(|_| {
        Err(Stop::Failed(FsError::Other {
            code: "io",
            text: crate::text!(
                "errors.transfer.interrupted",
                "could not access the transfer"
            ),
        }))
    });
    lock(&inner).claims.retain(|_, owner| *owner != id);
    inner.settle().await;
    let mut st = lock(&inner);
    st.release(&id);
    st.queued.retain(|i| *i != id);
    st.resuming.retain(|i| *i != id);
    let mut finished = None;
    if let Some(job) = st.job(&id) {
        job.go = None;
        job.answer = None;
        job.conflict = None;
        match result {
            Ok(()) => job.view.state = TransferState::Done,
            Err(Stop::Cancelled) => job.view.state = TransferState::Cancelled,
            Err(Stop::Failed(e)) => {
                job.view.state = TransferState::Failed;
                job.view.error = Some(TransferError::from(&e));
            }
        }
        finished = Some(job.view.clone());
    }
    st.emit_job(&id);
    st.pump();
    st.evict();
    drop(st);
    if let (Some(observer), Some(view)) = (&inner.finished, finished) {
        observer(&view);
    }
}

#[cfg(test)]
pub(super) fn running_count(m: &TransferManager) -> usize {
    lock(&m.inner).running
}

/// What a job does once it released a file it left on `server`.
#[cfg(test)]
pub(super) async fn released_on(m: &TransferManager, server: &str) {
    cleanup::on_server(m.inner.clone(), server.to_owned()).await;
}

#[cfg(test)]
pub(super) fn claimed(m: &TransferManager, key: &str) -> bool {
    lock(&m.inner).claims.contains_key(key)
}

/// Claims a path as a running job does.
#[cfg(test)]
pub(super) fn claim_path<'a>(m: &'a TransferManager, key: &str) -> Claim<'a> {
    m.inner.claim(key.to_owned()).expect("the path is free")
}
