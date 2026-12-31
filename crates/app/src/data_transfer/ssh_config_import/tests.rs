use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use carapace_core::config::model::AuthMethod;
use carapace_core::config::{ConfigFile, ConfigStore, Host, HostInput, Node};
use carapace_core::ssh_config::{Disk, FileKind, Files};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Context, IntoElement, Render, TestAppContext, size};

use super::*;
use crate::backend::Backend;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The dialog open over an empty window, on a home directory of its own.
struct Dialog {
    home: tempfile::TempDir,
    _data: tempfile::TempDir,
    store: Arc<ConfigStore>,
    handle: AnyWindowHandle,
    view: Entity<SshConfigImportView>,
    /// How many times the disk was about to be read.
    reads: Arc<AtomicUsize>,
}

const SHOP: &str = "\
Host db-1
  HostName 10.0.0.5
  User deploy
  ProxyJump bastion
  LocalForward 5432 localhost:5432
Host bastion
  HostName bastion.example.com
  User ops
Host web
  HostName web.example.com
  User me
  Port 2222
  ForwardAgent yes
Host corp-db
  User me
  ProxyCommand nc %h %p
";

const IMPORT: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};

fn input(name: &str, hostname: &str, user: &str) -> HostInput {
    HostInput {
        name: name.into(),
        hostname: hostname.into(),
        port: "22".into(),
        username: user.into(),
        auth: AuthMethod::Agent,
        jump_host_id: None,
    }
}

fn dialog(
    cx: &mut TestAppContext,
    config: Option<&str>,
    window: (f32, f32),
    fill: impl FnOnce(&ConfigStore) -> Target,
) -> Dialog {
    dialog_on(cx, config, window, fill, &Disk)
}

fn dialog_on(
    cx: &mut TestAppContext,
    config: Option<&str>,
    window: (f32, f32),
    fill: impl FnOnce(&ConfigStore) -> Target,
    files: &'static (dyn Files + Sync),
) -> Dialog {
    cx.executor().allow_parking();
    let (home, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::create_dir(home.path().join(".ssh")).unwrap();
    if let Some(config) = config {
        fs::write(home.path().join(".ssh/config"), config).unwrap();
    }
    let (backend, _memory) = Backend::for_tests(data.path().to_path_buf());
    let store = backend.store.clone();
    let target = fill(&store);
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        cx.set_global(backend);
        crate::model::init(cx);
        super::init(cx);
    });
    wait(cx, |cx| {
        cx.read(|cx| AppModel::global(cx).read(cx).config.is_some())
    });
    let handle: AnyWindowHandle = cx
        .open_window(size(px(window.0), px(window.1)), |window, cx| {
            let view = cx.new(|_| Blank);
            Root::new(view, window, cx)
        })
        .into();
    let reads = Arc::new(AtomicUsize::new(0));
    let (dir, count) = (home.path().to_path_buf(), reads.clone());
    let machine: FindMachine = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Some(Machine {
            home: dir.clone(),
            user: "local".into(),
            system_config: Some(dir.join("etc/ssh_config")),
            files,
        })
    });
    let view = cx
        .update_window(handle, |_, window, cx| {
            open_with(target, machine, window, cx)
        })
        .unwrap();
    let out = Dialog {
        home,
        _data: data,
        store,
        handle,
        view,
        reads,
    };
    out.act(cx, |w, cx| w.render_frame(cx));
    out
}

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

/// The dialog at Home on `config`, already read.
fn preview(cx: &mut TestAppContext, config: &str) -> Dialog {
    let d = dialog(cx, Some(config), (1000., 800.), |_| Target::default());
    d.read(cx);
    d
}

