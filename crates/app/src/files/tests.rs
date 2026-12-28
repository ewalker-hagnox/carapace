//! A files tab whose connection ends, against real SSH servers in this process.

use std::time::Duration;

use carapace_core::config::HostInput;
use carapace_core::config::model::{AuthMethod, EnvironmentKind};
use carapace_core::edit;
use carapace_core::resolve;
use carapace_core::secrets::{MemoryBackend, SecretKind};
use carapace_core::ssh::test_server::{
    SERVER_PASSWORD, TestServer, isolated_manager_with, start_server, trust_in,
};
use carapace_core::ssh::test_sftp::HOME;
use carapace_core::transfer::TransferState;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, TestAppContext, px, size};

use super::listing::SortKey;
use super::*;
use crate::backend::{Backend, BackendExt as _, NoLauncher};
use crate::connect::ConnState;

const LOST: &str = "Connection lost. This list may be out of date.";

/// A project with two environments and a chain of hosts, each reached through the one before;
/// the tab is on the last one, in the first environment.
struct Fixture {
    window: AnyWindowHandle,
    tab: Entity<FilesTab>,
    servers: Vec<TestServer>,
    hosts: Vec<String>,
    project: String,
    environments: [String; 2],
    local: tempfile::TempDir,
    keys: tempfile::TempDir,
    _home: tempfile::TempDir,
}

