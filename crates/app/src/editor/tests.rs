use std::path::Path;
use std::time::Duration;

use carapace_core::config::model::{AuthMethod, EnvironmentKind};
use carapace_core::config::{ConfigStore, HostInput};
use carapace_core::ssh::{EndReason, connection_id};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::choice::ChoiceKind;
use super::tab::Phase;
use super::*;
use crate::backend::Backend;
use crate::connect::{ConnState, Connections};
use crate::manage::host_editor::HostEditor;
use crate::model::AppModel;
use crate::shell::workspace::TabItem as _;
use crate::ui::DotStatus;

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

fn open_tab(
    backend: Backend,
    file: FileRef,
    cx: &mut TestAppContext,
) -> (Entity<EditorTab>, AnyWindowHandle) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        cx.set_global(backend);
        crate::model::init(cx);
        init(cx);
    });
    let mut tab = None;
    let handle = cx.add_window(|window, cx| {
        let view = cx.new(|cx| EditorTab::new(file, window, cx));
        tab = Some(view.clone());
        Root::new(view, window, cx)
    });
    let tab = tab.unwrap();
    wait(cx, |cx| tab.read_with(cx, |t, _| t.phase == Phase::Ready));
    (tab, handle.into())
}

fn edit(tab: &Entity<EditorTab>, handle: AnyWindowHandle, text: &str, cx: &mut TestAppContext) {
    cx.update_window(handle, |_, window, cx| {
        tab.update(cx, |t, cx| t.set_text(text, window, cx))
    })
    .unwrap();
}

fn save(tab: &Entity<EditorTab>, handle: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(handle, |_, window, cx| {
        tab.update(cx, |t, cx| t.save(window, cx))
    })
    .unwrap();
}

fn local(dir: &Path, name: &str, data: &[u8]) -> FileRef {
    let path = dir.join(name);
    std::fs::write(&path, data).unwrap();
    FileRef::Local {
        path: path.to_string_lossy().into_owned(),
    }
}

#[gpui_kit::test]
fn a_local_file_is_edited_and_saved_with_its_line_endings(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let file = local(files.path(), "app.conf", b"one\r\ntwo\r\n");
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    let (tab, handle) = open_tab(backend, file, cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.text(cx), "one\ntwo\n");
        assert!(!t.is_dirty());
        assert!(t.is_writable());
        assert_eq!(t.tab_info(cx).title, "app.conf");
    });

    edit(&tab, handle, "one\nthree\n", cx);
    tab.read_with(cx, |t, cx| {
        assert!(t.is_dirty());
        assert_eq!(t.tab_info(cx).title, "app.conf •");
    });
    save(&tab, handle, cx);
    wait(cx, |cx| tab.read_with(cx, |t, _| !t.is_dirty()));
    let saved = std::fs::read(files.path().join("app.conf")).unwrap();
    assert_eq!(saved, b"one\r\nthree\r\n");
    tab.read_with(cx, |t, _| assert!(t.error().is_none()));

    edit(&tab, handle, "one\n", cx);
    edit(&tab, handle, "one\nthree\n", cx);
    tab.read_with(cx, |t, _| assert!(!t.is_dirty(), "back to the saved text"));
}

#[gpui_kit::test]
fn a_save_over_an_outside_change_asks_then_overwrites(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let file = local(files.path(), "notes.txt", b"start\n");
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    let (tab, handle) = open_tab(backend, file, cx);

    std::fs::write(files.path().join("notes.txt"), b"changed elsewhere\n").unwrap();
    edit(&tab, handle, "mine\n", cx);
    save(&tab, handle, cx);
    wait(cx, |cx| {
        tab.read_with(cx, |t, _| t.conflict == Some(ChoiceKind::Changed))
    });
    assert_eq!(
        std::fs::read(files.path().join("notes.txt")).unwrap(),
        b"changed elsewhere\n",
        "nothing written before the answer"
    );
    cx.update_window(handle, |_, window, cx| {
        window.click(("editor-choice", 0usize), cx)
    })
    .unwrap();
    wait(cx, |cx| tab.read_with(cx, |t, _| !t.is_dirty()));
    assert_eq!(
        std::fs::read(files.path().join("notes.txt")).unwrap(),
        b"mine\n"
    );
}

