//! The channels transfers have for themselves.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::leftovers::{conns_for, eventually};
use super::*;

/// Shorter than the time a free channel is kept.
const SOON: Duration = Duration::from_secs(2);

impl World {
    /// Files `f0`, `f1`... on this machine.
    fn files(&self, n: usize, len: usize) -> Vec<String> {
        (0..n)
            .map(|i| {
                let path = self.lp(&format!("f{i}"));
                fs::write(&path, bytes(i as u64, len)).unwrap();
                path
            })
            .collect()
    }

    async fn upload(&mut self, sources: &[String], conflict: ConflictPolicy) -> Vec<TransferView> {
        self.run(Direction::Upload, sources, HOME, conflict).await
    }

    /// Starts uploads and waits until each has sent something.
    async fn start(&mut self, sources: &[String]) -> Vec<String> {
        let ids = self
            .enqueue(Direction::Upload, sources, HOME, ConflictPolicy::Overwrite)
            .await
            .unwrap();
        self.until("progress", |s| {
            ids.iter()
                .all(|id| s.views.get(id).is_some_and(|v| v.done_bytes > 0))
        })
        .await;
        ids
    }

    fn free(&self) -> usize {
        self.conns.sftp.free_lanes(CONN)
    }
}

#[tokio::test]
async fn a_listing_does_not_wait_for_a_transfer() {
    let mut w = world(170).await;
    let sources = w.files(3, 1024 * 1024);
    w.server.fs().set_delay(20);
    let ids = w.start(&sources).await;
    w.server.fs().set_delay(3000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let ssh = &w.conns.ssh.manager;
    let listing = w.conns.sftp.list(ssh, CONN, HOME);
    let listed = timeout(Duration::from_secs(1), listing).await;
    assert!(!listed.unwrap().unwrap().entries.is_empty());
    for id in &ids {
        w.m.cancel(id).unwrap();
    }
}

#[tokio::test]
async fn jobs_in_turn_share_one_channel_and_jobs_at_once_have_their_own() {
    let mut w = world(171).await;
    let opened = Arc::new(AtomicUsize::new(0));
    let seen = opened.clone();
    w.conns.sftp.on_open(Box::new(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    let sources = w.files(3, 4 * 1024 * 1024);
    for _ in 0..3 {
        for source in &sources {
            let v = w
                .upload(std::slice::from_ref(source), ConflictPolicy::Overwrite)
                .await;
            assert_done(&v[0]);
        }
    }
    assert_eq!(w.server.sftp_opens(), 2);
    assert_eq!(w.free(), 1);

    w.server.fs().set_delay(20);
    let ids = w.start(&sources).await;
    assert_eq!(w.server.sftp_opens(), 1 + MAX_RUNNING);
    assert_eq!(w.free(), 0);
    w.finish(&ids).await.iter().for_each(assert_done);
    assert_eq!(w.free(), MAX_RUNNING);
    // The cleanup of leftovers hangs on this.
    assert_eq!(opened.load(Ordering::SeqCst), 1);

    eventually("the free channels to close", || {
        w.server.closed_channels() == MAX_RUNNING
    })
    .await;
    assert_eq!(w.free(), 0);
    w.server.fs().set_delay(0);
    assert_done(&w.upload(&sources[..1], ConflictPolicy::Overwrite).await[0]);
    assert_eq!(w.server.sftp_opens(), 2 + MAX_RUNNING);
}

#[tokio::test]
async fn a_server_that_opens_no_more_gets_the_jobs_on_the_shared_channel() {
    let mut w = world(172).await;
    w.server.set_max_sessions(1);
    let sources = w.files(5, 200 * 1024);
    let views = w.upload(&sources[..1], ConflictPolicy::Ask).await;
    views.iter().for_each(assert_done);
    assert_eq!(w.server.refused_sessions(), 1);
    let views = w.upload(&sources[1..], ConflictPolicy::Ask).await;
    views.iter().for_each(assert_done);
    assert_eq!(w.seen.max_running, MAX_RUNNING);
    assert_eq!(w.server.sftp_opens(), 1);
    assert_eq!(w.server.refused_sessions(), 1, "not asked for every job");
    assert_eq!(w.server.accepted(), 1, "no extra connection");
}

#[tokio::test]
async fn free_channels_go_with_the_connection() {
    let mut w = world(173).await;
    let sources = w.files(1, 1024);
    for lost in [true, false] {
        w.conns.ssh.connect().await.unwrap();
        assert_done(&w.upload(&sources, ConflictPolicy::Overwrite).await[0]);
        assert_eq!(w.free(), 1);
        let end = Instant::now();
        if lost {
            w.server.drop_clients().await;
        } else {
            w.conns.ssh.manager.disconnect(CONN).await.unwrap();
        }
        eventually("the free channel to go", || w.free() == 0).await;
        assert!(end.elapsed() < SOON);
    }
}

#[tokio::test]
async fn the_channel_of_a_stopped_job_is_closed() {
    let mut w = world(174).await;
    let sources = w.files(1, 4 * 1024 * 1024);
    w.server.fs().set_delay(5);
    let ids = w.start(&sources).await;
    w.m.cancel(&ids[0]).unwrap();
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Cancelled);
    assert_eq!(w.free(), 0);
    let end = Instant::now();
    eventually("the channel to close", || w.server.closed_channels() == 1).await;
    assert!(end.elapsed() < SOON);
    no_temp_files(&w.server.fs().paths_under(HOME));
}

#[tokio::test]
async fn a_cancel_while_the_channel_opens_leaves_none_open() {
    let mut w = world(175).await;
    let sources = w.files(1, 1024);
    w.conns.remote(CONN).await.unwrap();
    let asked = w.server.asked_sessions();
    w.server.delay_sessions(Duration::from_secs(3));
    let ids = w
        .enqueue(Direction::Upload, &sources, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    w.until("the job to run", |s| {
        s.state(&ids[0]) == Some(TransferState::Running)
    })
    .await;
    eventually("the channel to be asked for", || {
        w.server.asked_sessions() > asked
    })
    .await;
    let cancel = Instant::now();
    w.m.cancel(&ids[0]).unwrap();
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Cancelled);
    assert!(cancel.elapsed() < SOON);
    assert_eq!(w.server.sftp_opens(), 1);

    eventually("the channel to open and close", || {
        w.server.sftp_opens() == 2 && w.server.closed_channels() == 1
    })
    .await;
    assert_eq!(w.free(), 0);
    w.server.delay_sessions(Duration::ZERO);
    assert_done(&w.upload(&sources, ConflictPolicy::Ask).await[0]);
}

#[tokio::test]
async fn jobs_waiting_for_an_answer_hold_no_channel() {
    let mut w = world(176).await;
    let sources = w.files(5, 1024);
    for i in 0..5 {
        w.server.fs().data(&home(&format!("f{i}")), b"old".to_vec());
    }
    let ids = w
        .enqueue(Direction::Upload, &sources, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    w.until("every conflict", |s| s.conflicts.len() == 5).await;
    let opens = w.server.sftp_opens();
    assert!(opens <= 1 + MAX_RUNNING, "{opens}");
    eventually("the free channels to close", || {
        w.server.closed_channels() == opens - 1
    })
    .await;
    for (job, _, conflict) in w.seen.conflicts.clone() {
        w.m.answer(&job, conflict, Decision::Overwrite, false)
            .unwrap();
    }
    w.finish(&ids).await.iter().for_each(assert_done);
    assert_eq!(w.server.fs().contents(&home("f4")).unwrap(), bytes(4, 1024));
    assert!(w.server.sftp_opens() <= opens + MAX_RUNNING);
}

/// An upload of `f0` waiting for the answer to its conflict.
async fn waiting(w: &mut World) -> Vec<String> {
    let sources = w.files(1, 1024);
    w.server.fs().data(&home("f0"), b"old".to_vec());
    let ids = w
        .enqueue(Direction::Upload, &sources, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    w.until("the conflict", |s| !s.conflicts.is_empty()).await;
    ids
}

async fn overwrite(w: &mut World, ids: &[String]) -> TransferView {
    let (job, _, conflict) = w.seen.conflicts.pop().unwrap();
    w.m.answer(&job, conflict, Decision::Overwrite, false)
        .unwrap();
    w.finish(ids).await.remove(0)
}

#[tokio::test]
async fn a_job_gets_the_shared_channel_that_replaced_a_broken_one() {
    let mut w = world(177).await;
    w.server.set_max_sessions(1);
    let ids = waiting(&mut w).await;
    assert_eq!(w.server.refused_sessions(), 1);
    w.conns.remote(CONN).await.unwrap().end_channel().await;
    w.server.set_max_sessions(0);

    assert_done(&overwrite(&mut w, &ids).await);
    assert_eq!(w.server.fs().contents(&home("f0")).unwrap(), bytes(0, 1024));
    assert_eq!(w.server.sftp_opens(), 2);
}

#[tokio::test]
async fn a_job_goes_on_over_an_extra_connection() {
    let mut w = world(178).await;
    w.server.set_max_sessions(1);
    let session = w.conns.ssh.manager.session(CONN).await.unwrap();
    let _terminal = session.handle.channel_open_session().await.unwrap();
    let ids = waiting(&mut w).await;
    assert_eq!(w.conns.ssh.manager.extra_count(CONN).await, 1);
    assert_done(&overwrite(&mut w, &ids).await);
    assert_eq!(w.server.fs().contents(&home("f0")).unwrap(), bytes(0, 1024));
    assert_eq!(w.server.sftp_opens(), 1);
}

#[tokio::test]
async fn free_channels_and_refusals_belong_to_their_connection() {
    let (one, two) = (start_server(179).await, start_server(180).await);
    let (old, new) = (manager_for(&one, CONN), manager_for(&two, CONN));
    old.connect().await.unwrap();
    new.connect().await.unwrap();
    let sftp = SftpManager::default();

    sftp.lane(&old.manager, CONN).await.unwrap().give_back();
    let lane = sftp.lane(&new.manager, CONN).await.unwrap();
    let session = new.manager.session(CONN).await.unwrap();
    assert!(lane.connection() == session.connection());
    assert_eq!((one.sftp_opens(), two.sftp_opens()), (1, 1));
    eventually("the old channel to close", || one.closed_channels() == 1).await;

    one.set_max_sessions(1);
    let _last = sftp.lane(&old.manager, CONN).await.unwrap();
    assert!(sftp.lane(&old.manager, CONN).await.is_none());
    assert!(sftp.lane(&new.manager, CONN).await.is_some());
    assert_eq!(one.refused_sessions(), 1);
}

#[tokio::test]
async fn a_job_never_goes_on_over_another_connection() {
    let (one, two) = (start_server(181).await, start_server(182).await);
    let (old, new) = (conns_for(&one), conns_for(&two));
    old.ssh.connect().await.unwrap();
    new.ssh.connect().await.unwrap();
    // With a channel of its own, and with the shared one.
    for max in [0, 1] {
        let _shared = new.remote(CONN).await.unwrap();
        two.set_max_sessions(max);
        let conns = Arc::new(Swap::new(old.clone()));
        let m = Arc::new(TransferManager::new(conns.clone()));
        let (tx, rx) = mpsc::unbounded_channel();
        m.subscribe(Arc::new(move |e| tx.send(e).is_ok()));
        let mut w = World {
            server: start_server(183).await,
            conns: old.clone(),
            m,
            home: tempfile::tempdir().unwrap(),
            rx,
            seen: Seen::default(),
            local: tempfile::tempdir().unwrap(),
        };
        let sources = w.files(1, 1024);
        one.fs().data(&home("f0"), b"old".to_vec());
        let ids = w
            .enqueue(Direction::Upload, &sources, HOME, ConflictPolicy::Ask)
            .await
            .unwrap();
        w.until("the conflict", |s| !s.conflicts.is_empty()).await;

        // The old connection is still up, as while it is being closed.
        conns.set(new.clone());
        let v = overwrite(&mut w, &ids).await;
        assert_eq!(v.state, TransferState::Failed);
        assert_eq!(v.error.unwrap().code, "not_connected");
        assert_eq!(one.fs().contents(&home("f0")).unwrap(), b"old");
        assert!(two.fs().get(&home("f0")).is_none());
        assert_eq!(two.refused_sessions(), max);
        no_temp_files(&one.fs().paths_under(HOME));
        no_temp_files(&two.fs().paths_under(HOME));
    }
}

#[tokio::test]
async fn a_channel_with_an_unanswered_close_serves_no_other_job() {
    let mut w = world(184).await;
    w.server.fs().data(&home("down"), bytes(1, 1024));
    w.server.fs().hold_close(true);
    let (sources, into) = ([home("down")], w.lp(""));
    let v = w
        .run(Direction::Download, &sources, &into, ConflictPolicy::Ask)
        .await;
    assert_done(&v[0]);
    assert_eq!(w.free(), 0);
    w.server.fs().hold_close(false);
    let end = Instant::now();
    eventually("the channel to close", || w.server.closed_channels() == 1).await;
    assert!(end.elapsed() < SOON);
}

/// What the tests above rely on to see a channel closed.
#[tokio::test]
async fn the_server_sees_a_close_and_not_the_end_of_the_data() {
    let w = world(185).await;
    let session = w.conns.ssh.manager.session(CONN).await.unwrap();
    let channel = session.handle.channel_open_session().await.unwrap();
    channel.request_subsystem(true, "sftp").await.unwrap();
    channel.eof().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.server.sftp_opens(), 1);
    assert_eq!(w.server.closed_channels(), 0);
    channel.close().await.unwrap();
    eventually("the channel to close", || w.server.closed_channels() == 1).await;
}