impl Fixture {
    /// Opens the tab and waits for its listing.
    fn new(cx: &mut TestAppContext, seed: u8, names: &[&str]) -> Self {
        cx.executor().allow_parking();
        let runtime = Backend::test_runtime();
        let servers: Vec<TestServer> = (0..names.len() as u8)
            .map(|i| runtime.block_on(start_server(seed + i)))
            .collect();
        let (home, keys) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for server in &servers {
            trust_in(keys.path(), server);
        }
        let fs = servers.last().unwrap().fs();
        fs.dir(&format!("{HOME}/logs"));
        for i in 0..80 {
            fs.data(&format!("{HOME}/f{i:02}.txt"), vec![b'x'; 200 - i]);
        }
        let (secrets, _) = MemoryBackend::store();
        let guard = runtime.enter();
        let manager = isolated_manager_with(keys.path(), secrets.clone());
        drop(guard);
        let backend = Backend::for_tests_with(
            home.path().to_path_buf(),
            runtime,
            secrets.clone(),
            manager,
            std::sync::Arc::new(NoLauncher),
        );
        let store = backend.store.clone();
        let project = store.create_project("shop").unwrap().id;
        let environments = ["Dev", "Test"].map(|name| {
            let kind = EnvironmentKind::Development;
            store.create_environment(&project, name, kind).unwrap().id
        });
        store
            .set_active_environment(&project, Some(&environments[0]))
            .unwrap();
        let mut hosts: Vec<String> = Vec::new();
        for (name, server) in names.iter().zip(&servers) {
            let input = HostInput {
                name: (*name).into(),
                hostname: "127.0.0.1".into(),
                port: server.port.to_string(),
                username: "me".into(),
                auth: AuthMethod::Password { password: None },
                jump_host_id: hosts.last().cloned(),
            };
            hosts.push(store.create_host(Some(&project), None, &input).unwrap().id);
        }
        let kind = SecretKind::Password;
        for (host, env) in hosts
            .iter()
            .flat_map(|h| environments.iter().map(move |e| (h, e)))
        {
            let target = resolve::target(&store, host, Some(env)).unwrap();
            let saved = target.saved.as_ref().unwrap();
            let secret = SERVER_PASSWORD.into();
            secrets
                .set_saved(saved, kind, &target.bound_to(kind), &secret)
                .unwrap();
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
            super::init(cx);
            cx.set_global(backend);
            crate::model::init(cx);
            crate::shell::workspace::init(cx);
            crate::tunnels::init_for_tests(cx);
            crate::connect::init(cx);
        });
        let last = hosts.last().unwrap().clone();
        poll(cx, "the model", |cx| {
            cx.read(|cx| AppModel::global(cx).read(cx).host(&last).is_some())
        });
        let mut tab = None;
        let window = cx.open_window(size(px(900.), px(600.)), |window, cx| {
            let view = cx.new(|cx| FilesTab::new(last, cx));
            tab = Some(view.clone());
            Root::new(view, window, cx)
        });
        let f = Self {
            window: window.into(),
            tab: tab.unwrap(),
            servers,
            hosts,
            project,
            environments,
            local: tempfile::tempdir().unwrap(),
            keys,
            _home: home,
        };
        f.update(cx, |tab, window, cx| {
            let local = f.local.path().to_str().unwrap().to_owned();
            tab.local.update(cx, |p, cx| p.navigate(local, cx));
            tab.connect(window, cx);
        });
        poll(cx, "the first listing", |cx| {
            f.tab
                .read_with(cx, |tab, _| matches!(tab.remote, Remote::Open(..)))
        });
        f.listed(cx);
        f
    }

    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut FilesTab, &mut Window, &mut Context<FilesTab>) -> R,
    ) -> R {
        let result = cx
            .update_window(self.window, |_, w, cx| {
                self.tab.update(cx, |tab, cx| f(tab, w, cx))
            })
            .unwrap();
        cx.run_until_parked();
        result
    }

    fn pane(&self, cx: &mut TestAppContext) -> Entity<FilePane> {
        self.tab.read_with(cx, |tab, _| match &tab.remote {
            Remote::Open(pane, _) => pane.clone(),
            _ => panic!("no remote pane"),
        })
    }

    fn listed(&self, cx: &mut TestAppContext) {
        let pane = self.pane(cx);
        poll(cx, "the listing", |cx| {
            pane.read_with(cx, |p, _| !p.is_loading() && p.path().is_some())
        });
    }

    fn names(&self, cx: &mut TestAppContext) -> Vec<String> {
        let pane = self.pane(cx);
        pane.read_with(cx, |p, _| p.rows().iter().map(|e| e.name.clone()).collect())
    }

    fn selected(&self, cx: &mut TestAppContext) -> Vec<String> {
        let pane = self.pane(cx);
        pane.read_with(cx, |p, _| {
            let rows = p.rows().iter();
            rows.filter(|e| p.selection().has(&e.path))
                .map(|e| e.name.clone())
                .collect()
        })
    }

    fn select(&self, name: &str, extend: bool, cx: &mut TestAppContext) {
        let ix = self.names(cx).iter().position(|n| n == name).unwrap();
        self.pane(cx)
            .update(cx, |p, cx| p.select_index(ix, extend, cx));
        self.shows("pane-remote", cx);
    }

    /// The text of the bar, if it shows.
    fn bar(&self, cx: &mut TestAppContext) -> Option<String> {
        let shown = self.shows("files-reconnect", cx) || self.shows("connect-cancel", cx);
        let text = self.tab.read_with(cx, |tab, cx| {
            Some(tab.bar_text(tab.down()?, cx).to_string())
        });
        assert_eq!(shown, text.is_some());
        text
    }

    fn wait_for_bar(&self, text: &str, cx: &mut TestAppContext) {
        poll(cx, text, |cx| self.bar(cx).as_deref() == Some(text));
        assert!(self.shows("files-reconnect", cx));
    }

    fn wait_until_back(&self, cx: &mut TestAppContext) {
        poll(cx, "no bar", |cx| self.bar(cx).is_none());
        self.listed(cx);
        assert_eq!(self.dot(cx), DotStatus::Connected);
    }

    fn shows(&self, id: &'static str, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window, |_, w, cx| {
            w.render_frame(cx);
            w.try_find(id).is_some()
        })
        .unwrap()
    }

    fn click(&self, id: &'static str, cx: &mut TestAppContext) {
        poll(cx, id, |cx| self.shows(id, cx));
        cx.update_window(self.window, |_, w, cx| w.click(id, cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, w, cx| {
            w.render_frame(cx);
            w.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn focus_list(&self, cx: &mut TestAppContext) {
        let pane = self.pane(cx);
        cx.update_window(self.window, |_, w, cx| {
            let list = pane.read(cx).focus_handle(cx);
            w.focus(&list, cx);
        })
        .unwrap();
    }

    fn list_focused(&self, cx: &mut TestAppContext) -> bool {
        let pane = self.pane(cx);
        cx.update_window(self.window, |_, w, cx| {
            w.render_frame(cx);
            pane.read(cx).focus_handle(cx).is_focused(w)
        })
        .unwrap()
    }

    fn reconnect_focused(&self, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window, |_, w, cx| {
            w.render_frame(cx);
            w.find("files-reconnect").focused() == Some(true)
        })
        .unwrap()
    }

    fn dot(&self, cx: &mut TestAppContext) -> DotStatus {
        self.tab
            .read_with(cx, |tab, cx| match tab.tab_info(cx).status {
                crate::shell::workspace::TabStatus::Connection(dot) => dot,
                other => panic!("{other:?}"),
            })
    }

    fn drop_clients(&self, i: usize, cx: &mut TestAppContext) {
        cx.read(|cx| {
            cx.backend()
                .block_on_for_tests(self.servers[i].drop_clients())
        });
    }

    fn host(&self) -> String {
        self.hosts.last().unwrap().clone()
    }

    /// Connects the host of the tab as another tab would.
    fn connect_elsewhere(&self, env: usize, cx: &mut TestAppContext) {
        let (host, env) = (self.host(), Some(self.environments[env].clone()));
        cx.update_window(self.window, |_, w, cx| {
            crate::connect::connect(host, env, w, cx).detach()
        })
        .unwrap();
    }

    fn disconnect(&self, env: usize, cx: &mut TestAppContext) {
        let host = self.host();
        cx.update(|cx| {
            crate::connect::disconnect(&host, Some(&self.environments[env]), cx).detach()
        });
    }

    fn activate(&self, env: usize, cx: &mut TestAppContext) {
        let id = self.environments[env].clone();
        cx.update(|cx| {
            let store = cx.backend().store.clone();
            edit::set_active_environment(&store, &self.project, Some(&id)).unwrap();
            AppModel::global(cx).update(cx, |m, cx| m.reload(cx));
        });
        let host = self.host();
        poll(cx, "the switch", |cx| {
            cx.read(|cx| AppModel::global(cx).read(cx).active_environment(&host))
                == Some(id.clone())
        });
    }

    fn state(&self, env: usize, cx: &mut TestAppContext) -> ConnState {
        let id = connection_id(&self.host(), Some(&self.environments[env]));
        cx.read(|cx| {
            let connections = Connections::global(cx).unwrap().read(cx);
            connections
                .registry
                .get(&id)
                .map_or(ConnState::Idle, |e| e.state)
        })
    }

    fn notifications(&self, cx: &mut TestAppContext) -> usize {
        cx.update_window(self.window, |_, w, cx| w.notifications(cx).len())
            .unwrap()
    }

    fn jobs(&self, cx: &mut TestAppContext) -> Vec<TransferState> {
        cx.update(|cx| {
            let queue = TransferQueue::global(cx);
            let id = connection_id(&self.host(), Some(&self.environments[0]));
            queue.read(cx).jobs_of(&id).map(|j| j.state).collect()
        })
    }
}

fn poll(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..800 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        // Timers of the app (retries, dialog closing) run on the test clock.
        cx.executor().advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never happened: {what}");
}

/// Checks `holds` while everything that could undo it has time to happen, on the servers too.
fn stays(cx: &mut TestAppContext, what: &str, holds: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..30 {
        cx.run_until_parked();
        assert!(holds(cx), "no longer true: {what}");
        cx.executor().advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn a_lost_connection_keeps_the_list_and_a_reconnect_refreshes_it(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 30, &["web"]);
    let pane = f.pane(cx);
    assert_eq!(f.bar(cx), None);
    pane.update(cx, |p, cx| {
        p.toggle_hidden(cx);
        p.sort_by(SortKey::Size, cx);
    });
    f.select("f70.txt", false, cx);
    f.select("f68.txt", true, cx);
    // The selection is out of sight: a new listing must not scroll back to it.
    pane.update(cx, |p, _| p.scroll_to(60));
    f.bar(cx);
    let (names, offset) = (f.names(cx), pane.read_with(cx, |p, _| p.offset()));
    assert!(offset < px(0.));

    f.drop_clients(0, cx);
    f.wait_for_bar(LOST, cx);
    assert_eq!(f.dot(cx), DotStatus::Lost);
    assert_eq!(f.names(cx), names);
    assert_eq!(f.selected(cx).len(), 3);
    assert_eq!(pane.read_with(cx, |p, _| p.offset()), offset);

    let fs = f.servers[0].fs();
    fs.remove(&format!("{HOME}/f69.txt"));
    fs.data(&format!("{HOME}/new.txt"), b"new".to_vec());
    f.click("files-reconnect", cx);
    f.wait_until_back(cx);
    assert_eq!(f.pane(cx), pane, "the pane stays in place");
    let now = f.names(cx);
    assert!(now.contains(&"new.txt".to_owned()) && !now.contains(&"f69.txt".to_owned()));
    assert!(now.contains(&".profile".to_owned()), "hidden files stay");
    let position = |name: &str| now.iter().position(|n| n == name).unwrap();
    assert!(position("f79.txt") < position("f01.txt"), "sorted by size");
    let mut selected = f.selected(cx);
    selected.sort();
    assert_eq!(selected, ["f68.txt", "f70.txt"]);
    assert_eq!(pane.read_with(cx, |p, _| p.offset()), offset);
}

#[gpui_kit::test]
fn a_deliberate_disconnect_says_so(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 34, &["web"]);
    f.disconnect(0, cx);
    f.wait_for_bar("Disconnected. This list may be out of date.", cx);
    assert_eq!(f.dot(cx), DotStatus::Idle);
    // Another tab of the host connects it again.
    f.connect_elsewhere(0, cx);
    f.wait_until_back(cx);
    // And a connect on the open connection does not touch the list.
    f.connect_elsewhere(0, cx);
    stays(cx, "no bar", |cx| {
        f.bar(cx).is_none() && f.dot(cx) == DotStatus::Connected
    });
}

#[gpui_kit::test]
fn a_lost_jump_host_is_named(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 38, &["bastion", "db"]);
    f.drop_clients(0, cx);
    f.wait_for_bar(
        "The connection to bastion ended. This list may be out of date.",
        cx,
    );
    f.click("files-reconnect", cx);
    f.wait_until_back(cx);
}

#[gpui_kit::test]
fn refusing_a_host_key_keeps_the_bar_with_the_reason(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 42, &["web"]);
    f.drop_clients(0, cx);
    f.wait_for_bar(LOST, cx);
    let known = f.keys.path().join("known_hosts");

    std::fs::remove_file(&known).unwrap();
    f.click("files-reconnect", cx);
    poll(cx, "the unknown key", |cx| f.shows("host-key-reject", cx));
    assert_eq!(f.bar(cx).as_deref(), Some("Verify host key"));
    assert!(f.shows("connect-cancel", cx));
    f.click("host-key-reject", cx);
    let refused = |cx: &mut TestAppContext| {
        let text = f.bar(cx).unwrap_or_default();
        text.starts_with("Could not reconnect. ") && text.len() > "Could not reconnect. ".len()
    };
    poll(cx, "the reason", refused);
    assert_eq!(f.servers[0].open_sessions(), 0);
    let unknown = f.bar(cx);

    trust_in(f.keys.path(), &f.servers[0]);
    let saved = std::fs::read(&known).unwrap();
    f.servers[0].set_host_key(carapace_core::ssh::test_server::ed25519(200));
    f.click("files-reconnect", cx);
    f.click("host-key-close", cx);
    poll(cx, "the reason of a changed key", |cx| {
        refused(cx) && f.bar(cx) != unknown
    });
    assert_eq!(f.servers[0].open_sessions(), 0);
    assert_eq!(std::fs::read(&known).unwrap(), saved, "no key is accepted");
    assert_eq!(f.dot(cx), DotStatus::Lost);
}

