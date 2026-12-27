//! Files tabs: the local and remote panes of a host, with the transfer queue. One tab per host
//! (key `files:{hostId}`), on the connection of the environment that is active when it connects. The
//! remote listing stays when that connection ends, under a bar to open it again.

mod dialogs;
mod link;
pub mod listing;
mod pane;
pub mod path;
mod selection;
mod source;
pub mod transfers;

use carapace_core::error::CommandError;
use carapace_core::ssh::{ConnectionInfo, SshError, connection_id};
use carapace_core::transfer::Direction;
use gpui_kit::assets::IconName;
use gpui_kit::base::{h_resizable, resizable_panel};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, Window, div,
};

use crate::connect::{ConnState, Connections, prompts};
use crate::i18n::{t, tf};
use crate::model::AppModel;
use crate::shell::workspace::{TabInfo, TabItem, Workspace};
use crate::ui::{ConnectionBar, DotStatus, EmptyState};
use link::{Cause, Change, Failure, Link, Seen};
pub use pane::{FilePane, PaneEvent, PaneTransfer};
use path::Side;
use source::Source;
use transfers::TransferQueue;
use transfers::panel::{Reveal, TransferPanel};

pub fn init(cx: &mut App) {
    pane::init(cx);
}

/// Opens (or focuses) the files tab of `host_id`, connecting when it is created.
pub fn open(host_id: String, window: &mut Window, cx: &mut App) {
    let workspace = Workspace::global(cx);
    let key = format!("files:{host_id}");
    let mut created = None;
    workspace.update(cx, |w, cx| {
        w.open(
            key,
            |cx| {
                let tab = cx.new(|cx| FilesTab::new(host_id, cx));
                created = Some(tab.clone());
                tab
            },
            cx,
        )
    });
    if let Some(tab) = created {
        tab.update(cx, |tab, cx| tab.connect(window, cx));
    }
}

enum Remote {
    Connecting,
    /// Connected once: the listing stays when the connection ends.
    Open(Entity<FilePane>, Link),
    Failed,
    Disconnected,
}

pub struct FilesTab {
    host_id: String,
    connection: Option<ConnectionInfo>,
    remote: Remote,
    /// The last remote directory, where a reconnected pane starts.
    remote_path: Option<String>,
    local: Entity<FilePane>,
    transfers: Entity<TransferPanel>,
    connect_task: Task<()>,
    /// The environment of the last connect, which the listing belongs to.
    environment: Option<String>,
    /// This tab is connecting again.
    reconnecting: bool,
    /// The button to connect, reconnect or cancel, whichever shows.
    action_focus: FocusHandle,
}

