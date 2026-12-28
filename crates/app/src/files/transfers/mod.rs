//! The upload and download queue: one app-wide [`TransferQueue`] mirrors the core
//! `TransferManager`, asks the user about conflicts (one dialog at a time) and reports
//! failures. Each files tab shows the jobs of its connection in a [`panel::TransferPanel`].

mod conflict;
pub mod panel;
pub mod view;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use carapace_core::error::CommandError;
use carapace_core::transfer::{
    ConflictPolicy, Decision, Direction, EnqueueRequest, TransferEvent, TransferView,
};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, SharedString, Task, Window,
};

use super::dialogs::file_names;
use super::path::Side;
use crate::backend::BackendExt;
use crate::i18n::{error_text, t, tf};
use crate::ui::notice;

/// A conflict the core waits on: the destination exists.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub job_id: String,
    pub conflict_id: u64,
    pub path: String,
    pub existing_size: Option<u64>,
    pub existing_modified: Option<i64>,
    pub incoming_size: Option<u64>,
    pub incoming_modified: Option<i64>,
}

/// Events taken at once from the core.
const MAX_EVENTS: usize = 256;

struct Prompt {
    conflict: Conflict,
    window: AnyWindowHandle,
    dialog: Option<DialogId>,
}

/// The failed transfers of a connection since it last had none active.
#[derive(Default)]
struct Batch {
    failed: Vec<Failed>,
    /// Failures the notice does not show yet.
    untold: bool,
    /// The connection has no active transfer left: its next failure starts a new batch.
    over: bool,
}

struct Failed {
    job_id: String,
    name: String,
    reason: SharedString,
}

/// The notice of the failed transfers of a connection, by connection id.
struct FailedTransfers;

pub struct TransferQueue {
    jobs: Vec<TransferView>,
    /// Bumped per destination directory each time a job writing into it finishes.
    revisions: HashMap<String, u64>,
    conflicts: VecDeque<Conflict>,
    prompt: Option<Prompt>,
    /// Jobs whose top-level item is written, unless a conflict on it is skipped.
    keeps_name: HashSet<String>,
    /// The failures told by the notice of each connection, by connection id.
    batches: HashMap<String, Batch>,
    _listen: Task<()>,
}

struct GlobalQueue(Entity<TransferQueue>);

impl Global for GlobalQueue {}

/// The key of a destination directory: local paths are shared by every connection.
pub fn dir_key(connection_id: &str, side: Side, dir: &str) -> String {
    match side {
        Side::Local => format!("local|{dir}"),
        Side::Remote => format!("remote|{connection_id}|{dir}"),
    }
}

pub fn target_side(direction: Direction) -> Side {
    match direction {
        Direction::Upload => Side::Remote,
        Direction::Download => Side::Local,
    }
}

/// A finished job never goes back to an active state: events may arrive after the snapshot.
fn newer(previous: Option<&TransferView>, next: TransferView) -> Option<TransferView> {
    match previous {
        Some(p) if p.state.finished() && !next.state.finished() => None,
        Some(p) if *p == next => None,
        _ => Some(next),
    }
}

/// Title and body of the notice for `failed`. Files that failed for the same reason share a line.
fn failed_text(failed: &[Failed]) -> (SharedString, SharedString) {
    const NAMES: usize = 3;
    let title = match failed {
        [_] => t("transfers.queue.failedOneTitle", "Transfer failed"),
        _ => tf(
            "transfers.queue.failedManyTitle",
            "{count, plural, one {1 transfer failed} other {# transfers failed}}",
            &[("count", &failed.len().to_string())],
        ),
    };
    let mut reasons: Vec<(&SharedString, Vec<&str>)> = Vec::new();
    for f in failed {
        match reasons.iter_mut().find(|(reason, _)| *reason == &f.reason) {
            Some((_, names)) => names.push(&f.name),
            None => reasons.push((&f.reason, vec![&f.name])),
        }
    }
    let lines: Vec<String> = reasons
        .into_iter()
        .map(|(reason, names)| {
            let names = file_names(&names, NAMES);
            let args = [("name", names.as_str()), ("reason", reason.as_ref())];
            tf("transfers.queue.failedOne", "{name}: {reason}", &args).to_string()
        })
        .collect();
    (title, lines.join("\n").into())
}