#[gpui_kit::test]
fn cancelling_brings_the_previous_text_back(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 46, &["web"]);
    f.disconnect(0, cx);
    let before = "Disconnected. This list may be out of date.";
    f.wait_for_bar(before, cx);
    std::fs::remove_file(f.keys.path().join("known_hosts")).unwrap();
    let notes = f.notifications(cx);
    f.click("files-reconnect", cx);
    poll(cx, "the prompt", |cx| f.shows("host-key-reject", cx));
    let (host, env) = (f.host(), f.environments[0].clone());
    cx.update(|cx| crate::connect::cancel(&host, Some(&env), cx));
    f.wait_for_bar(before, cx);
    stays(cx, "the text before", |cx| {
        f.bar(cx).as_deref() == Some(before) && f.notifications(cx) == notes
    });
    assert_eq!(f.dot(cx), DotStatus::Idle);

    // Failed from another tab: this one does not know why.
    f.connect_elsewhere(0, cx);
    f.click("host-key-reject", cx);
    f.wait_for_bar("Could not reconnect.", cx);
}

#[gpui_kit::test]
fn the_tab_keeps_its_own_environment(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 50, &["web"]);
    f.activate(1, cx);
    f.connect_elsewhere(1, cx);
    poll(cx, "the other connection", |cx| {
        f.state(1, cx) == ConnState::Connected
    });
    f.disconnect(1, cx);
    poll(cx, "its end", |cx| f.state(1, cx) == ConnState::Idle);
    assert_eq!(f.bar(cx), None);
    assert_eq!(f.dot(cx), DotStatus::Connected);

    f.connect_elsewhere(1, cx);
    poll(cx, "the other connection", |cx| {
        f.state(1, cx) == ConnState::Connected
    });
    f.disconnect(0, cx);
    f.wait_for_bar("Disconnected. This list may be out of date.", cx);
    assert_eq!(f.dot(cx), DotStatus::Idle);
    f.click("files-reconnect", cx);
    f.wait_until_back(cx);
    assert_eq!(f.state(0, cx), ConnState::Connected);

    // Its environment is deleted: the list cannot be refreshed any more.
    f.disconnect(0, cx);
    f.wait_for_bar("Disconnected. This list may be out of date.", cx);
    cx.update(|cx| {
        let store = cx.backend().store.clone();
        store
            .delete_environment(&f.project, &f.environments[0])
            .unwrap();
        AppModel::global(cx).update(cx, |m, cx| m.reload(cx));
    });
    poll(cx, "the page to connect", |cx| f.shows("pane-connect", cx));
    assert_eq!(f.bar(cx), None);
}

