use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};

use super::journal::{Journal, local_id, server_key};
use super::manager::{Ctl, MAX_FILES, Spec, Stop};
use super::names::{is_temp, numbered, temp_name};
use super::pace::Pace;
use super::side::{
    Meta, Side, blocking, create_local_temp, dir_mode, file_mode, local_path, open_source,
    set_local_mode,
};
use super::types::{ConflictPolicy, Decision, Direction};
use crate::files::{EntryKind, FsError, MAX_DEPTH, MAX_PATH_BYTES};
use crate::localfs;
use crate::sftp::{Lane, Remote};

/// Bytes per SFTP request.
pub const CHUNK: usize = 64 * 1024;
/// Bytes per read once a server gave less than `CHUNK`: many give 32 KiB at most.
const SMALL_CHUNK: usize = 32 * 1024;
/// Bytes a job may have in flight, as many as the window of its SSH channel lets through in a
/// round trip.
const MAX_IN_FLIGHT: usize = 2 * 1024 * 1024;
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const PLACE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RENAMES: u32 = 1000;
const MAX_ATTEMPTS: usize = 8;
/// Temp names tried per file. Each is random, so a second one is hardly ever needed.
const MAX_TEMPS: u32 = 3;
/// Total bytes of paths a scan may hold, against a server listing huge trees of long names.
pub const MAX_PATH_TOTAL: usize = 64 * 1024 * 1024;
/// How far a download may read past the size the server reported (a file still growing).
pub const GROWTH_MARGIN: u64 = 64 * 1024 * 1024;

struct Item {
    parent: Option<usize>,
    name: String,
    src: String,
    /// Length of the destination path without renames.
    dest_len: usize,
    meta: Meta,
}

struct Plan {
    items: Vec<Item>,
    files: u64,
    bytes: u64,
    skipped: u64,
}

pub async fn run(ctl: &Ctl, spec: &Spec) -> Result<(), Stop> {
    let shared = ctl.remote(&spec.connection_id).await?;
    let lane = ctl.lane(&spec.connection_id).await?;
    let remote = lane.as_deref().unwrap_or(&shared).clone();
    let remote_side = Side::Remote(remote.clone());
    let (src, dst) = match spec.direction {
        Direction::Upload => (Side::Local, remote_side),
        Direction::Download => (remote_side, Side::Local),
    };
    match ctl.check(dst.stat_dest(&spec.target_dir)).await?? {
        Some(m) if m.kind == EntryKind::Dir => {}
        Some(_) => {
            return Err(FsError::invalid(crate::text!(
                "errors.transfer.notDirectory",
                "{path} is not a directory",
                path = spec.target_dir.as_str()
            ))
            .into());
        }
        None => return Err(FsError::NotFound(spec.target_dir.clone()).into()),
    }
    let plan = scan(ctl, &src, &dst, spec).await?;
    drop(src);
    ctl.progress(|v| {
        v.total_files = Some(plan.files);
        v.total_bytes = Some(plan.bytes);
        v.skipped = plan.skipped;
    });
    let server = match spec.direction {
        Direction::Upload => server_key(remote.identity()),
        Direction::Download => None,
    };
    let mut runner = Runner {
        ctl,
        dst,
        server,
        remote,
        shared,
        lane,
        unanswered: false,
        connection_id: &spec.connection_id,
        direction: spec.direction,
        policy: spec.conflict,
        target: spec.target_dir.clone(),
        held: Vec::new(),
        pace: Pace::new(MAX_IN_FLIGHT / CHUNK),
        read_len: CHUNK,
        answered: watch::Sender::new(Instant::now()),
    };
    runner.transfer(&plan).await?;
    // Only here: a stopped job can have requests under way on its channel, which is closed.
    runner.leave_lane();
    Ok(())
}