/// Shows an error notification in the main window.
pub fn notify_error(title: SharedString, message: SharedString, cx: &mut App) {
    crate::ui::notify(notice::error(message).title(title), cx);
}

impl TransferQueue {
    pub fn global(cx: &mut App) -> Entity<TransferQueue> {
        if let Some(queue) = cx.try_global::<GlobalQueue>() {
            return queue.0.clone();
        }
        let queue = cx.new(TransferQueue::new);
        cx.set_global(GlobalQueue(queue.clone()));
        queue
    }

    pub fn existing(cx: &App) -> Option<Entity<TransferQueue>> {
        cx.try_global::<GlobalQueue>().map(|q| q.0.clone())
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let (tx, rx) = mpsc::unbounded();
        let mut rx = rx.ready_chunks(MAX_EVENTS);
        let snapshot = cx
            .backend()
            .transfers
            .subscribe(Arc::new(move |event| tx.unbounded_send(event).is_ok()));
        let listen = cx.spawn(async move |this, cx| {
            // Events that came together are applied before their failures are told, so that a
            // lost connection is announced once and not once per transfer.
            while let Some(events) = rx.next().await {
                for event in events {
                    let _ = this.update(cx, |queue, cx| queue.on_event(event, cx));
                }
                if this.update(cx, |q, cx| q.tell_failures(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            jobs: snapshot,
            revisions: HashMap::new(),
            conflicts: VecDeque::new(),
            prompt: None,
            keeps_name: HashSet::new(),
            batches: HashMap::new(),
            _listen: listen,
        }
    }

    pub fn jobs_of<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> impl DoubleEndedIterator<Item = &'a TransferView> {
        self.jobs
            .iter()
            .filter(move |j| j.connection_id == connection_id)
    }

    pub fn revision(&self, key: &str) -> u64 {
        self.revisions.get(key).copied().unwrap_or(0)
    }

    /// The name the job's item has at the destination, when it is known to be written there.
    pub fn written_name(&self, job: &TransferView) -> Option<String> {
        self.keeps_name
            .contains(&job.id)
            .then(|| job.dest_name.clone())
    }

    fn on_event(&mut self, event: TransferEvent, cx: &mut Context<Self>) {
        match event {
            TransferEvent::Updated { transfer } => self.update(*transfer, cx),
            TransferEvent::Removed { job_ids } => {
                self.jobs.retain(|j| !job_ids.contains(&j.id));
                for id in &job_ids {
                    self.keeps_name.remove(id);
                }
                self.forget_failures(&job_ids, cx);
            }
            TransferEvent::Conflict {
                job_id,
                conflict_id,
                path,
                existing_size,
                existing_modified,
                incoming_size,
                incoming_modified,
            } => {
                self.conflicts.push_back(Conflict {
                    job_id,
                    conflict_id,
                    path,
                    existing_size,
                    existing_modified,
                    incoming_size,
                    incoming_modified,
                });
                self.prompt_next(cx);
            }
        }
        cx.notify();
    }

    fn update(&mut self, next: TransferView, cx: &mut Context<Self>) {
        let index = self.jobs.iter().position(|j| j.id == next.id);
        let previous = index.map(|i| &self.jobs[i]);
        let was_finished = previous.is_some_and(|p| p.state.finished());
        let Some(merged) = newer(previous, next) else {
            return;
        };
        let finished = merged.state.finished();
        match index {
            Some(i) => self.jobs[i] = merged.clone(),
            None => self.jobs.push(merged.clone()),
        }
        if finished && !was_finished {
            let key = dir_key(
                &merged.connection_id,
                target_side(merged.direction),
                &merged.target_dir,
            );
            *self.revisions.entry(key).or_default() += 1;
            if let Some(error) = merged
                .error
                .as_ref()
                .filter(|_| merged.state == carapace_core::transfer::TransferState::Failed)
            {
                let reason = error_text(&CommandError::new(error.code, error.text.clone()));
                let batch = self
                    .batches
                    .entry(merged.connection_id.clone())
                    .or_default();
                if batch.over {
                    *batch = Batch::default();
                }
                batch.untold = true;
                batch.failed.push(Failed {
                    job_id: merged.id.clone(),
                    name: merged.name.clone(),
                    reason,
                });
            }
            if self
                .prompt
                .as_ref()
                .is_some_and(|p| p.conflict.job_id == merged.id)
            {
                self.close_prompt(cx);
                self.prompt_next(cx);
            }
        }
    }

    /// Shows the new failures, one notice per connection, and ends the batches of the
    /// connections with no active transfer left.
    fn tell_failures(&mut self, cx: &mut Context<Self>) {
        for (connection_id, batch) in &mut self.batches {
            if std::mem::take(&mut batch.untold) {
                let (title, body) = failed_text(&batch.failed);
                let note = notice::error(body)
                    .title(title)
                    .id1::<FailedTransfers>(connection_id.clone());
                crate::ui::notify(note, cx);
            }
            batch.over = !self
                .jobs
                .iter()
                .any(|j| j.connection_id == *connection_id && !j.state.finished());
        }
    }

    /// Transfers left the list: the notice of a connection goes with the last failure it tells.
    fn forget_failures(&mut self, job_ids: &[String], cx: &mut Context<Self>) {
        self.batches.retain(|connection_id, batch| {
            batch.failed.retain(|f| !job_ids.contains(&f.job_id));
            if batch.failed.is_empty() {
                notice::close::<FailedTransfers>(connection_id.clone(), cx);
            }
            !batch.failed.is_empty()
        });
    }

    /// Queues `sources` for copy into `target_dir` and asks about conflicts.
    pub fn enqueue(
        &mut self,
        connection_id: String,
        direction: Direction,
        sources: Vec<String>,
        target_dir: String,
        cx: &mut Context<Self>,
    ) {
        if sources.is_empty() {
            return;
        }
        let transfers = cx.backend().transfers.clone();
        let request = EnqueueRequest {
            connection_id,
            direction,
            sources,
            target_dir,
            conflict: ConflictPolicy::Ask,
        };
        let run = cx
            .backend()
            .spawn(async move { transfers.enqueue(request).await });
        cx.spawn(async move |this, cx| {
            let result = run.await;
            let _ = this.update(cx, |queue, cx| match result {
                Some(Ok(ids)) => queue.keeps_name.extend(ids),
                Some(Err(e)) => {
                    let message = error_text(&CommandError::from(e));
                    notify_error(
                        t("transfers.queue.notStarted", "Transfer not started"),
                        message,
                        cx,
                    );
                }
                None => {}
            });
        })
        .detach();
    }

    pub fn cancel(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if let Err(e) = cx.backend().transfers.cancel(job_id) {
            let e = CommandError::from(e);
            if e.code != "not_found" {
                notify_error(
                    t("transfers.queue.notCancelled", "Transfer not cancelled"),
                    error_text(&e),
                    cx,
                );
            }
        }
    }

    /// The core reports the removal through a `Removed` event.
    pub fn clear_finished(&mut self, cx: &mut Context<Self>) {
        cx.backend().transfers.clear_finished();
    }

    fn prompt_next(&mut self, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            return;
        }
        // Without a window the conflict stays queued for the next call.
        let Some(window) = crate::ui::any_window(cx) else {
            return;
        };
        while let Some(conflict) = self.conflicts.pop_front() {
            let job = self.jobs.iter().find(|j| j.id == conflict.job_id);
            if job.is_some_and(|j| j.state.finished()) {
                continue;
            }
            let name = job.map(|j| j.name.clone()).unwrap_or_default();
            self.prompt = Some(Prompt {
                conflict: conflict.clone(),
                window,
                dialog: None,
            });
            let queue = cx.entity();
            cx.defer(move |cx| {
                let opened = window.update(cx, |_, window, cx| {
                    conflict::open(queue.clone(), conflict, name, window, cx)
                });
                queue.update(cx, |q, _| match (opened, q.prompt.as_mut()) {
                    (Ok(id), Some(p)) => p.dialog = Some(id),
                    (Err(_), _) => q.prompt = None,
                    _ => {}
                });
            });
            return;
        }
    }

    fn close_prompt(&mut self, cx: &mut Context<Self>) {
        if let Some(Prompt {
            window,
            dialog: Some(dialog),
            ..
        }) = self.prompt.take()
        {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| window.close_dialog_by_id(dialog, cx));
            });
        }
    }

    /// The user's answer to the conflict on screen.
    pub fn answer(
        &mut self,
        decision: Decision,
        apply_to_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        if let Some(dialog) = prompt.dialog {
            window.close_dialog_by_id(dialog, cx);
        }
        let c = &prompt.conflict;
        let result =
            cx.backend()
                .transfers
                .answer(&c.job_id, c.conflict_id, decision, apply_to_all);
        match result {
            Ok(()) => {
                if skips_item(decision, self.is_top_level(c)) {
                    self.keeps_name.remove(&c.job_id);
                }
            }
            Err(e) => window.push_notification(
                notice::error(error_text(&CommandError::from(e))).title(t(
                    "transfers.queue.answerNotSent",
                    "Conflict answer not sent",
                )),
                cx,
            ),
        }
        self.prompt_next(cx);
        cx.notify();
    }

    /// The conflict is on the job's own top-level item, not on something inside a folder.
    fn is_top_level(&self, conflict: &Conflict) -> bool {
        self.jobs
            .iter()
            .find(|j| j.id == conflict.job_id)
            .is_some_and(|job| is_top_level(&conflict.path, job))
    }
}