#[gpui_kit::test]
fn keep_editing_leaves_the_outside_change_alone(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let file = local(files.path(), "notes.txt", b"start\n");
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    let (tab, handle) = open_tab(backend, file, cx);

    std::fs::write(files.path().join("notes.txt"), b"theirs\n").unwrap();
    edit(&tab, handle, "mine\n", cx);
    save(&tab, handle, cx);
    wait(cx, |cx| tab.read_with(cx, |t, _| t.conflict.is_some()));
    // The last button is the safe one.
    cx.update_window(handle, |_, window, cx| {
        window.click(("editor-choice", 2usize), cx)
    })
    .unwrap();
    wait(cx, |cx| tab.read_with(cx, |t, _| t.conflict.is_none()));
    tab.read_with(cx, |t, _| assert!(t.is_dirty()));
    assert_eq!(
        std::fs::read(files.path().join("notes.txt")).unwrap(),
        b"theirs\n"
    );
}

#[gpui_kit::test]
fn a_binary_local_file_is_not_opened(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("blob.bin");
    std::fs::write(&path, [0xff, 0xfe, 0x00, 0x80, 0x81]).unwrap();
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(backend);
        crate::model::init(cx);
    });
    let failed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen = failed.clone();
    cx.add_window(|window, cx| {
        let file = FileRef::Local {
            path: path.to_string_lossy().into_owned(),
        };
        let view = cx.new(|cx| EditorTab::new(file, window, cx));
        cx.subscribe(&view, move |_, _, e: &OpenFailed, _| {
            *seen.borrow_mut() = Some(e.0.clone())
        })
        .detach();
        Root::new(view, window, cx)
    });
    wait(cx, |_| failed.borrow().is_some());
    let message = failed.borrow().clone().unwrap();
    assert!(message.contains("blob.bin"), "{message}");
}

#[gpui_kit::test]
fn a_remote_file_is_read_and_saved_over_sftp(cx: &mut TestAppContext) {
    use carapace_core::ssh::test_server::{manager_for, start_server};
    use carapace_core::ssh::test_sftp::HOME;

    let runtime = Backend::test_runtime();
    let (server, connected) = runtime.block_on(async {
        let server = start_server(91).await;
        let connected = manager_for(&server, "h1");
        connected.connect().await.unwrap();
        (server, connected)
    });
    let path = format!("{HOME}/site.conf");
    server.fs().data(&path, b"listen 80;\n".to_vec());
    let carapace_core::ssh::test_server::Connected {
        _dir: _keys,
        manager,
        secrets,
        ..
    } = connected;
    let home = tempfile::tempdir().unwrap();
    let backend = Backend::for_tests_with(
        home.path().to_path_buf(),
        runtime,
        secrets,
        manager,
        std::sync::Arc::new(crate::backend::NoLauncher),
    );
    let file = FileRef::Remote {
        host_id: "h1".into(),
        environment_id: None,
        connection_id: "h1".into(),
        path: path.clone(),
    };
    let (tab, handle) = open_tab(backend, file, cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.text(cx), "listen 80;\n");
        assert_eq!(t.language(), &super::language::Language::Ini);
    });
    edit(&tab, handle, "listen 8080;\n", cx);
    save(&tab, handle, cx);
    wait(cx, |cx| tab.read_with(cx, |t, _| !t.is_dirty()));
    assert_eq!(server.fs().contents(&path).unwrap(), b"listen 8080;\n");

    server.fs().data(&path, b"listen 443;\n".to_vec());
    edit(&tab, handle, "listen 81;\n", cx);
    save(&tab, handle, cx);
    wait(cx, |cx| {
        tab.read_with(cx, |t, _| t.conflict == Some(ChoiceKind::Changed))
    });
    // Reload from server: the buffer takes the server's text.
    cx.update_window(handle, |_, window, cx| {
        window.click(("editor-choice", 1usize), cx)
    })
    .unwrap();
    wait(cx, |cx| {
        tab.read_with(cx, |t, cx| t.text(cx) == "listen 443;\n" && !t.is_dirty())
    });
}

