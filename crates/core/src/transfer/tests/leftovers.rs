//! Temporary files of interrupted transfers: what is cleaned up, and what never is.

use super::*;
use crate::ssh::test_server::{ed25519, trust_only};
use crate::transfer::journal::FILE;

const PART: &str = ".big.carapace-part";
const BIG: usize = 4 * 1024 * 1024;

/// The queue of a running app: the SFTP manager tells it about opened channels.
fn hook(conns: &Arc<TestConns>, m: &Arc<TransferManager>) {
    let weak = Arc::downgrade(m);
    conns.sftp.on_open(Box::new(move |remote| {
        if let Some(m) = weak.upgrade() {
            tokio::spawn(m.clean_remote(remote.clone()));
        }
    }));
}

fn conns_for(server: &TestServer) -> Arc<TestConns> {
    Arc::new(TestConns {
        ssh: manager_for(server, CONN),
        sftp: SftpManager::default(),
    })
}

async fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn journal(home: &Path) -> String {
    fs::read_to_string(home.join(FILE)).unwrap()
}

/// Runs a transfer of `source` on a runtime of its own and stops that runtime midway, so none of
/// the job's cleanup runs, as in a crash.
async fn crash(
    server: &TestServer,
    app_home: &Path,
    direction: Direction,
    source: String,
    target: String,
) {
    server.fs().set_delay(5);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let conns = conns_for(server);
    let app_home = app_home.to_owned();
    runtime
        .spawn(async move {
            conns.ssh.connect().await.unwrap();
            let (m, mut rx) = queue(&conns, &app_home);
            m.enqueue(EnqueueRequest {
                connection_id: CONN.into(),
                direction,
                sources: vec![source],
                target_dir: target,
                conflict: ConflictPolicy::Ask,
            })
            .await
            .unwrap();
            loop {
                if let Some(TransferEvent::Updated { transfer }) = rx.recv().await
                    && transfer.done_bytes > 0
                {
                    return;
                }
            }
        })
        .await
        .unwrap();
    runtime.shutdown_background();
    server.fs().set_delay(0);
}