impl Dialog {
    fn act<T>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let out = cx
            .update_window(self.handle, |_, window, cx| f(window, cx))
            .unwrap();
        cx.run_until_parked();
        out
    }

    fn settle(&self, cx: &mut TestAppContext) {
        wait(cx, |cx| {
            self.view.read_with(cx, |v, _| {
                !v.busy && !matches!(v.step, Step::Source { reading: true, .. })
            })
        });
        self.act(cx, |w, cx| w.render_frame(cx));
    }

    fn read(&self, cx: &mut TestAppContext) {
        self.act(cx, |w, cx| w.click("ssh-import-read", cx));
        self.settle(cx);
    }

    fn pick(&self, cx: &mut TestAppContext, file: &str, content: &[u8]) {
        let path = self.home.path().join(file);
        fs::write(&path, content).unwrap();
        self.act(cx, |window, cx| {
            self.view.update(cx, |v, cx| {
                v.read(Source::File(path), window, cx);
            })
        });
        self.settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        self.act(cx, |w, cx| w.click(id, cx));
        self.act(cx, |w, cx| w.render_frame(cx));
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |w, cx| w.press(key, cx));
        self.act(cx, |w, cx| w.render_frame(cx));
    }

    fn label(&self, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        self.act(cx, |w, _| {
            w.try_find(id).and_then(|e| e.label().map(str::to_owned))
        })
    }

    #[track_caller]
    fn error(&self, cx: &mut TestAppContext) -> String {
        self.label(cx, "ssh-import-error").expect("an error")
    }

    fn index(&self, cx: &mut TestAppContext, name: &str) -> usize {
        self.view.read_with(cx, |v, _| {
            let plan = &v.preview().expect("a preview").choice.plan;
            plan.hosts.iter().position(|h| h.name == name).unwrap()
        })
    }

    /// The accessible name of a host's row, and whether it is checked.
    fn row(&self, cx: &mut TestAppContext, name: &str) -> (String, bool) {
        let id = format!("ssh-import-row-{}", self.index(cx, name));
        self.act(cx, |w, _| {
            let row = w.find(id);
            (
                row.label().unwrap().to_owned(),
                row.checked().unwrap_or_default(),
            )
        })
    }

    fn checked(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.view.read_with(cx, |v, _| {
            let choice = &v.preview().unwrap().choice;
            let hosts = choice.plan.hosts.iter().enumerate();
            hosts
                .filter(|(i, _)| choice.is_checked(*i))
                .map(|(_, h)| h.name.clone())
                .collect()
        })
    }

    fn toggle(&self, cx: &mut TestAppContext, name: &str) {
        let index = self.index(cx, name);
        self.click(cx, ("ssh-import-check", index));
    }

    fn current(&self, cx: &mut TestAppContext) -> String {
        self.view.read_with(cx, |v, _| {
            let p = v.preview().unwrap();
            p.choice.plan.hosts[p.list.current().unwrap()].name.clone()
        })
    }

    fn is_open(&self, cx: &mut TestAppContext) -> bool {
        self.act(cx, |w, cx| {
            w.render_frame(cx);
            w.try_find("dialog").is_some()
        })
    }

    fn saved(&self) -> ConfigFile {
        self.store.snapshot().unwrap()
    }

    fn hosts(&self) -> Vec<Host> {
        let nodes = self.saved().nodes;
        nodes.iter().filter_map(Node::as_host).cloned().collect()
    }

    /// The text of the import button, `None` when it is missing.
    fn submit_label(&self, cx: &mut TestAppContext) -> Option<String> {
        self.label(cx, "ssh-import-submit")
    }
}

#[gpui_kit::test]
fn nothing_is_read_before_the_user_asks(cx: &mut TestAppContext) {
    let d = dialog(cx, Some(SHOP), (1000., 800.), |_| Target::default());
    assert_eq!(d.reads.load(Ordering::SeqCst), 0);
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-read").focused(), Some(true));
        assert!(w.try_find("ssh-import-submit").is_none());
        assert!(w.try_find("ssh-import-list").is_none());
    });
    // Enter on the focused button reads the default file.
    d.press(cx, "enter");
    d.settle(cx);
    assert_eq!(d.reads.load(Ordering::SeqCst), 1);
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-list").focused(), Some(true));
        assert!(w.try_find("ssh-import-search").is_none(), "few hosts");
    });
    d.press(cx, "escape");
    wait(cx, |cx| !d.is_open(cx));
    assert!(d.hosts().is_empty());
}