/// A tab on a remote file of `host_id`. Nothing serves it: only what it says of its session
/// is under test.
fn session_tab(
    backend: Backend,
    host_id: &str,
    environment_id: Option<&str>,
    cx: &mut TestAppContext,
) -> Entity<EditorTab> {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        cx.set_global(backend);
        crate::model::init(cx);
        crate::connect::init(cx);
        init(cx);
    });
    wait(cx, |cx| {
        cx.read(|cx| AppModel::global(cx).read(cx).config.is_some())
    });
    let file = FileRef::Remote {
        host_id: host_id.to_owned(),
        environment_id: environment_id.map(str::to_owned),
        connection_id: connection_id(host_id, environment_id),
        path: "/etc/site.conf".into(),
    };
    let mut tab = None;
    cx.add_window(|window, cx| {
        let view = cx.new(|cx| EditorTab::new(file, window, cx));
        tab = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.run_until_parked();
    tab.unwrap()
}

fn new_host(
    store: &ConfigStore,
    project_id: Option<&str>,
    name: &str,
    jump: Option<&str>,
) -> String {
    let input = HostInput {
        name: name.into(),
        hostname: "example.test".into(),
        port: "22".into(),
        username: "deploy".into(),
        auth: AuthMethod::Agent,
        jump_host_id: jump.map(str::to_owned),
    };
    store.create_host(project_id, None, &input).unwrap().id
}

fn banner(tab: &Entity<EditorTab>, cx: &mut TestAppContext) -> Option<(String, bool)> {
    tab.read_with(cx, |t, cx| {
        t.session_banner(cx)
            .map(|(text, reconnect)| (text.to_string(), reconnect))
    })
}

/// Reloads the model and waits until it shows what `done` expects.
fn reload(cx: &mut TestAppContext, done: impl Fn(&AppModel) -> bool) {
    cx.update(|cx| AppModel::global(cx).update(cx, |m, cx| m.reload(cx)));
    wait(cx, |cx| cx.read(|cx| done(AppModel::global(cx).read(cx))));
}

#[gpui_kit::test]
fn a_deleted_environment_is_named_by_the_last_name_it_had(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    let store = backend.store.clone();
    let project = store.create_project("Shop").unwrap().id;
    let env = store
        .create_environment(&project, "Staging", EnvironmentKind::Staging)
        .unwrap()
        .id;
    let host = new_host(&store, Some(&project), "web-1", None);
    let tab = session_tab(backend, &host, Some(&env), cx);

    store
        .update_environment(&project, &env, "Preprod", EnvironmentKind::Staging)
        .unwrap();
    reload(cx, |m| {
        m.project(&project)
            .and_then(|p| p.environment(&env))
            .is_some_and(|e| e.name == "Preprod")
    });
    store.delete_environment(&project, &env).unwrap();
    reload(cx, |m| {
        m.project(&project)
            .is_some_and(|p| p.environment(&env).is_none())
    });

    assert_eq!(
        banner(&tab, cx),
        Some((
            "Session ended: environment “Preprod” was deleted. Your changes cannot be saved \
             here; you can still copy them."
                .to_owned(),
            false
        ))
    );
}

#[gpui_kit::test]
fn an_environment_the_tab_never_saw_is_not_shown_by_its_id(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    let project = backend.store.create_project("Shop").unwrap().id;
    let host = new_host(&backend.store, Some(&project), "web-1", None);
    let tab = session_tab(backend, &host, Some("3f2c9b1e-gone"), cx);

    assert_eq!(
        banner(&tab, cx),
        Some((
            "Session ended: its environment was deleted. Your changes cannot be saved here; you \
             can still copy them."
                .to_owned(),
            false
        ))
    );
}

#[gpui_kit::test]
fn the_banner_says_why_the_connection_ended(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    let jump = new_host(&backend.store, None, "bastion", None);
    let host = new_host(&backend.store, None, "db-1", Some(&jump));
    let tab = session_tab(backend, &host, None, cx);
    tab.update(cx, |t, _| t.phase = Phase::Ready);
    let connections = cx.read(|cx| Connections::global(cx).unwrap());
    let id = connection_id(&host, None);
    let end = |reason, jump: Option<&str>, cx: &mut TestAppContext| {
        let jump = jump.map(str::to_owned);
        connections.update(cx, |c, cx| {
            c.update_registry(cx, |r| r.ended(&id, reason, jump))
        });
    };
    let dot = |cx: &mut TestAppContext| tab.read_with(cx, |t, cx| t.tab_info(cx).status);
    let through_jump = Some((
        "The connection to bastion ended. Your changes are kept; reconnect to save.".to_owned(),
        true,
    ));

    end(EndReason::Jump, Some(&jump), cx);
    assert_eq!(banner(&tab, cx), through_jump);
    assert_eq!(dot(cx), DotStatus::Lost.into());

    // An attempt to connect again clears the reason; the jump host is still named.
    connections.update(cx, |c, cx| c.update_registry(cx, |r| r.start(&host, None)));
    assert_eq!(banner(&tab, cx), through_jump);

    end(EndReason::Lost, None, cx);
    assert_eq!(
        banner(&tab, cx).unwrap().0,
        "Connection lost. Your changes are kept; reconnect to save."
    );
    assert_eq!(dot(cx), DotStatus::Lost.into());

    end(EndReason::User, None, cx);
    assert_eq!(
        banner(&tab, cx).unwrap().0,
        "Disconnected. Your changes are kept; reconnect to save."
    );
    assert_eq!(dot(cx), DotStatus::Idle.into());

    connections.update(cx, |c, cx| {
        c.update_registry(cx, |r| r.set_state(&id, ConnState::Connected))
    });
    assert_eq!(banner(&tab, cx), None);
}

#[test]
fn the_quit_warning_names_what_would_be_lost() {
    assert_eq!(quit_warning(&[], &[], 0), None);
    let unsaved = vec!["a".to_owned(), "b".into(), "c".into(), "d".into()];
    assert_eq!(
        quit_warning(&unsaved, &["x.env".into()], 0).unwrap(),
        "Unsaved in Carapace: a, b, c and 1 more\nNot uploaded from your editor: x.env"
    );
    assert_eq!(
        quit_warning(&[], &[], 1).unwrap(),
        "1 transfer is still running. Quitting stops it."
    );
    assert_eq!(
        quit_warning(&["a".into()], &[], 3).unwrap(),
        "Unsaved in Carapace: a\n3 transfers are still running. Quitting stops them."
    );
}

/// A window over the workspace with a New host tab open in it.
fn host_tab(cx: &mut TestAppContext) -> (Entity<HostEditor>, AnyWindowHandle, tempfile::TempDir) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let (backend, _) = Backend::for_tests(home.path().to_path_buf());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        cx.set_global(backend);
        crate::model::init(cx);
        crate::shell::workspace::init(cx);
        init(cx);
    });
    let handle = cx.add_window(|window, cx| {
        crate::manage::new_host(None, None, window, cx);
        let view = Workspace::global(cx).read(cx).tabs[0].view.clone();
        Root::new(view, window, cx)
    });
    let editor = cx.read(|cx| {
        Workspace::global(cx).read(cx).tabs[0]
            .view
            .clone()
            .downcast::<HostEditor>()
            .unwrap()
    });
    (editor, handle.into(), home)
}