#[gpui_kit::test]
fn nothing_is_sent_while_offline(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 54, &["web"]);
    std::fs::write(f.local.path().join("up.txt"), b"up").unwrap();
    let pane = f.pane(cx);
    f.drop_clients(0, cx);
    f.wait_for_bar(LOST, cx);
    // The server is reachable again under the same id, but this tab has not been told: whatever
    // it sent now would go through.
    let link = f.update(cx, |tab, _, _| {
        match std::mem::replace(&mut tab.remote, Remote::Failed) {
            Remote::Open(_, link) => link,
            _ => unreachable!(),
        }
    });
    f.connect_elsewhere(0, cx);
    poll(cx, "the connection", |cx| {
        f.state(0, cx) == ConnState::Connected
    });
    f.update(cx, |tab, _, _| {
        tab.remote = Remote::Open(pane.clone(), link)
    });
    let paths = f.servers[0].fs().paths_under("/home");
    let opens = f.servers[0].sftp_opens();
    let names = f.names(cx);
    let quiet = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        assert!(!pane.read_with(cx, |p, _| p.is_loading() || p.is_busy()));
        assert!(!f.shows("dialog", cx));
        assert_eq!(f.names(cx), names);
        assert!(f.jobs(cx).is_empty());
    };

    let keys = [
        ("logs", "enter"),
        ("f01.txt", "enter"),
        ("f01.txt", "shift-enter"),
        ("f01.txt", "f2"),
        ("f01.txt", "delete"),
        ("logs", "backspace"),
        ("logs", "f5"),
    ];
    for (name, key) in keys {
        f.select(name, false, cx);
        f.focus_list(cx);
        f.press(key, cx);
        quiet(cx);
        assert!(
            f.reconnect_focused(cx),
            "{key} on {name} goes to the button"
        );
    }

    for id in ["pane-transfer", "pane-up", "pane-refresh", "pane-mkdir"] {
        cx.update_window(f.window, |_, w, cx| {
            w.render_frame(cx);
            w.within("pane-remote").click(id, cx);
        })
        .unwrap();
        quiet(cx);
    }

    let entry = |name: &str, cx: &mut TestAppContext| {
        pane.read_with(cx, |p, _| {
            p.rows().iter().find(|e| e.name == name).cloned().unwrap()
        })
    };
    let (dir, file) = (entry("logs", cx), entry("f01.txt", cx));
    let act = |cx: &mut TestAppContext,
               run: &dyn Fn(&mut FilePane, &mut Window, &mut Context<FilePane>)| {
        cx.update_window(f.window, |_, w, cx| pane.update(cx, |p, cx| run(p, w, cx)))
            .unwrap();
        quiet(cx);
    };
    // What a context menu opened before the loss still calls.
    act(cx, &|p, w, cx| p.open(&dir, w, cx));
    act(cx, &|p, w, cx| p.edit(&file, false, w, cx));
    act(cx, &|p, w, cx| p.edit(&file, true, w, cx));
    act(cx, &|p, w, cx| p.rename(file.clone(), w, cx));
    act(cx, &|p, w, cx| p.delete(vec![file.clone()], w, cx));
    act(cx, &|p, w, cx| p.new_folder(w, cx));
    act(cx, &|p, _, cx| p.navigate("/home".into(), cx));
    act(cx, &|p, _, cx| p.show("/home".into(), None, cx));
    act(cx, &|p, _, cx| p.send_selection(cx));

    // Both directions, as a drop or a menu of either pane asks for them.
    let up = f.local.path().join("up.txt").to_str().unwrap().to_owned();
    let transfer = |sources: Vec<String>, target_dir: String| PaneTransfer {
        sources,
        target_dir,
    };
    let local_dir = f.local.path().to_str().unwrap().to_owned();
    f.update(cx, |tab, _, cx| {
        let local = tab.local.clone();
        let upload = transfer(vec![up.clone()], HOME.into());
        let download = transfer(vec![file.path.clone()], local_dir);
        tab.on_pane(local.clone(), &PaneEvent::Send(upload.clone()), cx);
        tab.on_pane(pane.clone(), &PaneEvent::Receive(upload), cx);
        tab.on_pane(pane.clone(), &PaneEvent::Send(download.clone()), cx);
        tab.on_pane(local, &PaneEvent::Receive(download), cx);
    });
    quiet(cx);
    stays(cx, "no transfer", |cx| f.jobs(cx).is_empty());
    assert_eq!(f.servers[0].fs().paths_under("/home"), paths);
    assert_eq!(f.servers[0].sftp_opens(), opens);
    let tabs = cx.read(|cx| Workspace::global(cx).read(cx).tabs.len());
    assert_eq!(tabs, 0, "no editor opened");
}