#[gpui_kit::test]
fn a_row_says_its_address_its_route_and_its_status(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    assert_eq!(
        d.row(cx, "db-1"),
        (
            "db-1, deploy@10.0.0.5:22 via bastion, 1 tunnel".into(),
            true
        )
    );
    assert_eq!(
        d.row(cx, "bastion"),
        (
            "bastion, ops@bastion.example.com:22, Needed by db-1".into(),
            true
        )
    );
    assert_eq!(
        d.row(cx, "web"),
        ("web, me@web.example.com:2222, Check (1)".into(), true)
    );
    assert_eq!(
        d.row(cx, "corp-db"),
        ("corp-db, Not imported: uses ProxyCommand".into(), false)
    );
    assert_eq!(
        d.label(cx, "ssh-import-count").as_deref(),
        Some("3 of 4 selected")
    );
    assert_eq!(d.submit_label(cx).as_deref(), Some("Import 3 hosts"));
}

#[gpui_kit::test]
fn a_needed_jump_host_is_locked_and_then_gets_the_users_choice_back(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.toggle(cx, "bastion");
    assert_eq!(d.checked(cx), ["db-1", "bastion", "web"], "locked");
    d.toggle(cx, "db-1");
    assert_eq!(d.checked(cx), ["bastion", "web"], "its own choice was on");
    d.toggle(cx, "bastion");
    assert_eq!(d.checked(cx), ["web"]);
    assert_eq!(d.submit_label(cx).as_deref(), Some("Import 1 host"));
    d.toggle(cx, "db-1");
    assert_eq!(d.checked(cx), ["db-1", "bastion", "web"]);
    d.toggle(cx, "db-1");
    assert_eq!(d.checked(cx), ["web"], "its own choice was off");
}

#[gpui_kit::test]
fn a_refused_host_cannot_be_selected_and_says_why(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.toggle(cx, "corp-db");
    assert_eq!(d.checked(cx), ["db-1", "bastion", "web"]);
    d.press(cx, "end");
    assert_eq!(d.current(cx), "corp-db", "it takes the focus");
    d.press(cx, "space");
    assert_eq!(d.checked(cx), ["db-1", "bastion", "web"]);
    let notes = d.label(cx, "ssh-import-notes").unwrap();
    assert_eq!(
        notes,
        "corp-db: Not imported: uses ProxyCommand Use ProxyJump in the file to import it. \
         ~/.ssh/config, line 16"
    );
}

#[gpui_kit::test]
fn select_all_is_mixed_then_acts_on_the_hosts_that_can_be_imported(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    let state = |cx: &mut TestAppContext| {
        d.act(cx, |w, _| {
            let all = w.find("ssh-import-all");
            (all.checked(), all.indeterminate())
        })
    };
    assert_eq!(state(cx).0, Some(true), "a refused host does not count");
    d.toggle(cx, "web");
    assert_eq!(state(cx).1, Some(true));
    d.click(cx, "ssh-import-all");
    assert_eq!(d.checked(cx), ["db-1", "bastion", "web"]);
    d.click(cx, "ssh-import-all");
    assert_eq!(d.checked(cx), Vec::<String>::new());
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-submit").disabled(), Some(true));
    });
    d.press(cx, IMPORT);
    assert!(d.hosts().is_empty() && d.is_open(cx));
}

#[gpui_kit::test]
fn the_keyboard_moves_checks_and_never_imports_on_enter(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    assert_eq!(d.current(cx), "db-1");
    d.press(cx, "up");
    assert_eq!(d.current(cx), "db-1");
    d.press(cx, "down");
    d.press(cx, "down");
    assert_eq!(d.current(cx), "web");
    d.press(cx, "space");
    assert_eq!(d.checked(cx), ["db-1", "bastion"]);
    d.press(cx, "home");
    assert_eq!(d.current(cx), "db-1");
    d.press(cx, "pagedown");
    assert_eq!(d.current(cx), "corp-db");
    d.press(cx, "pageup");
    assert_eq!(d.current(cx), "db-1");
    d.press(cx, "enter");
    assert!(d.is_open(cx));
    assert!(d.hosts().is_empty());
}