impl FilesTab {
    fn new(host_id: String, cx: &mut Context<Self>) -> Self {
        // Panes follow the queue to refresh after transfers: it must exist first.
        TransferQueue::global(cx);
        let local =
            cx.new(|cx| FilePane::new(Source::Local, t("files.panel.local", "Local"), None, cx));
        cx.subscribe(&local, Self::on_pane).detach();
        if let Some(connections) = Connections::global(cx) {
            cx.observe(&connections, |this, _, cx| this.follow_connection(cx))
                .detach();
        }
        if let Some(model) = AppModel::try_global(cx) {
            cx.observe(&model, |this, _, cx| this.check_environment(cx))
                .detach();
        }
        let transfers = cx.new(TransferPanel::new);
        cx.subscribe(&transfers, |this, _, reveal: &Reveal, cx| {
            this.reveal(reveal, cx)
        })
        .detach();
        Self {
            host_id,
            connection: None,
            remote: Remote::Disconnected,
            remote_path: None,
            local,
            transfers,
            connect_task: Task::ready(()),
            environment: None,
            reconnecting: false,
            action_focus: cx.focus_handle(),
        }
    }

    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.remote, Remote::Connecting) {
            return;
        }
        self.remote = Remote::Connecting;
        cx.notify();
        let env = AppModel::global(cx)
            .read(cx)
            .active_environment(&self.host_id);
        self.environment = env.clone();
        let connect = crate::connect::connect(self.host_id.clone(), env, window, cx);
        self.connect_task = cx.spawn(async move |this, cx| {
            let result = connect.await;
            let _ = this.update(cx, |tab, cx| tab.connected(result, cx));
        });
    }

    fn connected(&mut self, result: Result<ConnectionInfo, CommandError>, cx: &mut Context<Self>) {
        match result {
            Ok(info) => {
                let source = Source::Remote {
                    connection_id: info.connection_id.clone(),
                };
                let start = self.remote_path.clone();
                let pane = cx.new(|cx| {
                    let mut pane =
                        FilePane::new(source, t("files.panel.remote", "Remote"), start, cx);
                    pane.set_host(info.host_id.clone(), info.environment_id.clone());
                    pane
                });
                cx.subscribe(&pane, Self::on_pane).detach();
                self.connection = Some(info);
                self.remote = Remote::Open(pane, Link::up(&self.seen(cx)));
            }
            Err(_) => self.remote = Remote::Failed,
        }
        self.sync(cx);
        self.follow_connection(cx);
    }

    /// Opens the connection of the listing again, under its own environment: the active one may
    /// be another server.
    pub fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.check_environment(cx);
        if self.reconnecting || self.down().is_none() {
            return;
        }
        self.reconnecting = true;
        let (host, env) = (self.host_id.clone(), self.environment.clone());
        let connect = crate::connect::connect(host, env, window, cx);
        self.connect_task = cx.spawn(async move |this, cx| {
            let result = connect.await;
            let _ = this.update(cx, |tab, cx| tab.reconnected(result, cx));
        });
        self.changed(Change::Down, cx);
    }

    fn reconnected(
        &mut self,
        result: Result<ConnectionInfo, CommandError>,
        cx: &mut Context<Self>,
    ) {
        self.reconnecting = false;
        let seen = self.seen(cx);
        let Remote::Open(_, link) = &mut self.remote else {
            return;
        };
        let change = match result {
            Ok(_) if link.down().is_none() => Change::Same,
            Ok(_) => {
                *link = Link::up(&seen);
                Change::Back
            }
            Err(e) => {
                if e.code != SshError::Cancelled.code() {
                    link.failed(prompts::error_text(&e), &seen);
                }
                Change::Down
            }
        };
        self.changed(change, cx);
        self.follow_connection(cx);
    }

    /// The tab's own connection, as the registry has it.
    fn seen(&self, cx: &App) -> Seen {
        let environment = self.environment.as_deref();
        let id = connection_id(&self.host_id, environment);
        let Some(connections) = Connections::global(cx) else {
            return Seen::default();
        };
        let Some(entry) = connections.read(cx).registry.get(&id) else {
            return Seen::default();
        };
        Seen {
            connected: entry.state == ConnState::Connected,
            failed: entry.state == ConnState::Failed,
            end: entry.end,
            jump: crate::connect::last_end(&self.host_id, environment, cx).jump,
            starts: entry.starts,
            ends: entry.ends,
        }
    }

    fn follow_connection(&mut self, cx: &mut Context<Self>) {
        let seen = self.seen(cx);
        let own = self.reconnecting;
        match &mut self.remote {
            Remote::Open(_, link) => {
                let change = link.follow(&seen, own);
                self.changed(change, cx);
            }
            Remote::Connecting => cx.notify(),
            Remote::Failed | Remote::Disconnected => {}
        }
    }

    fn changed(&mut self, change: Change, cx: &mut Context<Self>) {
        let Remote::Open(pane, _) = &self.remote else {
            return;
        };
        let pane = pane.clone();
        match change {
            Change::Same => return,
            Change::Down => {
                let reconnect = self.busy_word(cx).is_none();
                let reconnect = reconnect.then(|| self.action_focus.clone());
                pane.update(cx, |p, cx| p.set_offline(reconnect, cx));
            }
            Change::Back => pane.update(cx, |p, cx| p.set_online(cx)),
        }
        self.sync(cx);
        self.check_environment(cx);
    }

    fn down(&self) -> Option<&link::Down> {
        match &self.remote {
            Remote::Open(_, link) => link.down(),
            _ => None,
        }
    }

    /// Without its environment the listing's connection cannot be opened again.
    fn check_environment(&mut self, cx: &mut Context<Self>) {
        if self.down().is_some() && self.environment_deleted(cx) {
            self.reconnecting = false;
            self.connect_task = Task::ready(());
            self.remote = Remote::Disconnected;
            self.sync(cx);
        }
    }

    fn environment_deleted(&self, cx: &App) -> bool {
        let (Some(env), Some(model)) = (&self.environment, AppModel::try_global(cx)) else {
            return false;
        };
        let model = model.read(cx);
        let Some(host) = model.host(&self.host_id) else {
            return false;
        };
        let project = host.project_id.as_deref().and_then(|p| model.project(p));
        project.is_none_or(|p| p.environment(env).is_none())
    }

    /// The word of the attempt under way on the tab's connection, whoever started it.
    fn busy_word(&self, cx: &App) -> Option<SharedString> {
        let status = Connections::global(cx).map(|c| {
            let environment = self.environment.as_deref();
            c.read(cx).registry.status(&self.host_id, environment)
        });
        match status {
            Some(status) if status.busy => Some(status.word),
            _ => self
                .reconnecting
                .then(|| t("common.connection.connecting", "Connecting")),
        }
    }

    /// Tells the panes where the other one is, and the transfer panel which connection is up.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let remote = match &self.remote {
            Remote::Open(pane, _) => Some(pane.clone()),
            _ => None,
        };
        let connected = remote.is_some() && self.down().is_none();
        let remote_dir = remote
            .as_ref()
            .filter(|_| connected)
            .and_then(|p| p.read(cx).path().map(str::to_owned));
        let local_dir = self
            .local
            .read(cx)
            .path()
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        self.local
            .update(cx, |p, cx| p.set_transfer_target(remote_dir, cx));
        if let Some(remote) = &remote {
            remote.update(cx, |p, cx| p.set_transfer_target(local_dir, cx));
        }
        let id = self.connection.as_ref().map(|c| c.connection_id.clone());
        self.transfers
            .update(cx, |p, cx| p.set_connection(id, connected, cx));
        cx.notify();
    }

    fn on_pane(&mut self, pane: Entity<FilePane>, event: &PaneEvent, cx: &mut Context<Self>) {
        let side = pane.read(cx).side();
        match event {
            PaneEvent::PathChanged(path) => {
                if side == Side::Remote {
                    self.remote_path = Some(path.clone());
                }
                self.sync(cx);
            }
            PaneEvent::Send(request) => {
                let direction = match side {
                    Side::Local => Direction::Upload,
                    Side::Remote => Direction::Download,
                };
                self.enqueue(direction, request, cx);
            }
            PaneEvent::Receive(request) => {
                let direction = match side {
                    Side::Local => Direction::Download,
                    Side::Remote => Direction::Upload,
                };
                self.enqueue(direction, request, cx);
            }
            PaneEvent::NotConnected => {
                let seen = self.seen(cx);
                if let Remote::Open(shown, link) = &mut self.remote
                    && *shown == pane
                {
                    link.lost(&seen);
                    self.follow_connection(cx);
                }
            }
        }
    }

    fn enqueue(&mut self, direction: Direction, request: &PaneTransfer, cx: &mut Context<Self>) {
        let (Some(info), Remote::Open(_, link)) = (&self.connection, &self.remote) else {
            return;
        };
        // A drag or a menu may have started before the connection ended.
        if link.down().is_some() {
            return;
        }
        let id = info.connection_id.clone();
        let request = request.clone();
        TransferQueue::global(cx).update(cx, |q, cx| {
            q.enqueue(id, direction, request.sources, request.target_dir, cx)
        });
    }

    fn reveal(&mut self, reveal: &Reveal, cx: &mut Context<Self>) {
        let pane = match (reveal.side, &self.remote) {
            (Side::Local, _) => self.local.clone(),
            (Side::Remote, Remote::Open(pane, _)) => pane.clone(),
            _ => return,
        };
        let (dir, path) = (reveal.dir.clone(), reveal.path.clone());
        pane.update(cx, |p, cx| p.show(dir, path, cx));
    }

    fn render_remote(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let title = t("files.panel.notConnected", "Not connected");
        let connect = |loading: bool| {
            Button::new("pane-connect")
                .primary()
                .small()
                .icon(IconName::Plug)
                .label(t("files.panel.connect", "Connect"))
                .loading(loading)
                .track_focus(&self.action_focus)
                .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)))
        };
        let state = match &self.remote {
            Remote::Open(pane, link) => {
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children(link.down().map(|down| self.connection_bar(down, cx)))
                    .child(div().flex_1().min_h_0().child(pane.clone()))
                    .into_any_element();
            }
            Remote::Connecting => {
                let environment = self.environment.as_deref();
                let state = EmptyState::new(title).icon(IconName::Unplug).announced();
                match crate::connect::progress(&self.host_id, environment, cx) {
                    Some(hop) => state.description(hop),
                    None => state,
                }
                .child(connect(true))
                .child(crate::connect::cancel_button(&self.host_id, environment))
            }
            // The connect flow already notified the failure.
            Remote::Failed | Remote::Disconnected => EmptyState::new(title)
                .icon(IconName::Unplug)
                .description(t(
                    "files.panel.connectHint",
                    "Connect to browse the files on this host.",
                ))
                .child(connect(false)),
        };
        state.size_full().into_any_element()
    }

    fn bar_text(&self, down: &link::Down, cx: &App) -> SharedString {
        if let Some(word) = self.busy_word(cx) {
            return word;
        }
        match &down.failure {
            Some(Failure {
                reason: Some(reason),
            }) => {
                return tf(
                    "files.banner.failedWhy",
                    "Could not reconnect. {reason}",
                    &[("reason", reason)],
                );
            }
            Some(_) => return t("files.banner.failed", "Could not reconnect."),
            None => {}
        }
        let what = match &down.cause {
            Cause::Lost => t("terminal.panel.lost", "Connection lost."),
            Cause::Jump(jump) => crate::connect::jump_ended_text(jump),
            Cause::User => t("files.banner.ended", "Disconnected."),
        };
        let stale = t("files.banner.stale", "This list may be out of date.");
        format!("{what} {stale}").into()
    }

    fn connection_bar(&self, down: &link::Down, cx: &mut Context<Self>) -> ConnectionBar {
        let bar = ConnectionBar::new("files-connection-bar", self.bar_text(down, cx));
        if self.busy_word(cx).is_some() {
            return bar.busy().child(
                crate::connect::cancel_button(&self.host_id, self.environment.as_deref())
                    .track_focus(&self.action_focus),
            );
        }
        let failed = down.failure.is_some();
        bar.icon(if failed {
            IconName::TriangleAlert
        } else {
            IconName::Unplug
        })
        .warning(failed || down.cause != Cause::User)
        .child(
            Button::new("files-reconnect")
                .small()
                .outline()
                .label(t("editor.panel.reconnect", "Reconnect"))
                .track_focus(&self.action_focus)
                .on_click(cx.listener(|this, _, window, cx| this.reconnect(window, cx))),
        )
    }
}