async fn scan(ctl: &Ctl, src: &Side, dst: &Side, spec: &Spec) -> Result<Plan, Stop> {
    let mut plan = Plan {
        items: Vec::new(),
        files: 0,
        bytes: 0,
        skipped: 0,
    };
    let root = ctl
        .check(src.stat_source(&spec.source))
        .await??
        .ok_or_else(|| FsError::NotFound(spec.source.clone()))?;
    match root.kind {
        EntryKind::File => {
            plan.files = 1;
            plan.bytes = root.size.unwrap_or(0);
        }
        EntryKind::Dir => {}
        _ => {
            plan.skipped = 1;
            return Ok(plan);
        }
    }
    plan.items.push(Item {
        parent: None,
        name: spec.name.clone(),
        src: spec.source.clone(),
        dest_len: spec.target_dir.len() + 1 + spec.name.len(),
        meta: root,
    });
    let mut path_bytes = spec.source.len();
    let mut stack = if root.kind == EntryKind::Dir {
        vec![(0usize, 0usize)]
    } else {
        Vec::new()
    };
    while let Some((idx, depth)) = stack.pop() {
        if depth >= MAX_DEPTH {
            return Err(FsError::TooLarge(plan.items[idx].src.clone()).into());
        }
        let dir = ctl
            .check(src.enter(&plan.items[idx].src, idx == 0))
            .await??;
        let (mut children, dropped) = ctl.check(src.children(&dir)).await??;
        plan.skipped = plan.skipped.saturating_add(dropped);
        children.sort_by(|a, b| a.name.cmp(&b.name));
        plan.items[idx].src = dir.clone();
        let parent_len = plan.items[idx].dest_len;
        for child in children {
            let Some(name) = child.name else {
                plan.skipped += 1;
                continue;
            };
            let wanted = matches!(child.meta.kind, EntryKind::File | EntryKind::Dir);
            if !wanted || is_temp(&name) || !dst.valid_name(&name) {
                plan.skipped += 1;
                continue;
            }
            let path = src.join(&dir, &name);
            let dest_len = parent_len + 1 + name.len();
            if path.len() > MAX_PATH_BYTES || dest_len > MAX_PATH_BYTES {
                plan.skipped += 1;
                continue;
            }
            path_bytes = path_bytes.saturating_add(path.len() + name.len());
            if plan.items.len() > MAX_FILES * 2 || path_bytes > MAX_PATH_TOTAL {
                return Err(FsError::TooLarge(spec.source.clone()).into());
            }
            if child.meta.kind == EntryKind::File {
                plan.files += 1;
                plan.bytes = plan.bytes.saturating_add(child.meta.size.unwrap_or(0));
                if plan.files > MAX_FILES as u64 {
                    return Err(FsError::TooLarge(spec.source.clone()).into());
                }
            }
            plan.items.push(Item {
                parent: Some(idx),
                src: path,
                name,
                dest_len,
                meta: child.meta,
            });
            if child.meta.kind == EntryKind::Dir {
                stack.push((plan.items.len() - 1, depth + 1));
            }
        }
    }
    Ok(plan)
}

/// Aborts the task when dropped, so a stopped job leaves no request behind.
struct Task<T>(JoinHandle<T>);

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T> Future for Task<T> {
    type Output = Result<T, FsError>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(cx)
            .map(|r| r.map_err(|_| FsError::Network))
    }
}

/// A request under way, which gives its answer with the time it took.
struct Request<T> {
    sent: Instant,
    task: Task<(Duration, Result<T, FsError>)>,
}

struct Read {
    /// Round of the pace it was sent in.
    round: u32,
    offset: u64,
    len: usize,
    request: Request<Option<Vec<u8>>>,
}

enum Placed {
    Done,
    Skipped,
}

/// What became of a temporary file, so cleanup never removes one this job did not make.
#[derive(Default)]
struct Temp {
    created: bool,
    /// Its entry in the journal.
    entry: Option<u64>,
}

#[derive(PartialEq)]
enum TempEnd {
    /// Placed, removed or never ours.
    Gone,
    /// Nothing to remove. A server that answers out of order can still be making it.
    Missing,
    Left,
}

struct Runner<'a> {
    ctl: &'a Ctl,
    dst: Side,
    /// Key of the server uploads go to in the journal; `None` when it cannot be told apart.
    server: Option<String>,
    /// The channel in use: the job's own, or the shared one.
    remote: Arc<Remote>,
    shared: Arc<Remote>,
    lane: Option<Lane>,
    /// A request was given up on `lane`, which then serves no other job.
    unanswered: bool,
    connection_id: &'a str,
    direction: Direction,
    policy: ConflictPolicy,
    /// The job's target directory, below which local files are created only in real
    /// directories.
    target: String,
    /// Destinations claimed for the item being copied.
    held: Vec<String>,
    /// Kept from one file to the next, as they share the link.
    pace: Pace,
    /// Bytes per read.
    read_len: usize,
    /// When a read or a write was last answered.
    answered: watch::Sender<Instant>,
}