#[gpui_kit::test]
fn tab_goes_through_the_dialog_with_one_stop_for_the_list(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    let focused = |cx: &mut TestAppContext, id: &'static str| {
        let at = d.act(cx, |w, _| w.find(id).focused());
        assert_eq!(at, Some(true), "{id}");
    };
    focused(cx, "ssh-import-list");
    for id in [
        "ssh-import-notes",
        "ssh-import-collection",
        "ssh-import-cancel",
        "ssh-import-submit",
    ] {
        d.press(cx, "tab");
        focused(cx, id);
    }
    for _ in 0..4 {
        d.press(cx, "shift-tab");
    }
    focused(cx, "ssh-import-list");
    d.press(cx, "shift-tab");
    focused(cx, "ssh-import-all");
    d.press(cx, "shift-tab");
    focused(cx, "ssh-import-choose");
}

/// A file picked in a dialog that was open when the import started changes nothing.
#[gpui_kit::test]
fn a_file_picked_during_the_import_is_ignored(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    let other = d.home.path().join("other");
    fs::write(&other, "Host only\n  User me\n").unwrap();
    d.act(cx, |window, cx| {
        d.view.update(cx, |v, cx| {
            v.submit(window, cx);
            v.read(Source::File(other), window, cx);
            assert!(v.preview().is_some());
        })
    });
    wait(cx, |cx| !d.is_open(cx));
    assert_eq!(d.hosts().len(), 3);
}

fn many(n: usize) -> String {
    (0..n)
        .map(|i| format!("Host web-{i}\n  HostName 10.0.0.{i}\n  User me\n"))
        .collect::<String>()
        + "Host mail smtp\n  HostName mail.example.com\n  User postmaster\n"
}

#[gpui_kit::test]
fn the_search_filters_without_changing_the_selection(cx: &mut TestAppContext) {
    let d = preview(cx, &many(20));
    d.act(cx, |w, cx| w.input("SMTP", cx));
    d.act(cx, |w, cx| w.render_frame(cx));
    assert_eq!(d.current(cx), "mail", "found by its other alias");
    assert_eq!(d.checked(cx).len(), 21);
    d.click(cx, "ssh-import-all");
    assert_eq!(d.checked(cx).len(), 20, "only the row shown");

    d.press(cx, "enter");
    assert!(d.is_open(cx) && d.hosts().is_empty());
    assert_eq!(d.current(cx), "mail");
    d.press(cx, "escape");
    assert!(d.is_open(cx), "the first Escape clears the search");
    d.view.read_with(cx, |v, _| {
        assert_eq!(v.preview().unwrap().list.shown().len(), 21)
    });

    d.act(cx, |w, cx| w.input("zzz", cx));
    d.act(cx, |w, cx| w.render_frame(cx));
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-all").disabled(), Some(true));
    });
    d.press(cx, "escape");
    d.press(cx, "escape");
    wait(cx, |cx| !d.is_open(cx));
}

#[gpui_kit::test]
fn a_long_list_keeps_eight_rows_and_follows_the_current_one(cx: &mut TestAppContext) {
    let d = preview(cx, &many(20));
    let list = d.act(cx, |w, _| w.find("ssh-import-list").bounds());
    let row = d.act(cx, |w, _| w.find("ssh-import-row-0").bounds());
    assert!(
        (list.size.height - row.size.height * 8.).abs() <= px(3.),
        "{list:?} {row:?}"
    );
    d.act(cx, |w, cx| {
        d.view.read(cx).list_focus.clone().focus(w, cx);
    });
    d.press(cx, "end");
    let last = d.act(cx, |w, _| w.find("ssh-import-row-20"));
    assert!(last.visible());
    assert_eq!(last.selected(), Some(true));
}