/// A "keep both" answer still writes the item, under the name the core reports in `dest_name`.
fn skips_item(decision: Decision, top_level: bool) -> bool {
    decision == Decision::Skip && top_level
}

pub fn is_top_level(path: &str, job: &TransferView) -> bool {
    let trim = |p: &str| p.trim_end_matches(['/', '\\']).to_owned();
    [job.name.as_str(), job.dest_name.as_str()]
        .iter()
        .any(|name| {
            path.strip_suffix(name).is_some_and(|parent| {
                parent.ends_with(['/', '\\']) && trim(parent) == trim(&job.target_dir)
            })
        })
}

#[cfg(test)]
mod tests {
    use carapace_core::transfer::TransferState;

    use super::*;

    pub(super) fn job(id: &str, state: TransferState) -> TransferView {
        TransferView {
            id: id.into(),
            connection_id: "h".into(),
            direction: Direction::Upload,
            source: "C:\\x\\a.txt".into(),
            target_dir: "/srv".into(),
            name: "a.txt".into(),
            dest_name: "a.txt".into(),
            state,
            total_bytes: Some(10),
            done_bytes: 0,
            total_files: Some(1),
            done_files: 0,
            skipped: 0,
            error: None,
        }
    }

    #[test]
    fn finished_jobs_stay_finished() {
        let done = job("j", TransferState::Done);
        assert!(newer(Some(&done), job("j", TransferState::Running)).is_none());
        let running = job("j", TransferState::Running);
        assert!(newer(Some(&running), job("j", TransferState::Done)).is_some());
        assert!(newer(Some(&running), running.clone()).is_none());
    }