#[gpui_kit::test]
fn a_question_open_when_the_connection_ends_changes_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 58, &["web"]);
    f.focus_list(cx);
    f.select("f01.txt", false, cx);
    f.press("f2", cx);
    poll(cx, "the dialog", |cx| f.shows("name-save", cx));
    f.drop_clients(0, cx);
    f.wait_for_bar(LOST, cx);
    cx.update_window(f.window, |_, w, cx| w.input("x", cx))
        .unwrap();
    f.click("name-save", cx);
    stays(cx, "the dialog", |cx| f.shows("name-save", cx));
    f.click("name-cancel", cx);
    poll(cx, "the dialog closed", |cx| !f.shows("dialog", cx));

    let notes = f.notifications(cx);
    let pane = f.pane(cx);
    let entry = pane.read_with(cx, |p, _| p.rows()[0].clone());
    cx.update_window(f.window, |_, w, cx| {
        pane.update(cx, |p, cx| p.delete_now(vec![entry], w, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(f.notifications(cx), notes + 1, "it says it did not delete");
    assert!(!pane.read_with(cx, |p, _| p.is_busy()));
}

#[gpui_kit::test]
fn a_late_listing_of_the_old_connection_is_ignored(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 62, &["web"]);
    let pane = f.pane(cx);
    let focus = f.tab.read_with(cx, |tab, _| tab.action_focus.clone());
    pane.update(cx, |p, cx| {
        p.navigate(format!("{HOME}/logs"), cx);
        p.set_offline(Some(focus), cx);
    });
    stays(cx, "the folder shown", |cx| {
        pane.read_with(cx, |p, _| p.path() == Some(HOME) && !p.is_loading())
    });
    pane.update(cx, |p, cx| {
        p.set_online(cx);
        p.set_offline(None, cx);
        p.set_online(cx);
    });
    f.listed(cx);
    assert!(pane.read_with(cx, |p, _| p.path() == Some(HOME)));
}

#[gpui_kit::test]
fn a_failed_upload_keeps_the_list_and_waits_for_a_retry(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 66, &["web"]);
    let source = f.local.path().join("big.bin");
    std::fs::write(&source, vec![7; 4 << 20]).unwrap();
    f.servers[0].fs().set_delay(200);
    f.update(cx, |tab, _, cx| {
        let upload = PaneTransfer {
            sources: vec![source.to_str().unwrap().to_owned()],
            target_dir: HOME.into(),
        };
        let local = tab.local.clone();
        tab.on_pane(local, &PaneEvent::Send(upload), cx);
    });
    poll(cx, "the upload", |cx| {
        f.jobs(cx) == [TransferState::Running]
    });
    f.drop_clients(0, cx);
    f.wait_for_bar(LOST, cx);
    poll(cx, "its failure", |cx| {
        f.jobs(cx) == [TransferState::Failed]
    });
    stays(cx, "the listing", |cx| {
        f.names(cx).contains(&"f01.txt".to_owned())
    });
    f.servers[0].fs().set_delay(0);
    f.click("files-reconnect", cx);
    f.wait_until_back(cx);
    stays(cx, "no transfer starts by itself", |cx| {
        f.jobs(cx) == [TransferState::Failed]
    });
}

#[gpui_kit::test]
fn the_focus_goes_from_the_bar_to_the_list(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 70, &["web"]);
    f.focus_list(cx);
    f.drop_clients(0, cx);
    f.wait_for_bar(LOST, cx);
    assert!(f.list_focused(cx), "a loss does not move the focus");
    f.press("f5", cx);
    assert!(f.reconnect_focused(cx));
    f.press("enter", cx);
    f.wait_until_back(cx);
    assert!(f.list_focused(cx));
}