#[gpui_kit::test]
fn the_import_creates_the_hosts_in_a_new_collection(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-collection").checked(), Some(true));
    });
    d.press(cx, IMPORT);
    wait(cx, |cx| !d.is_open(cx));
    let saved = d.saved();
    let collection = saved
        .nodes
        .iter()
        .find_map(|n| match n {
            Node::Collection(c) => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(collection.name, "SSH config");
    let hosts = d.hosts();
    let host = |name: &str| hosts.iter().find(|h| h.name == name).unwrap();
    assert_eq!(hosts.len(), 3);
    assert!(
        hosts
            .iter()
            .all(|h| h.parent_id.as_ref() == Some(&collection.id))
    );
    assert_eq!(
        host("db-1").jump_host_id.as_ref(),
        Some(&host("bastion").id)
    );
    assert_eq!(host("db-1").tunnels.len(), 1);
    assert!(!host("db-1").tunnels[0].start_at_connect);
    assert_eq!(host("web").port, "2222");

    let done = Applied {
        collection: Some(collection),
        hosts,
        tunnels: 1,
    };
    assert_eq!(
        done_text(&done, "Shop / Edge"),
        "3 hosts created in Shop / Edge / SSH config. 1 tunnel added. It does not start on connect."
    );
}

#[gpui_kit::test]
fn one_host_goes_straight_to_the_target(cx: &mut TestAppContext) {
    let mut project = String::new();
    let d = dialog(cx, Some(SHOP), (1000., 800.), |store| {
        project = store.create_project("Shop").unwrap().id;
        Target {
            project_id: Some(project.clone()),
            parent_id: None,
        }
    });
    d.read(cx);
    d.toggle(cx, "db-1");
    d.toggle(cx, "bastion");
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-collection").checked(), Some(false));
    });
    d.click(cx, "ssh-import-submit");
    wait(cx, |cx| !d.is_open(cx));
    let hosts = d.hosts();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].project_id, Some(project));
    assert_eq!(hosts[0].parent_id, None);
}

#[gpui_kit::test]
fn a_host_already_here_is_not_selected(cx: &mut TestAppContext) {
    let config = "Host web\n  HostName web.example.com\n  User me\n";
    let d = dialog(cx, Some(config), (1000., 800.), |store| {
        let web = input("Web", "WEB.example.com", "me");
        store.create_host(None, None, &web).unwrap();
        Target::default()
    });
    d.read(cx);
    assert_eq!(
        d.row(cx, "web"),
        ("web, me@web.example.com:22, Already here".into(), false)
    );
    assert_eq!(
        d.label(cx, "ssh-import-all-exist").as_deref(),
        Some("Every host of this file is already here.")
    );
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-submit").disabled(), Some(true));
        assert_eq!(w.find("ssh-import-all").disabled(), Some(true));
    });
    // It can still be imported on purpose, under a free name when it goes next to the other.
    d.toggle(cx, "web");
    assert_eq!(d.submit_label(cx).as_deref(), Some("Import 1 host"));
    assert!(
        d.label(cx, "ssh-import-notes")
            .unwrap()
            .contains("The name is taken. Imported as web (2).")
    );
}

#[gpui_kit::test]
fn the_key_choice_shows_when_a_default_key_exists(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.act(cx, |w, _| {
        assert!(w.try_find("ssh-import-key-file").is_none(), "no key file");
    });
    // The import only looks whether the file exists.
    fs::write(d.home.path().join(".ssh/id_ed25519"), "").unwrap();
    d.pick(cx, "config-2", SHOP.as_bytes());
    d.click(cx, "ssh-import-key-file");
    d.press(cx, IMPORT);
    wait(cx, |cx| !d.is_open(cx));
    for host in d.hosts() {
        assert_eq!(
            host.auth,
            AuthMethod::Key {
                key_path: "~/.ssh/id_ed25519".into(),
                passphrase: None
            },
            "{}",
            host.name
        );
    }
}