    #[test]
    fn top_level_conflicts_are_on_the_item_itself() {
        let j = job("j", TransferState::WaitingConflict);
        assert!(is_top_level("/srv/a.txt", &j));
        assert!(!is_top_level("/srv/sub/a.txt", &j));
        assert!(!is_top_level("/srv/xa.txt", &j));
        let renamed = TransferView {
            dest_name: "a (1).txt".into(),
            ..j
        };
        assert!(is_top_level("/srv/a (1).txt", &renamed));
        assert!(is_top_level("/srv/a.txt", &renamed));
    }

    #[test]
    fn only_a_skipped_item_loses_its_written_name() {
        assert!(skips_item(Decision::Skip, true));
        assert!(!skips_item(Decision::Skip, false));
        assert!(!skips_item(Decision::Rename, true));
        assert!(!skips_item(Decision::Overwrite, true));
    }

    fn failed(name: &str, reason: &str) -> Failed {
        Failed {
            job_id: name.into(),
            name: name.into(),
            reason: reason.to_owned().into(),
        }
    }

    #[test]
    fn failures_with_one_reason_share_a_line() {
        let text = |failed: &[Failed]| {
            let (title, body) = failed_text(failed);
            (title.to_string(), body.to_string())
        };
        let lost = "The host is not connected";
        assert_eq!(
            text(&[failed("a.log", lost)]),
            (
                "Transfer failed".into(),
                "a.log: The host is not connected".into()
            )
        );
        let many = ["a.log", "b.log", "c.log", "d.log", "e.log", "f.log"].map(|n| failed(n, lost));
        assert_eq!(
            text(&many),
            (
                "6 transfers failed".into(),
                "a.log, b.log, c.log and 3 more: The host is not connected".into()
            )
        );
        let mixed = [
            failed("a.log", "Permission denied"),
            failed("b.log", lost),
            failed("c.log", "Permission denied"),
        ];
        assert_eq!(
            text(&mixed).1,
            "a.log, c.log: Permission denied\nb.log: The host is not connected"
        );
    }

