use std::time::Duration;

use carapace_core::config::EditorMode;
use carapace_core::external::{ExternalEdits, State};
use gpui_kit::TestAppContext;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;

use super::*;
use crate::backend::Backend;

fn wait(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..500 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out");
}

fn start(home: &std::path::Path, cx: &mut TestAppContext) -> Entity<EditedFiles> {
    cx.executor().allow_parking();
    let (backend, _) = Backend::for_tests(home.to_path_buf());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        cx.set_global(backend);
        crate::model::init(cx);
        init_for_tests(cx)
    })
}

#[gpui_kit::test]
fn copies_left_by_a_crash_are_listed_and_cannot_be_uploaded_without_their_host(
    cx: &mut TestAppContext,
) {
    let home = tempfile::tempdir().unwrap();
    const GONE: &str = "6a1f0c2e-5b3d-4e8f-9a7c-1d2e3f4a5b6c";
    drop(ExternalEdits::with_recovered(home.path(), &[(GONE, None)]));
    let edited = start(home.path(), cx);
    let file = edited.read_with(cx, |e, _| {
        assert_eq!(e.files.len(), 1);
        assert_eq!(e.attention(), 1);
        e.files[0].clone()
    });
    assert_eq!(file.state, State::Recovered);
    assert!(!file.can_upload);
    assert_eq!(
        view::upload_blocker(&file, None).unwrap(),
        "The host no longer exists"
    );

    let handle = cx.add_window(|window, cx| {
        let page = cx.new(EditedFilesPage::new);
        Root::new(page, window, cx)
    });
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.find(("edited-open", 0usize));
        window.find(("edited-menu", 0usize));
        assert!(window.try_find("edited-stop-all").is_some());
        // The host is gone: no Upload row action.
        assert!(window.try_find(("edited-action", 0usize)).is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_editor_setting_is_saved_and_a_bad_app_refused(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    start(home.path(), cx);
    cx.update(|cx| change_setting(EditorMode::Custom, None, true, cx));
    wait(cx, |cx| cx.read(|cx| editor_setting(cx).notice_seen));
    let saved = std::fs::read_to_string(home.path().join("settings.toml")).unwrap();
    assert!(saved.contains("custom"), "{saved}");

    let refused =
        cx.update(|cx| save_setting(EditorMode::Custom, Some("relative/editor".into()), true, cx));
    let mut result = None;
    let task = cx.spawn(async move |_| refused.await);
    wait(cx, |_| true);
    if let Some(r) = cx.foreground_executor().block_test(task).err() {
        result = Some(r.code);
    }
    assert_eq!(result, Some("invalid_input"));
    cx.read(|cx| assert_eq!(editor_setting(cx).app_path, None));
}