#[gpui_kit::test]
fn a_file_that_cannot_be_read_leaves_the_two_buttons(cx: &mut TestAppContext) {
    let d = dialog(cx, None, (1000., 800.), |_| Target::default());
    d.read(cx);
    assert_eq!(
        d.error(cx),
        "~/.ssh/config does not exist. Choose another file."
    );
    d.act(cx, |w, _| {
        assert_eq!(w.find("ssh-import-read").focused(), Some(true));
        w.find("ssh-import-choose");
    });
    d.pick(cx, "defaults", b"Host *\n  User me\n");
    assert_eq!(
        d.error(cx),
        "No host in this file. Blocks such as Host * only set defaults."
    );
    d.pick(cx, "binary", b"\xff\xfe\x00Host a\n");
    assert_eq!(d.error(cx), "The file could not be read: ~/binary");
    d.pick(cx, "large", &vec![b'#'; 2 * 1024 * 1024]);
    assert_eq!(d.error(cx), "The config is too large: a file over 1.0 MiB.");
    d.pick(cx, "includes", b"Host a\n  User me\nInclude ~/binary\n");
    assert_eq!(
        d.error(cx),
        "An included file cannot be read (~/includes, line 3)."
    );
    d.pick(cx, "good", SHOP.as_bytes());
    assert_eq!(d.label(cx, "ssh-import-error"), None);
    assert_eq!(d.checked(cx).len(), 3);
}

#[gpui_kit::test]
fn a_new_file_drops_the_previous_preview(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.pick(cx, "other", b"Host only\n  User me\n");
    assert_eq!(d.checked(cx), ["only"]);
    d.pick(cx, "bad", b"# nothing\n");
    d.act(cx, |w, _| {
        assert!(w.try_find("ssh-import-list").is_none());
        assert!(w.try_find("ssh-import-submit").is_none());
    });
}

#[gpui_kit::test]
fn what_the_import_leaves_out_is_named(cx: &mut TestAppContext) {
    let d = preview(
        cx,
        "Host a\n  User me\n  StrictHostKeyChecking no\n  \"broken\n",
    );
    assert_eq!(
        d.label(cx, "ssh-import-never-applied").as_deref(),
        Some(
            "Not applied from the file: StrictHostKeyChecking. Carapace always verifies host keys."
        )
    );
    assert_eq!(
        d.label(cx, "ssh-import-bad-lines").as_deref(),
        Some("~/.ssh/config: lines that could not be read: 4")
    );
}

#[gpui_kit::test]
fn a_refused_import_keeps_the_dialog_and_the_selection(cx: &mut TestAppContext) {
    let mut project = String::new();
    let d = dialog(cx, Some(SHOP), (1000., 800.), |store| {
        project = store.create_project("Shop").unwrap().id;
        Target {
            project_id: Some(project.clone()),
            parent_id: None,
        }
    });
    d.read(cx);
    d.toggle(cx, "web");
    d.store.delete_project(&project).unwrap();
    d.click(cx, "ssh-import-submit");
    d.settle(cx);
    assert!(d.is_open(cx));
    assert!(d.hosts().is_empty());
    assert_eq!(d.checked(cx), ["db-1", "bastion"]);
}

/// The jump host of the file is one saved already; it is edited while the preview is open, so
/// it is not that server any more and the plan is made again.
#[gpui_kit::test]
fn an_edited_jump_host_is_not_relied_on(cx: &mut TestAppContext) {
    let mut bastion = String::new();
    let d = dialog(cx, Some(SHOP), (1000., 800.), |store| {
        let saved = input("Bastion", "bastion.example.com", "ops");
        bastion = store.create_host(None, None, &saved).unwrap().id;
        Target::default()
    });
    d.read(cx);
    assert_eq!(d.checked(cx), ["db-1", "web"], "the saved one is reused");
    d.toggle(cx, "web");
    d.store
        .update_host(&bastion, &input("Bastion", "other.example.com", "ops"))
        .unwrap();
    d.click(cx, "ssh-import-submit");
    d.settle(cx);
    assert!(d.is_open(cx));
    assert_eq!(d.hosts().len(), 1, "nothing was written");
    assert_eq!(d.checked(cx), ["db-1", "bastion"], "the one of the file");
    d.click(cx, "ssh-import-submit");
    wait(cx, |cx| !d.is_open(cx));
    assert_eq!(d.hosts().len(), 3);
}