    #[gpui_kit::test]
    fn a_batch_of_failures_has_one_notice_per_connection(cx: &mut gpui_kit::TestAppContext) {
        use carapace_core::files::FsError;
        use gpui_kit::component::WindowExt as _;

        let home = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
            cx.set_global(crate::backend::Backend::for_tests(home.path().into()).0);
        });
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|_| gpui_kit::Empty);
            gpui_kit::base::Root::new(view, window, cx)
        });
        let queue = cx.update(TransferQueue::global);
        let set = |id: &str, connection: &str, state: TransferState, cx: &mut App| {
            let error = FsError::invalid("refused");
            let transfer = TransferView {
                connection_id: connection.into(),
                name: format!("{id}.log"),
                error: (state == TransferState::Failed).then(|| (&error).into()),
                ..job(id, state)
            };
            let transfer = Box::new(transfer);
            queue.update(cx, |q, cx| {
                q.on_event(TransferEvent::Updated { transfer }, cx);
                q.tell_failures(cx);
            });
        };
        let removed = |ids: &[&str], cx: &mut App| {
            let job_ids = ids.iter().map(|id| (*id).to_owned()).collect();
            queue.update(cx, |q, cx| {
                q.on_event(TransferEvent::Removed { job_ids }, cx);
                q.tell_failures(cx);
            });
        };
        let notices = |cx: &mut gpui_kit::TestAppContext| {
            for _ in 0..5 {
                cx.run_until_parked();
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(200));
            }
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.notifications(cx).len()
            })
            .unwrap()
        };
        let told = |connection: &str, cx: &mut gpui_kit::TestAppContext| {
            queue.read_with(cx, |q, _| {
                q.batches.get(connection).map_or(0, |b| b.failed.len())
            })
        };

        let ids: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        for state in [TransferState::Queued, TransferState::Failed] {
            ids.iter()
                .for_each(|id| cx.update(|cx| set(id, "a", state, cx)));
        }
        assert_eq!((notices(cx), told("a", cx)), (1, 20));

        cx.update(|cx| set("other", "b", TransferState::Failed, cx));
        assert_eq!((notices(cx), told("a", cx), told("b", cx)), (2, 20, 1));

        // The connection had no active transfer left: this one is not added to the 20.
        cx.update(|cx| set("later", "a", TransferState::Failed, cx));
        assert_eq!((notices(cx), told("a", cx)), (2, 1));

        cx.update(|cx| set("stopped", "c", TransferState::Cancelled, cx));
        assert_eq!((notices(cx), told("c", cx)), (2, 0));

        cx.update(|cx| removed(&["later"], cx));
        assert_eq!((notices(cx), told("a", cx)), (1, 0));
        cx.update(|cx| removed(&["other"], cx));
        assert_eq!(notices(cx), 0);
    }

    #[test]
    fn local_directories_are_shared_by_connections() {
        assert_eq!(
            dir_key("h", Side::Local, "C:\\d"),
            dir_key("g", Side::Local, "C:\\d")
        );
        assert_ne!(
            dir_key("h", Side::Remote, "/d"),
            dir_key("g", Side::Remote, "/d")
        );
    }
}
