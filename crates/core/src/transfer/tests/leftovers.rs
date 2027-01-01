//! Temporary files of interrupted transfers: what is cleaned up, and what never is.

use super::*;
use crate::ssh::test_server::{ed25519, trust_only};
use crate::ssh::test_sftp::Create;
use crate::transfer::journal::{FILE, server_key};
use crate::transfer::manager::{claim_path, claimed, released_on};

/// The part file of `big` on the server or on this machine.
fn remote_part(server: &TestServer) -> Option<String> {
    part_file(&server.fs().paths_under(HOME), "big")
}

fn local_part(dir: &Path) -> Option<PathBuf> {
    part_file(&local_tree(dir), "big").map(PathBuf::from)
}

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

pub fn conns_for(server: &TestServer) -> Arc<TestConns> {
    Arc::new(TestConns {
        ssh: manager_for(server, CONN),
        sftp: SftpManager::default(),
    })
}

pub async fn eventually(what: &str, done: impl Fn() -> bool) {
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
    let part = local_part(&dir).unwrap();
    let mine = [
        ".mine.carapace-part",
        ".big.carapace-part",
        ".big.1.carapace-part",
    ];
    for name in mine {
        fs::write(dir.join(name), b"mine").unwrap();
    }

    let conns = conns_for(&server);
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert!(!part.exists());
    for name in mine {
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"mine");
    }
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
    let part = local_part(&dir).unwrap();
    fs::remove_file(&part).unwrap();
    fs::write(&part, b"mine").unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert_eq!(fs::read(&part).unwrap(), b"mine");
    assert_eq!(journal(app_home.path()), "");
    drop(m);

    fs::remove_file(&part).unwrap();
    cut().await;
    let part = local_part(&dir).unwrap();
    let moved = dir.join("moved");
    #[cfg(unix)]
    {
        // Even a link to the very file the journal names.
        fs::rename(&part, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &part).unwrap();
    }
    #[cfg(windows)]
    {
        fs::remove_file(&part).unwrap();
        fs::create_dir(&moved).unwrap();
        assert!(local_dir_link(&moved, &part));
    }
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert!(localfs::is_link(&fs::symlink_metadata(&part).unwrap()));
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
    let part = remote_part(&server).unwrap();
    let mine = home(".mine.carapace-part");
    server.fs().data(&mine, b"mine".to_vec());
    let text = journal(app_home.path());
    assert!(
        text.contains(&part) && !text.contains("127.0.0.1"),
        "{text}"
    );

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
    assert!(journal(app_home.path()).contains(&part));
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
    let source = [w.lp("big")];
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
        let part = remote_part(&w.server).unwrap();
        assert!(journal(w.home.path()).contains(&part));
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
        w.server.fs().remove(&part);
    }
    assert_eq!(w.server.fs().contents("/precious").unwrap(), b"precious");
}