/// The smallest window keeps the buttons on screen and the statuses whole.
#[gpui_kit::test]
fn the_dialog_fits_a_small_window(cx: &mut TestAppContext) {
    let long = "a".repeat(90);
    let config = format!(
        "{}Host {long}\n  HostName {long}.example.com\n  User me\n  ForwardAgent yes\n",
        many(8)
    );
    let d = dialog(cx, Some(&config), (720., 480.), |_| Target::default());
    d.read(cx);
    d.act(cx, |w, cx| {
        d.view.read(cx).list_focus.clone().focus(w, cx);
    });
    d.press(cx, "end");
    d.act(cx, |w, _| {
        let (window, surface) = (w.viewport_size(), w.find("surface").bounds());
        assert!(surface.left() >= px(0.) && surface.right() <= window.width);
        let submit = w.find("ssh-import-submit");
        assert!(submit.visible() && submit.bounds().bottom() <= window.height);
        let status = w.find("ssh-import-status-9").bounds();
        let row = w.find("ssh-import-row-9").bounds();
        assert!(status.right() <= row.right(), "{status:?} {row:?}");
        assert!(status.size.width > px(40.), "{status:?}");
    });
}

/// A jump host locked by another host still says what differs from ssh.
#[gpui_kit::test]
fn a_needed_jump_host_shows_its_notes_too(cx: &mut TestAppContext) {
    let config = "\
Host db-1
  HostName 10.0.0.5
  User deploy
  ProxyJump ops@gw.example.com,bastion
Host bastion
  HostName bastion.example.com
  ForwardAgent yes
Host gw.example.com
  ForwardX11 yes
  RemoteForward 1 localhost:1
";
    let d = preview(cx, config);
    let status = |row: (String, bool)| row.0.rsplit(", ").next().unwrap().to_owned();
    let helpers = d.view.read_with(cx, |v, _| {
        let hosts = &v.preview().unwrap().choice.plan.hosts;
        let helpers = hosts.iter().filter(|h| h.helper);
        helpers.map(|h| h.name.clone()).collect::<Vec<_>>()
    });
    assert_eq!(helpers.len(), 2, "{helpers:?}");
    let own = status(d.row(cx, &helpers[0]));
    assert_eq!(own, "Needed by db-1 · Check (1)", "{}", helpers[0]);
    let copy = status(d.row(cx, &helpers[1]));
    assert_eq!(copy, "Needed by db-1 · Check (2)", "{}", helpers[1]);
    // Not needed any more: its own status.
    d.toggle(cx, "db-1");
    assert_eq!(status(d.row(cx, "bastion")), "Check (2)");
}

#[gpui_kit::test]
fn the_system_file_is_read_with_the_default_one_only(cx: &mut TestAppContext) {
    let d = dialog(cx, Some(SHOP), (1000., 800.), |_| Target::default());
    fs::create_dir(d.home.path().join("etc")).unwrap();
    let system = d.home.path().join("etc/ssh_config");
    fs::write(&system, "Host web\n  ProxyCommand corp\n").unwrap();
    d.read(cx);
    let refused = "web, Not imported: uses ProxyCommand";
    assert_eq!(d.row(cx, "web").0, refused);
    d.pick(cx, "alone", SHOP.as_bytes());
    assert_eq!(
        d.row(cx, "web").0,
        "web, me@web.example.com:2222, Check (1)"
    );

    fs::write(&system, b"\xff").unwrap();
    d.act(cx, |window, cx| {
        d.view
            .update(cx, |v, cx| v.read(Source::Default, window, cx))
    });
    d.settle(cx);
    assert_eq!(
        d.row(cx, "web").0,
        "web, Not imported: ~/etc/ssh_config cannot be read and may change how it connects"
    );
}

/// Another dialog may be on top when the import ends.
#[gpui_kit::test]
fn a_finished_import_closes_its_own_dialog(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.act(cx, |window, cx| {
        d.view.update(cx, |v, cx| v.submit(window, cx));
        window.open_dialog(cx, |dialog, _, _| {
            dialog.child(div().id("other-dialog").test_support().child("Other"))
        });
    });
    wait(cx, |cx| {
        d.act(cx, |w, cx| {
            w.render_frame(cx);
            w.try_find("ssh-import-list").is_none()
        })
    });
    assert_eq!(d.hosts().len(), 3);
    d.act(cx, |w, _| assert!(w.try_find("other-dialog").is_some()));
    d.view
        .read_with(cx, |v, _| assert!(!v.busy && !v.can_import()));
}

