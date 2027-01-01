//! Requests in flight, over a server whose answers take their time.

use super::*;
use crate::transfer::pace::START;

const MIB: usize = 1024 * 1024;

impl World {
    /// Downloads `files` of the server, each `len` long, and compares them.
    async fn download(&mut self, files: &[&str], len: usize) {
        let remote: Vec<String> = files.iter().map(|f| home(f)).collect();
        for (i, path) in remote.iter().enumerate() {
            self.server.fs().data(path, bytes(i as u64 + 5, len));
        }
        let target = s(self.local.path());
        let views = self
            .run(
                Direction::Download,
                &remote,
                &target,
                ConflictPolicy::Overwrite,
            )
            .await;
        for (i, (file, view)) in files.iter().zip(&views).enumerate() {
            assert_done(view);
            assert!(
                fs::read(self.lp(file)).unwrap() == bytes(i as u64 + 5, len),
                "{file} differs"
            );
        }
    }
}

#[tokio::test]
async fn more_requests_are_in_flight_on_a_link_with_latency() {
    let mut w = world(190).await;
    w.server.fs().set_latency(150);
    w.download(&["big"], 8 * MIB).await;
    let most = w.server.fs().most_under_way();
    assert!(most > START, "download: {most}");

    let data = bytes(77, 8 * MIB);
    let source = w.lp("up");
    fs::write(&source, &data).unwrap();
    let views = w
        .run(Direction::Upload, &[source], HOME, ConflictPolicy::Ask)
        .await;
    assert_done(&views[0]);
    assert!(w.server.fs().contents(&home("up")) == Some(data));
    let most = w.server.fs().most_under_way();
    assert!(most > START, "upload: {most}");
}

#[tokio::test]
async fn a_server_that_gives_less_than_asked_is_asked_for_less() {
    let mut w = world(191).await;
    w.server.fs().set_read_cap(32 * 1024);
    w.download(&["a"], MIB + 100).await;
    let (reads, past_end) = w.server.fs().reads();
    // The reads sent before the first answer came are lost.
    assert!(reads - past_end <= 33 + START, "{reads}");
}

#[tokio::test]
async fn reads_of_any_length_make_the_same_file() {
    let mut w = world(192).await;
    w.server.fs().set_latency(2);
    for cap in [20_000, 1000] {
        w.server.fs().set_read_cap(cap);
        w.download(&["a", "b"], 150_001).await;
    }
}

#[tokio::test]
async fn one_read_per_file_goes_past_its_end() {
    let mut w = world(193).await;
    w.server.fs().dir(&home("tree"));
    let sizes = [0, 1, 10_000, 65_535, 65_536, 65_537, 200_000];
    for (i, len) in sizes.into_iter().enumerate() {
        let path = home(&format!("tree/f{i}"));
        w.server.fs().data(&path, bytes(i as u64, len));
    }
    let target = s(w.local.path());
    let views = w
        .run(
            Direction::Download,
            &[home("tree")],
            &target,
            ConflictPolicy::Ask,
        )
        .await;
    assert_done(&views[0]);
    for (i, len) in sizes.into_iter().enumerate() {
        let data = fs::read(w.lp(&format!("tree/f{i}"))).unwrap();
        assert!(data == bytes(i as u64, len), "f{i} differs");
    }
    assert_eq!(w.server.fs().reads().1, sizes.len());
}

#[tokio::test]
async fn a_file_larger_than_reported_is_read_to_its_end() {
    let mut w = world(194).await;
    for size in [0, 100_000, 1_000_000] {
        w.server.fs().report_size(&home("log"), size);
        w.download(&["log"], 1_000_000).await;
    }
}

#[tokio::test]
async fn a_cancel_with_many_requests_in_flight_leaves_no_temp() {
    let mut w = world(195).await;
    w.server.fs().set_latency(150);
    w.server.fs().data(&home("r"), bytes(1, 12 * MIB));
    let source = w.lp("l");
    fs::write(&source, bytes(2, 12 * MIB)).unwrap();
    fs::create_dir(w.lp("dl")).unwrap();
    let jobs = [
        (Direction::Download, home("r"), w.lp("dl")),
        (Direction::Upload, source, HOME.to_owned()),
    ];
    for (direction, source, target) in jobs {
        let ids = w
            .enqueue(direction, &[source], &target, ConflictPolicy::Ask)
            .await
            .unwrap();
        let fs = w.server.fs().clone();
        w.until("more requests in flight", |_| fs.most_under_way() > START)
            .await;
        w.m.cancel(&ids[0]).unwrap();
        let v = w.finish(&ids).await;
        assert_eq!(v[0].state, TransferState::Cancelled, "{direction:?}");
    }
    no_temp_files(&w.server.fs().paths_under(HOME));
    no_temp_files(&local_tree(&w.root()));
}