#[gpui_kit::test]
fn the_button_goes_under_the_text_in_a_narrow_pane(cx: &mut TestAppContext) {
    struct Narrow;
    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex().items_start().children([220., 600.].map(|w| {
                div().flex_none().w(px(w)).child(
                    ConnectionBar::new(SharedString::from(format!("bar-{w}")), LOST)
                        .icon(IconName::Unplug)
                        .warning(true)
                        .child(Button::new(SharedString::from(format!("act-{w}"))).label("Go")),
                )
            }))
        }
    }
    cx.update(gpui_kit::init);
    let window = cx.open_window(size(px(900.), px(600.)), |window, cx| {
        let view = cx.new(|_| Narrow);
        Root::new(view, window, cx)
    });
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        let bounds = |id: &'static str| w.find(id).bounds();
        let (narrow, wide) = (bounds("act-220"), bounds("act-600"));
        assert!(narrow.left() > px(0.) && narrow.right() <= px(220.));
        assert!(narrow.top() > wide.bottom(), "{narrow:?} {wide:?}");
        assert!(wide.left() > px(600.) && wide.right() <= px(820.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_narrow_list_shows_the_names_only(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, 210, &["db"]);
    let titles = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, w, cx| {
            w.render_frame(cx);
            [SortKey::Name, SortKey::Size, SortKey::Modified].map(|key| {
                w.within("pane-remote")
                    .try_find(("file-header", key as usize))
                    .is_some()
            })
        })
        .unwrap()
    };
    poll(cx, "all titles", |cx| titles(cx) == [true; 3]);
    gpui_kit::VisualTestContext::from_window(f.window, cx)
        .simulate_resize(size(px(460.), px(480.)));
    poll(cx, "the name only", |cx| titles(cx) == [true, false, false]);
}