#[gpui_kit::test]
fn a_second_import_while_busy_does_nothing(cx: &mut TestAppContext) {
    let d = preview(cx, SHOP);
    d.act(cx, |window, cx| {
        window.click("ssh-import-submit", cx);
        assert!(d.view.read(cx).busy);
        window.click("ssh-import-submit", cx);
        d.view.update(cx, |v, cx| v.submit(window, cx));
    });
    wait(cx, |cx| !d.is_open(cx));
    // Nor once it is written, while the dialog goes away.
    d.act(cx, |window, cx| {
        d.view.update(cx, |v, cx| v.submit(window, cx))
    });
    cx.run_until_parked();
    assert_eq!(d.hosts().len(), 3);
}

/// A disk that never ends: only the dialog can stop it.
#[derive(Default)]
struct Endless {
    started: AtomicBool,
    stopped: AtomicBool,
}

impl Files for Endless {
    fn kind(&self, path: &Path) -> FileKind {
        match path.ends_with("endless") {
            true => FileKind::Dir,
            false => Disk.kind(path),
        }
    }

    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
        Disk.read(path, max)
    }

    fn list(&self, _: &Path, entry: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()> {
        self.started.store(true, Ordering::SeqCst);
        loop {
            std::thread::sleep(Duration::from_millis(2));
            if let Err(e) = entry("x".into()) {
                self.stopped.store(true, Ordering::SeqCst);
                return Err(e);
            }
        }
    }
}

#[gpui_kit::test]
fn closing_the_dialog_stops_the_read(cx: &mut TestAppContext) {
    let files: &'static Endless = Box::leak(Box::default());
    let config = Some("Include endless/*\nHost a\n");
    let d = dialog_on(cx, config, (1000., 800.), |_| Target::default(), files);
    d.act(cx, |w, cx| w.click("ssh-import-read", cx));
    wait(cx, |_| files.started.load(Ordering::SeqCst));
    d.act(cx, |w, cx| w.render_frame(cx));
    assert_eq!(
        d.label(cx, "ssh-import-reading").as_deref(),
        Some("Reading…")
    );
    d.press(cx, "escape");
    wait(cx, |cx| !d.is_open(cx));
    let Dialog {
        view, store, home, ..
    } = d;
    let gone = view.downgrade();
    drop(view);
    cx.update(|_| {});
    // Far from the 20 s its own limit would take.
    wait(cx, |_| files.stopped.load(Ordering::SeqCst));
    assert!(gone.upgrade().is_none());
    assert!(store.snapshot().unwrap().nodes.is_empty());
    drop(home);
}

/// Panics when the file is read, as a bug would.
struct Broken;

impl Files for Broken {
    fn kind(&self, path: &Path) -> FileKind {
        Disk.kind(path)
    }

    fn read(&self, path: &Path, max: u64) -> io::Result<Vec<u8>> {
        assert!(!path.ends_with(".ssh/config"), "a bug");
        Disk.read(path, max)
    }

    fn list(&self, dir: &Path, entry: &mut dyn FnMut(String) -> io::Result<()>) -> io::Result<()> {
        Disk.list(dir, entry)
    }
}

#[gpui_kit::test]
fn a_panic_while_reading_goes_back_to_the_source(cx: &mut TestAppContext) {
    let d = dialog_on(
        cx,
        Some(SHOP),
        (1000., 800.),
        |_| Target::default(),
        &Broken,
    );
    d.read(cx);
    assert_eq!(
        d.error(cx),
        "Reading the config stopped before it finished."
    );
    assert_eq!(d.label(cx, "ssh-import-reading"), None);
    d.pick(cx, "good", SHOP.as_bytes());
    assert_eq!(d.checked(cx).len(), 3);
}