/// An upload of `big` whose part file was just made by someone.
async fn start_big(w: &mut World) -> (Vec<String>, String) {
    fs::write(w.lp("big"), b"new").unwrap();
    let big = [w.lp("big")];
    let ids = w
        .enqueue(Direction::Upload, &big, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    eventually("the part file", || remote_part(&w.server).is_some()).await;
    (ids, remote_part(&w.server).unwrap())
}

#[tokio::test]
async fn a_part_file_made_without_an_answer_is_removed_after_reconnecting() {
    let mut w = world(166).await;
    hook(&w.conns, &w.m);
    w.server.fs().set_create(Create::Silent);
    let (ids, part) = start_big(&mut w).await;
    w.server.drop_clients().await;
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Failed);
    assert!(journal(w.home.path()).contains(&part));
    assert!(w.server.fs().get(&part).is_some());

    w.server.fs().set_create(Create::Normal);
    w.conns.ssh.connect().await.unwrap();
    w.conns.remote(CONN).await.unwrap();
    eventually("the part file to go", || {
        w.server.fs().get(&part).is_none() && journal(w.home.path()).is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_part_file_made_after_the_cleanup_looked_goes_at_a_later_open() {
    let mut w = world(169).await;
    w.server.fs().set_create(Create::Late);
    fs::write(w.lp("big"), b"new").unwrap();
    let big = [w.lp("big")];
    let ids = w
        .enqueue(Direction::Upload, &big, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    eventually("the create", || !w.server.fs().late().is_empty()).await;
    let part = w.server.fs().late().remove(0);
    w.server.drop_clients().await;
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Failed);
    w.server.fs().set_create(Create::Normal);

    for unreadable in [false, true] {
        w.server.fs().set_fail_lstat(unreadable);
        w.conns.ssh.connect().await.unwrap();
        w.m.clean_remote(w.conns.remote(CONN).await.unwrap()).await;
        assert!(journal(w.home.path()).contains(&part));
        w.conns.ssh.manager.disconnect(CONN).await.unwrap();
    }

    w.server.fs().set_fail_lstat(false);

    // Now the server gets to it. Carapace has been started again meanwhile.
    w.server.fs().data(&part, Vec::new());
    let theirs = home(".big.ffffffff.carapace-part");
    w.server.fs().data(&theirs, Vec::new());
    let app_home = tempfile::tempdir().unwrap();
    fs::copy(w.home.path().join(FILE), app_home.path().join(FILE)).unwrap();
    let conns = conns_for(&w.server);
    conns.ssh.connect().await.unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert!(journal(app_home.path()).contains(&part));
    m.clean_remote(conns.remote(CONN).await.unwrap()).await;
    assert_eq!(w.server.fs().get(&part), None);
    assert_eq!(journal(app_home.path()), "");
    assert!(w.server.fs().get(&theirs).is_some());
}

#[tokio::test]
async fn a_late_part_file_is_remembered_when_the_connection_stays_up() {
    let server = start_server(171).await;
    let (app_home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::write(local.path().join("big"), b"new").unwrap();
    let conns = conns_for(&server);
    conns.ssh.connect().await.unwrap();
    let remote = conns.remote(CONN).await.unwrap();
    remote.set_request_timeout(3);
    let m = TransferManager::with_home(Arc::new(Only(remote.clone())), app_home.path());
    server.fs().set_create(Create::Late);
    m.enqueue(EnqueueRequest {
        connection_id: CONN.into(),
        direction: Direction::Upload,
        sources: vec![s(&local.path().join("big"))],
        target_dir: HOME.into(),
        conflict: ConflictPolicy::Ask,
    })
    .await
    .unwrap();
    eventually("the job to give up", || !m.has_active()).await;
    let part = server.fs().late().remove(0);
    assert!(remote.ended().borrow().is_none());
    assert!(journal(app_home.path()).contains(&part));

    server.fs().data(&part, Vec::new());
    m.clean_remote(conns.remote(CONN).await.unwrap()).await;
    assert_eq!(server.fs().get(&part), None);
    assert_eq!(journal(app_home.path()), "");
}

#[tokio::test]
async fn a_part_file_the_server_refused_to_make_is_kept() {
    let mut w = world(167).await;
    hook(&w.conns, &w.m);
    for create in [Create::Denied, Create::Taken] {
        w.server.fs().set_create(create);
        let (ids, part) = start_big(&mut w).await;
        if create == Create::Taken {
            // Cut while the job looks at what is there.
            tokio::time::sleep(Duration::from_millis(200)).await;
            w.server.drop_clients().await;
        }
        assert_eq!(w.finish(&ids).await[0].state, TransferState::Failed);
        w.server.fs().set_create(Create::Normal);
        w.conns.ssh.connect().await.unwrap();
        let remote = w.conns.remote(CONN).await.unwrap();
        w.m.clean_remote(remote).await;
        assert_eq!(w.server.fs().contents(&part).unwrap(), b"theirs");
        assert_eq!(journal(w.home.path()), "");
        w.server.fs().remove(&part);
    }
}

#[tokio::test]
async fn a_reconnect_while_the_job_still_stops_cleans_what_it_leaves() {
    let server = start_server(168).await;
    let (app_home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::write(local.path().join("big"), b"new").unwrap();
    let (before, after) = (conns_for(&server), conns_for(&server));
    before.ssh.connect().await.unwrap();
    // The end is known before the request under way fails.
    let (end, ended) = tokio::sync::watch::channel(None);
    let old = before
        .sftp
        .channel_ending(&before.ssh.manager, CONN, ended)
        .await;
    let conns = Arc::new(Swap::new(Arc::new(Only(old))));
    let m = Arc::new(TransferManager::with_home(conns.clone(), app_home.path()));
    hook(&after, &m);

    server.fs().set_create(Create::Silent);
    m.enqueue(EnqueueRequest {
        connection_id: CONN.into(),
        direction: Direction::Upload,
        sources: vec![s(&local.path().join("big"))],
        target_dir: HOME.into(),
        conflict: ConflictPolicy::Ask,
    })
    .await
    .unwrap();
    eventually("the part file", || remote_part(&server).is_some()).await;
    let part = remote_part(&server).unwrap();
    server.fs().set_create(Create::Normal);
    end.send(Some(crate::ssh::SessionEnd::Lost)).unwrap();

    after.ssh.connect().await.unwrap();
    conns.set(after.clone());
    let remote = after.remote(CONN).await.unwrap();
    m.clean_remote(remote).await;
    assert!(m.has_active());
    assert!(server.fs().get(&part).is_some());

    before.ssh.manager.disconnect(CONN).await.unwrap();
    eventually("the part file to go", || {
        server.fs().get(&part).is_none() && journal(app_home.path()).is_empty()
    })
    .await;
    assert!(!m.has_active());
    assert_eq!(server.sftp_opens(), 2);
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
    let cleanup = tokio::spawn(w.m.clean_remote(w.conns.remote(CONN).await.unwrap()));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(remote_part(&w.server).is_some());
    for v in w.finish(&ids).await {
        assert_done(&v);
    }
    assert_eq!(w.server.fs().contents(&home("big")).unwrap(), big);
    assert_eq!(fs::read(w.lp("dl/down")).unwrap(), big);
    cleanup.await.unwrap();
    assert_eq!(w.server.fs().contents(&home("big")).unwrap(), big);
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
    let part = remote_part(&w.server).unwrap();
    assert!(journal(w.home.path()).contains(&part));
    w.m.cancel(&ids[0]).unwrap();
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Cancelled);
    assert_eq!(journal(w.home.path()), "");
    no_temp_files(&w.server.fs().paths_under(HOME));
}

/// A server and an app home with the entry of an upload cut by a crash, and its part file.
async fn cut_upload(seed: u8) -> (TestServer, tempfile::TempDir, String) {
    let server = start_server(seed).await;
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
    let part = remote_part(&server).unwrap();
    (server, app_home, part)
}

#[tokio::test]
async fn an_entry_that_outlived_its_file_deletes_nothing() {
    let (server, app_home, part) = cut_upload(161).await;
    server.fs().remove(&part);
    // What an editor save or another client writes to meanwhile.
    let theirs = [home(".big.carapace-part"), home(".big.1.carapace-part")];
    for path in &theirs {
        server.fs().data(path, b"theirs".to_vec());
    }
    let conns = conns_for(&server);
    conns.ssh.connect().await.unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    m.clean_remote(conns.remote(CONN).await.unwrap()).await;
    for path in &theirs {
        assert_eq!(server.fs().contents(path).unwrap(), b"theirs");
    }
    assert_eq!(journal(app_home.path()), "");
}

#[tokio::test]
async fn a_file_released_after_a_reconnect_goes_without_another_one() {
    let (server, app_home, part) = cut_upload(162).await;
    let conns = conns_for(&server);
    conns.ssh.connect().await.unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    let claim = claim_path(&m, &format!("remote:{part}"));
    let remote = conns.remote(CONN).await.unwrap();
    let opens = server.sftp_opens();
    let key = server_key(remote.identity()).unwrap();
    m.clean_remote(remote).await;
    released_on(&m, &key).await;
    assert!(server.fs().get(&part).is_some());
    assert!(journal(app_home.path()).contains(&part));

    drop(claim);
    released_on(&m, "another server").await;
    assert!(server.fs().get(&part).is_some());
    released_on(&m, &key).await;
    assert_eq!(server.fs().get(&part), None);
    assert_eq!(journal(app_home.path()), "");
    assert_eq!(server.sftp_opens(), opens);
}

#[tokio::test]
async fn a_request_without_answer_on_an_ended_connection_does_not_hold_the_file() {
    let (server, app_home, part) = cut_upload(165).await;
    let conns = conns_for(&server);
    conns.ssh.connect().await.unwrap();
    let (m, _rx) = queue(&conns, app_home.path());
    let m = Arc::new(m);
    let (end, ended) = tokio::sync::watch::channel(None);
    let old = conns
        .sftp
        .channel_ending(&conns.ssh.manager, CONN, ended)
        .await;
    let new = conns.remote(CONN).await.unwrap();
    // The server answers in order: this read holds what follows it on the channel.
    server.fs().data(&home("slow"), b"x".to_vec());
    let handle = old.open_read(&home("slow")).await.unwrap();
    server.fs().set_delay(60_000);
    let held = old.clone();
    let delayed = server.fs().delayed();
    tokio::spawn(async move { held.read_at(&handle, 0, 1, "slow").await });
    eventually("the read to be held", || server.fs().delayed() > delayed).await;
    let waiting = tokio::spawn(m.clean_remote(old));
    eventually("the pass to claim the file", || {
        claimed(&m, &format!("remote:{part}"))
    })
    .await;
    server.fs().set_delay(0);

    // The file is still claimed by the pass that waits.
    m.clean_remote(new.clone()).await;
    assert!(server.fs().get(&part).is_some());
    end.send(Some(crate::ssh::SessionEnd::Lost)).unwrap();
    timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(server.fs().get(&part), None);
    assert_eq!(journal(app_home.path()), "");
}

#[tokio::test]
async fn a_file_a_job_leaves_is_cleaned_once_released() {
    let mut w = world(164).await;
    hook(&w.conns, &w.m);
    fs::write(w.lp("big"), bytes(1, BIG)).unwrap();
    w.server.fs().set_delay(5);
    w.server.fs().set_fail_removes(1);
    let big = [w.lp("big")];
    let ids = w
        .enqueue(Direction::Upload, &big, HOME, ConflictPolicy::Ask)
        .await
        .unwrap();
    w.until("progress", |s| {
        s.views.get(&ids[0]).is_some_and(|v| v.done_bytes > 0)
    })
    .await;
    let part = remote_part(&w.server).unwrap();
    w.m.cancel(&ids[0]).unwrap();
    assert_eq!(w.finish(&ids).await[0].state, TransferState::Cancelled);
    eventually("the part file to go", || {
        w.server.fs().get(&part).is_none() && journal(w.home.path()).is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_leftover_whose_folder_is_away_waits() {
    let server = start_server(163).await;
    let (app_home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = PathBuf::from(s(local.path()));
    let (drive, away) = (root.join("drive"), root.join("away"));
    fs::create_dir(&drive).unwrap();
    server.fs().data(&home("big"), bytes(1, BIG));
    crash(
        &server,
        app_home.path(),
        Direction::Download,
        home("big"),
        s(&drive),
    )
    .await;
    let part = local_part(&drive).unwrap();
    let conns = conns_for(&server);
    // The write under way when the runtime stopped keeps the folder busy on Windows.
    eventually("the folder to be free", || {
        fs::rename(&drive, &away).is_ok()
    })
    .await;
    let (m, _rx) = queue(&conns, app_home.path());
    m.clean_local().await;
    assert!(journal(app_home.path()).contains("big"));
    fs::rename(&away, &drive).unwrap();
    m.clean_local().await;
    assert!(!part.exists());
    assert_eq!(journal(app_home.path()), "");
}