impl TabItem for FilesTab {
    fn tab_info(&self, cx: &App) -> TabInfo {
        let status = match &self.remote {
            Remote::Connecting => DotStatus::Connecting,
            Remote::Open(_, link) => match link.down() {
                None => DotStatus::Connected,
                Some(_) if self.busy_word(cx).is_some() => DotStatus::Connecting,
                Some(down) if down.cause == Cause::User && down.failure.is_none() => {
                    DotStatus::Idle
                }
                Some(_) => DotStatus::Lost,
            },
            Remote::Failed | Remote::Disconnected => {
                crate::connect::connection_status(&self.host_id, cx).dot
            }
        };
        TabInfo {
            title: t("workspace.tab.files", "Files"),
            status: status.into(),
            host_id: Some(self.host_id.clone()),
        }
    }
}

impl Render for FilesTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Remote::Open(pane, link) = &self.remote
            && link.down().is_none()
            && self.action_focus.is_focused(window)
        {
            // The button that had the focus is gone.
            let list = pane.focus_handle(cx);
            window.focus(&list, cx);
        }
        let remote = self.render_remote(cx);
        let border = cx.theme().border;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable(SharedString::from(format!("files-split-{}", self.host_id)))
                        .child(
                            resizable_panel().child(
                                div()
                                    .size_full()
                                    .border_r_1()
                                    .border_color(border)
                                    .child(self.local.clone()),
                            ),
                        )
                        .child(resizable_panel().child(remote)),
                ),
            )
            .child(self.transfers.clone())
    }
}

#[cfg(test)]
mod tests;