fn tab_count(cx: &mut TestAppContext) -> usize {
    cx.read(|cx| Workspace::global(cx).read(cx).tabs.len())
}

fn close_first(handle: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(handle, |_, window, cx| {
        close_tab(&Workspace::global(cx), 0, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_pristine_new_host_tab_closes_without_asking(cx: &mut TestAppContext) {
    let (editor, handle, _home) = host_tab(cx);
    editor.read_with(cx, |e, cx| assert!(!e.is_dirty(cx)));
    close_first(handle, cx);
    assert_eq!(tab_count(cx), 0);
}

#[gpui_kit::test]
fn closing_a_filled_new_host_tab_asks_first(cx: &mut TestAppContext) {
    let (editor, handle, _home) = host_tab(cx);
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.fill_for_tests("web-1", window, cx))
    })
    .unwrap();
    editor.read_with(cx, |e, cx| assert!(e.is_dirty(cx)));
    cx.read(|cx| assert_eq!(modified(cx), ["web-1"]));

    close_first(handle, cx);
    assert_eq!(tab_count(cx), 1, "kept until answered");
    // Cancel keeps the tab and what was typed.
    cx.update_window(handle, |_, window, cx| {
        window.click(("editor-choice", 0usize), cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(tab_count(cx), 1);

    close_first(handle, cx);
    // Don't save drops it.
    cx.update_window(handle, |_, window, cx| {
        window.click(("editor-choice", 1usize), cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(tab_count(cx), 0);
}

#[gpui_kit::test]
fn save_in_the_close_question_saves_the_host_then_closes(cx: &mut TestAppContext) {
    let (editor, handle, home) = host_tab(cx);
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |e, cx| e.fill_for_tests("web-1", window, cx))
    })
    .unwrap();
    close_first(handle, cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(("editor-choice", 2usize), cx)
    })
    .unwrap();
    wait(cx, |cx| tab_count(cx) == 0);
    let data = std::fs::read_to_string(home.path().join("data.json")).unwrap();
    assert!(data.contains("web-1.example.test"));
}