#[tokio::test]
async fn a_download_cut_by_a_crash_is_removed_at_the_next_start() {
    let server = start_server(150).await;
    let (app_home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let dir = PathBuf::from(s(local.path()));
    server.fs().data(&home("big"), bytes(1, BIG));
    crash(
        &server,
        app_home.path(),
        Direction::Download,
        home("big"),
        s(local.path()),
    )
    .await;
    assert!(dir.join(PART).exists());
    fs::write(dir.join(".mine.carapace-part"), b"mine").unwrap();
    fs::write(dir.join(".big.1.carapace-part"), b"mine").unwrap();

    let conns = conns_for(&server);
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert!(!dir.join(PART).exists());
    assert_eq!(fs::read(dir.join(".mine.carapace-part")).unwrap(), b"mine");
    assert_eq!(fs::read(dir.join(".big.1.carapace-part")).unwrap(), b"mine");
    assert_eq!(journal(app_home.path()), "");
}

#[tokio::test]
async fn a_replaced_file_or_a_link_is_kept() {
    let server = start_server(151).await;
    let (app_home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let dir = PathBuf::from(s(local.path()));
    server.fs().data(&home("big"), bytes(1, BIG));
    let conns = conns_for(&server);
    let cut = || {
        crash(
            &server,
            app_home.path(),
            Direction::Download,
            home("big"),
            s(local.path()),
        )
    };

    cut().await;
    fs::remove_file(dir.join(PART)).unwrap();
    fs::write(dir.join(PART), b"mine").unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert_eq!(fs::read(dir.join(PART)).unwrap(), b"mine");
    assert_eq!(journal(app_home.path()), "");
    drop(m);

    fs::remove_file(dir.join(PART)).unwrap();
    cut().await;
    let moved = dir.join("moved");
    #[cfg(unix)]
    {
        // Even a link to the very file the journal names.
        fs::rename(dir.join(PART), &moved).unwrap();
        std::os::unix::fs::symlink(&moved, dir.join(PART)).unwrap();
    }
    #[cfg(windows)]
    {
        fs::remove_file(dir.join(PART)).unwrap();
        fs::create_dir(&moved).unwrap();
        assert!(local_dir_link(&moved, &dir.join(PART)));
    }
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert!(localfs::is_link(
        &fs::symlink_metadata(dir.join(PART)).unwrap()
    ));
    assert!(moved.exists());
    assert_eq!(journal(app_home.path()), "");
}

#[tokio::test]
async fn an_upload_cut_by_a_crash_is_removed_on_the_same_server_only() {
    let server = start_server(152).await;
    let (app_home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::write(local.path().join("big"), bytes(1, BIG)).unwrap();
    crash(
        &server,
        app_home.path(),
        Direction::Upload,
        s(&local.path().join("big")),
        HOME.into(),
    )
    .await;
    let part = home(PART);
    let mine = home(".mine.carapace-part");
    assert!(server.fs().get(&part).is_some());
    server.fs().data(&mine, b"mine".to_vec());
    let text = journal(app_home.path());
    assert!(text.contains(PART) && !text.contains("127.0.0.1"), "{text}");

    // The same host id at another address.
    let other = start_server(153).await;
    other.fs().data(&part, b"theirs".to_vec());
    let conns = conns_for(&other);
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    conns.ssh.connect().await.unwrap();
    m.clean_remote(conns.remote(CONN).await.unwrap()).await;
    assert_eq!(other.fs().contents(&part).unwrap(), b"theirs");
    drop(m);

    // The same address with another host key.
    server.set_host_key(ed25519(154));
    let conns = conns_for(&server);
    trust_only(&conns.ssh, &server, &ed25519(154));
    conns.ssh.connect().await.unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    m.clean_remote(conns.remote(CONN).await.unwrap()).await;
    assert!(server.fs().get(&part).is_some());
    assert!(journal(app_home.path()).contains(PART));
    drop(m);

    server.set_host_key(ed25519(152));
    let conns = conns_for(&server);
    conns.ssh.connect().await.unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    hook(&conns, &m);
    conns.remote(CONN).await.unwrap();
    eventually("the part file to go", || {
        server.fs().get(&part).is_none() && journal(app_home.path()).is_empty()
    })
    .await;
    assert_eq!(server.fs().contents(&mine).unwrap(), b"mine");
}

#[tokio::test]
async fn an_upload_cut_by_a_lost_connection_is_removed_after_reconnecting() {
    let mut w = world(155).await;
    hook(&w.conns, &w.m);
    let big = bytes(1, BIG);
    fs::write(w.lp("big"), &big).unwrap();
    let (source, part) = ([w.lp("big")], home(PART));
    for link in [false, true] {
        w.server.fs().set_delay(5);
        let ids = w
            .enqueue(Direction::Upload, &source, HOME, ConflictPolicy::Overwrite)
            .await
            .unwrap();
        w.until("progress", |s| {
            s.views.get(&ids[0]).is_some_and(|v| v.done_bytes > 0)
        })
        .await;
        w.server.drop_clients().await;
        assert_eq!(w.finish(&ids).await[0].state, TransferState::Failed);
        w.server.fs().set_delay(0);
        assert!(w.server.fs().get(&part).is_some());
        assert!(journal(w.home.path()).contains(PART));
        if link {
            w.server.fs().data("/precious", b"precious".to_vec());
            w.server.fs().link(&part, "/precious");
        }

        w.conns.ssh.connect().await.unwrap();
        // A new upload of the same file neither waits for the cleanup nor trips over it.
        let v = w
            .run(Direction::Upload, &source, HOME, ConflictPolicy::Overwrite)
            .await;
        assert_done(&v[0]);
        assert_eq!(w.server.fs().contents(&home("big")).unwrap(), big);
        eventually("the entry to go", || journal(w.home.path()).is_empty()).await;
        assert_eq!(w.server.fs().get(&part).is_some(), link);
    }
    assert_eq!(w.server.fs().contents("/precious").unwrap(), b"precious");
}

#[tokio::test]
async fn running_jobs_keep_their_files() {
    let mut w = world(156).await;
    let big = bytes(1, BIG);
    fs::write(w.lp("big"), &big).unwrap();
    w.server.fs().data(&home("down"), big.clone());
    fs::create_dir(w.lp("dl")).unwrap();
    w.server.fs().set_delay(5);
    let (up, down) = ([w.lp("big")], [home("down")]);
    let mut ids = w
        .enqueue(Direction::Upload, &up, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    ids.extend(
        w.enqueue(Direction::Download, &down, &w.lp("dl"), ConflictPolicy::Ask)
            .await
            .unwrap(),
    );
    w.until("both under way", |s| {
        ids.iter()
            .all(|id| s.views.get(id).is_some_and(|v| v.done_bytes > 0))
    })
    .await;
    w.m.clean_local().await;
    w.m.clean_remote(w.conns.remote(CONN).await.unwrap()).await;
    assert!(w.server.fs().get(&home(PART)).is_some());
    for v in w.finish(&ids).await {
        assert_done(&v);
    }
    assert_eq!(w.server.fs().contents(&home("big")).unwrap(), big);
    assert_eq!(fs::read(w.lp("dl/down")).unwrap(), big);
    assert_eq!(journal(w.home.path()), "");
}

#[tokio::test]
async fn nothing_stays_in_the_journal_of_a_job_that_ended() {
    let mut w = world(157).await;
    fs::create_dir(w.lp("tree")).unwrap();
    fs::create_dir(w.lp("dl")).unwrap();
    for n in 0..20 {
        fs::write(w.lp(&format!("tree/{n}")), b"x").unwrap();
    }
    let (tree, dl, big) = ([w.lp("tree")], w.lp("dl"), [w.lp("big")]);
    let v = w
        .run(Direction::Upload, &tree, HOME, ConflictPolicy::Ask)
        .await;
    assert_done(&v[0]);
    assert_eq!(journal(w.home.path()), "");
    let v = w
        .run(
            Direction::Download,
            &[home("tree")],
            &dl,
            ConflictPolicy::Ask,
        )
        .await;
    assert_done(&v[0]);
    assert_eq!(journal(w.home.path()), "");

    fs::write(w.lp("big"), bytes(1, BIG)).unwrap();
    w.server.fs().set_fail_writes(true);
    let v = w
        .run(Direction::Upload, &big, HOME, ConflictPolicy::Ask)
        .await;
    assert_eq!(v[0].state, TransferState::Failed);
    assert_eq!(journal(w.home.path()), "");
    w.server.fs().set_fail_writes(false);

    w.server.fs().set_delay(5);
    let ids = w
        .enqueue(Direction::Upload, &big, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    w.until("progress", |s| {
        s.views.get(&ids[0]).is_some_and(|v| v.done_bytes > 0)
    })
    .await;
    assert!(journal(w.home.path()).contains(PART));
    w.m.cancel(&ids[0]).unwrap();
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Cancelled);
    assert_eq!(journal(w.home.path()), "");
    no_temp_files(&w.server.fs().paths_under(HOME));
}