impl Runner<'_> {
    /// Sends a read or a write, which has no time limit of its own.
    async fn request<T: Send + 'static>(
        &self,
        answer: impl Future<Output = Result<T, FsError>> + Send + 'static,
    ) -> Request<T> {
        let sent = Instant::now();
        let mut answer = Box::pin(answer);
        // Polled once here, which sends it: tasks start in any order, and requests are to leave
        // in the order of the file.
        let first = poll_fn(|cx| Poll::Ready(answer.as_mut().poll(cx))).await;
        let answered = self.answered.clone();
        let task = Task(tokio::spawn(async move {
            let answer = match first {
                Poll::Ready(answer) => answer,
                Poll::Pending => answer.await,
            };
            let now = Instant::now();
            answered.send_replace(now);
            (now - sent, answer)
        }));
        Request { sent, task }
    }

    /// Waits as long as the server answers: on a link that turned slow, the last of many requests
    /// takes longer than the time a single one has.
    async fn answer<T>(&self, mut request: Request<T>) -> Result<(Duration, T), Stop> {
        let limit = self.remote.request_timeout();
        loop {
            let heard = request.sent.max(*self.answered.borrow());
            match self
                .ctl
                .check(timeout_at(heard + limit, &mut request.task))
                .await?
            {
                Ok(done) => {
                    let (took, answer) = done?;
                    return Ok((took, answer?));
                }
                Err(_) if *self.answered.borrow() > heard => {}
                Err(_) => return Err(self.remote.no_answer().into()),
            }
        }
    }

    /// Changes channels. Only while no remote file is open.
    fn switch(&mut self, remote: Arc<Remote>) {
        if matches!(self.dst, Side::Remote(_)) {
            self.dst = Side::Remote(remote.clone());
        }
        self.remote = remote;
    }

    /// Leaves the job's own channel to the next one.
    fn leave_lane(&mut self) {
        if let Some(lane) = self.lane.take() {
            self.switch(self.shared.clone());
            if !std::mem::take(&mut self.unanswered) {
                lane.give_back();
            }
        }
    }

    async fn take_lane(&mut self) -> Result<(), Stop> {
        self.lane = self.ctl.lane(self.connection_id).await?;
        self.unanswered = false;
        let remote = match self.lane.as_deref() {
            Some(lane) => lane.clone(),
            None => {
                // The one the job knows may have broken while it waited.
                self.shared = self.ctl.remote(self.connection_id).await?;
                self.shared.clone()
            }
        };
        self.switch(remote);
        Ok(())
    }

    async fn transfer(&mut self, plan: &Plan) -> Result<(), Stop> {
        let mut dests: Vec<Option<String>> = Vec::with_capacity(plan.items.len());
        for item in &plan.items {
            let parent = match item.parent {
                None => Some(self.target.clone()),
                Some(p) => dests[p].clone(),
            };
            let Some(parent) = parent else {
                if item.meta.kind == EntryKind::File {
                    self.skip_file(&item.meta);
                }
                dests.push(None);
                continue;
            };
            if item.meta.kind == EntryKind::Dir {
                let dest = self.place_dir(&parent, item).await?;
                dests.push(dest);
            } else {
                self.file(&parent, item).await?;
                dests.push(None);
            }
            // After an error, the end of the job releases them.
            self.release();
        }
        Ok(())
    }

    fn skip_file(&self, meta: &Meta) {
        let size = meta.size.unwrap_or(0);
        self.ctl.progress(|v| {
            v.skipped += 1;
            v.total_files = v.total_files.map(|t| t.saturating_sub(1));
            v.total_bytes = v.total_bytes.map(|t| t.saturating_sub(size));
        });
    }

    async fn decide(
        &mut self,
        dest: &str,
        existing: &Meta,
        incoming: &Meta,
    ) -> Result<Decision, Stop> {
        Ok(match self.policy {
            ConflictPolicy::Overwrite => Decision::Overwrite,
            ConflictPolicy::Skip => Decision::Skip,
            ConflictPolicy::Rename => Decision::Rename,
            ConflictPolicy::Ask => {
                // The slot goes to another job meanwhile, and the channel with it.
                self.leave_lane();
                let answer = self.ctl.ask(dest, existing, incoming).await?;
                self.take_lane().await?;
                if answer.apply_to_all {
                    self.policy = answer.decision.into();
                }
                answer.decision
            }
        })
    }

    /// Key of a temp file or a destination in the claims.
    fn key(&self, path: &str) -> String {
        // Not keyed by connection: two connections may reach the same server path.
        match self.dst {
            Side::Local => format!("local:{path}"),
            Side::Remote(_) => format!("remote:{path}"),
        }
    }

    /// Claims a destination until `release`, so that no other job picks it as a free name.
    /// `false` when a job already writes to it.
    fn hold(&mut self, dest: &str) -> bool {
        let key = self.key(dest);
        let free = self.ctl.claim(&key);
        if free {
            self.held.push(key);
        }
        free
    }

    fn release(&mut self) {
        for key in self.held.drain(..) {
            self.ctl.unclaim(&key);
        }
    }

    /// Reports the name a "keep both" answer gave the job's top-level item.
    fn renamed(&self, item: &Item, name: String) {
        if item.parent.is_none() {
            self.ctl.progress(|v| v.dest_name = name);
        }
    }

    /// The first free `name (n)` in `parent`, held for this job.
    async fn free_name(
        &mut self,
        parent: &str,
        name: &str,
        is_dir: bool,
    ) -> Result<(String, String), Stop> {
        for n in 1..=MAX_RENAMES {
            let candidate = numbered(name, n, is_dir);
            if !self.dst.valid_name(&candidate) {
                return Err(FsError::invalid(crate::text!(
                    "errors.transfer.noFreeName",
                    "no free name for {name}",
                    name = name
                ))
                .into());
            }
            let path = self.dst.join(parent, &candidate);
            if !self.hold(&path) {
                continue;
            }
            if self.ctl.check(self.dst.stat_dest(&path)).await??.is_none() {
                return Ok((path, candidate));
            }
            if let Some(key) = self.held.pop() {
                self.ctl.unclaim(&key);
            }
        }
        Err(FsError::AlreadyExists(self.dst.join(parent, name)).into())
    }

    /// Destination of a directory, `None` when it is skipped with its content. Existing
    /// directories are merged.
    async fn place_dir(&mut self, parent: &str, item: &Item) -> Result<Option<String>, Stop> {
        let mut dest = self.dst.join(parent, &item.name);
        let mode = dir_mode(item.meta.mode);
        for _ in 0..MAX_ATTEMPTS {
            match self.ctl.check(self.dst.stat_dest(&dest)).await?? {
                Some(m) if m.kind == EntryKind::Dir => return Ok(Some(dest)),
                None => match self
                    .ctl
                    .check(self.dst.mkdir(&dest, mode, &self.target))
                    .await?
                {
                    Ok(()) => return Ok(Some(dest)),
                    Err(FsError::AlreadyExists(_)) => {}
                    Err(e) => return Err(e.into()),
                },
                Some(existing) => match self.decide(&dest, &existing, &item.meta).await? {
                    Decision::Overwrite => self.ctl.check(self.dst.remove(&dest)).await??,
                    Decision::Skip => return Ok(None),
                    Decision::Rename => {
                        let name;
                        (dest, name) = self.free_name(parent, &item.name, true).await?;
                        self.renamed(item, name);
                    }
                },
            }
        }
        Err(FsError::Io(dest).into())
    }

    async fn file(&mut self, parent: &str, item: &Item) -> Result<(), Stop> {
        let mut dest = self.dst.join(parent, &item.name);
        let mut name = item.name.clone();
        let mut replaced = None;
        if let Some(existing) = self.ctl.check(self.dst.stat_dest(&dest)).await?? {
            match self.decide(&dest, &existing, &item.meta).await? {
                Decision::Overwrite if existing.kind == EntryKind::Dir => {
                    return Err(FsError::AlreadyExists(dest).into());
                }
                Decision::Overwrite => replaced = Some(existing),
                Decision::Skip => {
                    self.skip_file(&item.meta);
                    return Ok(());
                }
                Decision::Rename => {
                    (dest, name) = self.free_name(parent, &item.name, false).await?;
                    self.renamed(item, name.clone());
                }
            }
        }
        // Held already after a rename. Two jobs may write to one destination: the second finds
        // the first one's file there when it places its own.
        self.hold(&dest);
        let mode = file_mode(replaced.as_ref(), item.meta.mode);
        for _ in 0..MAX_TEMPS {
            let temp = self.dst.join(parent, &temp_name(&name));
            let key = self.key(&temp);
            if !self.ctl.claim(&key) {
                continue;
            }
            let mut state = Temp::default();
            let result = self
                .write_and_place(
                    item,
                    parent,
                    &temp,
                    dest.clone(),
                    replaced.is_some(),
                    mode,
                    &mut state,
                )
                .await;
            let end = if state.created && !matches!(result, Ok(Placed::Done)) {
                self.remove_temp(&temp).await
            } else {
                TempEnd::Gone
            };
            if let Some(entry) = state.entry {
                match end {
                    TempEnd::Gone => _ = self.journal(move |j| j.done(entry)).await,
                    TempEnd::Missing => _ = self.journal(move |j| j.missing(entry)).await,
                    TempEnd::Left => {}
                }
            }
            self.ctl.unclaim(&key);
            if let Some(server) = self.server.as_deref().filter(|_| end == TempEnd::Left) {
                self.ctl.left_on(server);
            }
            match result {
                Err(Stop::Failed(FsError::AlreadyExists(p))) if !state.created && p == temp => {
                    continue;
                }
                Ok(Placed::Done) => self.ctl.progress(|v| v.done_files += 1),
                Ok(Placed::Skipped) => self.skip_file(&item.meta),
                Err(stop) => return Err(stop),
            }
            return Ok(());
        }
        Err(FsError::AlreadyExists(dest).into())
    }

    /// Runs journal I/O on the blocking pool. A failure never fails the transfer.
    async fn journal<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Journal) -> T + Send + 'static,
    ) -> Option<T> {
        let journal = self.ctl.journal().clone();
        blocking(move || Ok(f(&journal))).await.ok()
    }

    /// After a lost connection the temp file stays, for the cleanup of a later connection.
    async fn remove_temp(&mut self, temp: &str) -> TempEnd {
        if matches!(self.dst, Side::Remote(_)) && self.remote.ended().borrow().is_some() {
            return TempEnd::Left;
        }
        let removed = timeout(CLEANUP_TIMEOUT, self.dst.remove(temp)).await;
        self.unanswered |= removed.is_err();
        match removed {
            Ok(Ok(())) => TempEnd::Gone,
            Ok(Err(FsError::NotFound(_))) => TempEnd::Missing,
            _ => TempEnd::Left,
        }
    }

    /// Sets `state.created` once the temp file exists, or may exist.
    #[allow(clippy::too_many_arguments)]
    async fn write_and_place(
        &mut self,
        item: &Item,
        parent: &str,
        temp: &str,
        mut dest: String,
        mut replace: bool,
        mode: u32,
        state: &mut Temp,
    ) -> Result<Placed, Stop> {
        if self.ctl.check(self.dst.stat_dest(temp)).await??.is_some() {
            return Err(FsError::AlreadyExists(temp.to_owned()).into());
        }
        let copied = match self.direction {
            Direction::Upload => self.upload(&item.src, temp, mode, state).await?,
            Direction::Download => self.download(item, temp, mode, state).await?,
        };
        if !copied {
            return Ok(Placed::Skipped);
        }
        for _ in 0..MAX_ATTEMPTS {
            // Not interruptible: dropped midway, a replace could lose the original file (and a
            // local rename keeps running on the blocking pool while cleanup removes the temp).
            // A cancel is honoured before this point; once placed, the file is done.
            let placed = timeout(PLACE_TIMEOUT, self.dst.rename(temp, &dest, replace))
                .await
                .unwrap_or_else(|_| Err(FsError::Io(dest.clone())));
            match placed {
                Ok(()) => return Ok(Placed::Done),
                // Something appeared at the destination while the data was copied.
                Err(FsError::AlreadyExists(_)) if !replace => {
                    let Some(existing) = self.ctl.check(self.dst.stat_dest(&dest)).await?? else {
                        continue;
                    };
                    match self.decide(&dest, &existing, &item.meta).await? {
                        Decision::Overwrite if existing.kind == EntryKind::Dir => {
                            return Err(FsError::AlreadyExists(dest).into());
                        }
                        Decision::Overwrite => replace = true,
                        Decision::Skip => return Ok(Placed::Skipped),
                        Decision::Rename => {
                            let name;
                            (dest, name) = self.free_name(parent, &item.name, false).await?;
                            self.renamed(item, name);
                        }
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(FsError::AlreadyExists(dest).into())
    }

    /// `false` when the source is no longer a regular file.
    async fn upload(
        &mut self,
        src: &str,
        temp: &str,
        mode: u32,
        state: &mut Temp,
    ) -> Result<bool, Stop> {
        let ctl = self.ctl;
        let path = local_path(src);
        let Some(file) = ctl.check(blocking(move || open_source(&path))).await?? else {
            return Ok(false);
        };
        let mut file = tokio::fs::File::from_std(file);
        if let Some(server) = self.server.clone() {
            let path = temp.to_owned();
            state.entry = self
                .journal(move |j| j.begin(Some(&server), &path))
                .await
                .flatten();
        }
        // Not under `check`: dropped, the open could leave a handle on the server. It has its
        // own request timeout.
        let created = self.remote.create_exclusive(temp).await;
        // Without an answer the file may be there. The name is random and was free, so a file
        // there is this one.
        let unanswered = created.as_ref().is_err_and(|e| e.unanswered);
        state.created = created.is_ok() || unanswered;
        if let Some(entry) = state.entry.filter(|_| state.created) {
            self.journal(move |j| {
                if unanswered {
                    j.maybe_made(entry);
                } else {
                    j.made(entry, None);
                }
            })
            .await;
        }
        let handle = created.map_err(|e| e.error)?;
        let result = async {
            ctl.stopped()?;
            self.send(&mut file, src, &handle, temp).await?;
            self.remote.set_handle_mode(&handle, mode, temp).await?;
            Ok::<_, Stop>(())
        }
        .await;
        let closed = timeout(CLEANUP_TIMEOUT, self.remote.close_handle(&handle, temp)).await;
        result?;
        // Closing a dead session reports nothing, and placing the file cannot be stopped.
        ctl.stopped()?;
        match closed {
            Ok(Ok(())) => Ok(true),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(FsError::Network.into()),
        }
    }

    async fn send(
        &mut self,
        file: &mut tokio::fs::File,
        src: &str,
        handle: &str,
        temp: &str,
    ) -> Result<(), Stop> {
        let ctl = self.ctl;
        let mut inflight: VecDeque<(u32, usize, Request<()>)> = VecDeque::new();
        let mut offset = 0u64;
        loop {
            let mut buf = vec![0u8; CHUNK];
            let mut n = 0;
            while n < CHUNK {
                let read = ctl
                    .check(file.read(&mut buf[n..]))
                    .await?
                    .map_err(|e| localfs::fail(e, &local_path(src)))?;
                if read == 0 {
                    break;
                }
                n += read;
            }
            if n > 0 {
                buf.truncate(n);
                let (r, h, p) = (self.remote.clone(), handle.to_owned(), temp.to_owned());
                let round = self.pace.sent(inflight.len() + 1);
                let request = self
                    .request(async move { r.write_waiting(&h, offset, buf, &p).await })
                    .await;
                inflight.push_back((round, n, request));
                offset = offset.saturating_add(n as u64);
            }
            let last = n < CHUNK;
            while inflight.len() >= self.pace.window() || (last && !inflight.is_empty()) {
                let Some((round, len, request)) = inflight.pop_front() else {
                    break;
                };
                let (took, ()) = self.answer(request).await?;
                if len == CHUNK {
                    self.pace.answered(round, took);
                }
                ctl.progress(|v| v.done_bytes = v.done_bytes.saturating_add(len as u64));
            }
            if last {
                return Ok(());
            }
        }
    }

    /// `false` when the source is no longer a regular file.
    async fn download(
        &mut self,
        item: &Item,
        temp: &str,
        mode: u32,
        state: &mut Temp,
    ) -> Result<bool, Stop> {
        let ctl = self.ctl;
        let src = item.src.as_str();
        match ctl.check(self.remote.stat_link(src)).await?? {
            Some(m) if m.kind == EntryKind::File => {}
            _ => return Ok(false),
        }
        // Not under `check`: dropped, the open could leave a handle on the server.
        let handle = self.remote.open_read(src).await?;
        let result = async {
            ctl.stopped()?;
            // `open` follows links; the handle shows what was actually opened.
            let opened = ctl.check(self.remote.stat_handle(&handle, src)).await??;
            if opened.kind != EntryKind::File {
                return Ok(false);
            }
            let size = opened.size.or(item.meta.size);
            let (root, path) = (local_path(&self.target), local_path(temp));
            // Not under `check`: a cancel would leave the blocking create running and its file
            // behind, with `state.created` never set.
            let (journal, name) = (ctl.journal().clone(), temp.to_owned());
            let (entry, file) = blocking(move || {
                let entry = journal.begin(None, &name);
                let file = create_local_temp(&root, &path);
                if let (Some(entry), Ok(file)) = (entry, &file)
                    && let Some(id) = local_id(file)
                {
                    journal.made(entry, Some(id));
                }
                Ok((entry, file))
            })
            .await?;
            state.entry = entry;
            let file = file?;
            state.created = true;
            ctl.stopped()?;
            let mut file = tokio::fs::File::from_std(file);
            let received = self.receive(&mut file, src, &handle, temp, size).await;
            let flushed = file.flush().await;
            received?;
            flushed.map_err(|e| localfs::fail(e, &local_path(temp)))?;
            set_local_mode(&file, mode, temp).await?;
            Ok(true)
        }
        .await;
        let closed = timeout(CLEANUP_TIMEOUT, self.remote.close_handle(&handle, src)).await;
        self.unanswered |= closed.is_err();
        result
    }

    /// Reads to the end of the file, which may have grown past `size`. Fails with `too_large` far
    /// past it, so a server cannot fill the disk.
    async fn receive(
        &mut self,
        file: &mut tokio::fs::File,
        src: &str,
        handle: &str,
        temp: &str,
        size: Option<u64>,
    ) -> Result<(), Stop> {
        let ctl = self.ctl;
        let limit = size.unwrap_or(0).saturating_add(GROWTH_MARGIN);
        // One read is sent at the expected end, to see that it is the end.
        let mut end = size.unwrap_or(u64::MAX);
        let mut inflight: VecDeque<Read> = VecDeque::new();
        let mut next = 0u64;
        let mut received = 0u64;
        // The last read gave less than asked. Holds whether all of it was expected to be there.
        let mut short: Option<bool> = None;
        loop {
            // After a short read, what follows is sent for alone: it may be nothing.
            let window = match short {
                Some(_) => 1,
                None => self.pace.window(),
            };
            // The read at the end goes with the last data: waiting would cost small files a
            // round trip.
            while next <= end && (inflight.len() < window || next == end) {
                let (r, h, p) = (self.remote.clone(), handle.to_owned(), src.to_owned());
                let offset = next;
                let len = match usize::try_from(end - offset) {
                    Ok(left @ 1..) => left.min(self.read_len),
                    _ => self.read_len,
                };
                let counts = usize::from(offset < end);
                inflight.push_back(Read {
                    round: self.pace.sent(inflight.len() + counts),
                    offset,
                    len,
                    request: self
                        .request(async move { r.read_waiting(&h, offset, len as u32, &p).await })
                        .await,
                });
                next = next.saturating_add(len as u64);
            }
            let Some(read) = inflight.pop_front() else {
                return Ok(());
            };
            let (took, Some(data)) = self.answer(read.request).await? else {
                return Ok(());
            };
            if data.is_empty() {
                return Ok(());
            }
            let len = data.len() as u64;
            received = received.saturating_add(len);
            if received > limit {
                return Err(FsError::TooLarge(src.to_owned()).into());
            }
            ctl.check(file.write_all(&data))
                .await?
                .map_err(|e| localfs::fail(e, &local_path(temp)))?;
            ctl.progress(|v| v.done_bytes = v.done_bytes.saturating_add(len));
            if read.offset >= end {
                end = u64::MAX;
            }
            if short.take() == Some(true) && self.read_len > SMALL_CHUNK {
                // The file went on after it, so the server gives no more than that at once. Each
                // short read loses what was sent after it, so the next ones ask for less.
                self.read_len = SMALL_CHUNK;
                self.pace = Pace::new(MAX_IN_FLIGHT / SMALL_CHUNK);
            }
            if data.len() < read.len {
                // It leaves a gap before the requests already sent; ask again from the end of
                // what arrived.
                inflight.clear();
                next = read.offset.saturating_add(len);
                short = Some(read.offset < size.unwrap_or(0));
            } else if read.len == self.read_len {
                self.pace.answered(read.round, took);
            }
        }
    }
}
