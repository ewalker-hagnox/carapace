//! Home and project dashboards: the scope's hosts as cards grouped by collection, with search,
//! a connected-only filter, and the actions to connect, open a terminal or browse files.

use carapace_core::config::model::AuthMethod;
use carapace_core::config::{Host, Node};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::connect::{self, Connections};
use crate::i18n::{t, tf};
use crate::manage;
use crate::model::AppModel;
use crate::ui::{DotStatus, EmptyState, HostCard};

pub struct HomePage {
    model: Entity<AppModel>,
    search: Entity<InputState>,
    query: String,
    connected_only: bool,
}

impl HomePage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::global(cx);
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        if let Some(connections) = Connections::global(cx) {
            cx.observe(&connections, |_, _, cx| cx.notify()).detach();
        }
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("dashboard.toolbar.search", "Search hosts"))
        });
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.query = input.read(cx).value().trim().to_lowercase();
                cx.notify();
            }
        })
        .detach();
        Self {
            model,
            search,
            query: String::new(),
            connected_only: false,
        }
    }
}

/// The hosts directly under one collection (or the scope's root), labelled with its path.
struct Group {
    label: SharedString,
    hosts: Vec<Host>,
}

/// Groups in tree order; a nested collection's label is its path ("Lab / Edge").
fn groups(model: &AppModel, project: Option<&str>, root: SharedString) -> Vec<Group> {
    fn walk(
        model: &AppModel,
        project: Option<&str>,
        parent: Option<&str>,
        label: SharedString,
        out: &mut Vec<Group>,
    ) {
        let hosts = model
            .children(project, parent)
            .filter_map(Node::as_host)
            .cloned()
            .collect();
        out.push(Group {
            label: label.clone(),
            hosts,
        });
        let collections: Vec<(String, String)> = model
            .children(project, parent)
            .filter(|n| matches!(n, Node::Collection(_)))
            .map(|n| (n.id().to_owned(), n.name().to_owned()))
            .collect();
        for (id, name) in collections {
            let child = match parent {
                None => SharedString::from(name),
                Some(_) => SharedString::from(format!("{label} / {name}")),
            };
            walk(model, project, Some(&id), child, out);
        }
    }
    let mut out = Vec::new();
    walk(model, project, None, root, &mut out);
    out
}

fn address(host: &Host) -> String {
    let user = if host.username.is_empty() {
        String::new()
    } else {
        format!("{}@", host.username)
    };
    let port = if host.port.is_empty() || host.port == "22" {
        String::new()
    } else {
        format!(":{}", host.port)
    };
    format!("{user}{}{port}", host.hostname)
}

fn auth_label(auth: &AuthMethod) -> SharedString {
    match auth {
        AuthMethod::Password { .. } => t("common.auth.password", "Password"),
        AuthMethod::Key { .. } => t("common.auth.key", "Private key file"),
        AuthMethod::Agent => t("common.auth.agent", "SSH agent"),
    }
}

fn card(host: &Host, cx: &App) -> AnyElement {
    let status = connect::connection_status(&host.id, cx);
    let connected = status.dot == DotStatus::Connected;
    let node = Node::Host(host.clone());
    let card = HostCard::new(
        SharedString::from(format!("card-{}", host.id)),
        host.name.clone(),
        address(host),
    )
    .w(px(300.))
    .status(status.dot, status.word.clone())
    .details(auth_label(&host.auth))
    .menu(
        tf(
            "dashboard.card.actionsFor",
            "Actions for {name}",
            &[("name", &host.name)],
        ),
        move |menu, window, cx| manage::node_menu(menu, &node, window, cx),
    );
    let id = host.id.clone();
    if connected {
        let files = id.clone();
        card.child(
            Button::new(SharedString::from(format!("card-terminal-{id}")))
                .small()
                .icon(IconName::SquareTerminal)
                .label(t("dashboard.card.terminal", "Terminal"))
                .on_click(move |_, window, cx| {
                    if !crate::terminal::focus_existing(&id, window, cx) {
                        crate::terminal::open(id.clone(), window, cx);
                    }
                }),
        )
        .child(
            Button::new(SharedString::from(format!("card-files-{files}")))
                .small()
                .icon(IconName::FolderOpen)
                .label(t("dashboard.card.files", "Files"))
                .on_click(move |_, window, cx| crate::files::open(files.clone(), window, cx)),
        )
        .into_any_element()
    } else {
        card.child(
            Button::new(SharedString::from(format!("card-connect-{id}")))
                .small()
                .icon(IconName::Plug)
                .loading(status.busy)
                .label(t("dashboard.card.connect", "Connect"))
                .on_click(move |_, window, cx| {
                    let environment = AppModel::global(cx).read(cx).active_environment(&id);
                    connect::connect(id.clone(), environment, window, cx).detach();
                }),
        )
        .into_any_element()
    }
}

/// Home also offers a new request; a project's page has it on its Requests tab.
fn add_buttons(project: Option<String>) -> impl IntoElement {
    let (home, collection) = (project.is_none(), project.clone());
    h_flex()
        .gap_2()
        .child(
            Button::new("home-new-host")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label(t("projectTree.actions.newHost", "New host"))
                .on_click(move |_, window, cx| manage::new_host(project.clone(), None, window, cx)),
        )
        .when(home, |row| {
            row.child(
                Button::new("home-new-request")
                    .small()
                    .icon(IconName::Globe)
                    .label(t("requests.new", "New request"))
                    .on_click(|_, window, cx| crate::http::new_request(None, None, window, cx)),
            )
        })
        .child(
            Button::new("home-new-collection")
                .small()
                .icon(IconName::FolderPlus)
                .label(t("projectTree.actions.newCollection", "New collection"))
                .on_click(move |_, window, cx| {
                    manage::new_collection(collection.clone(), None, window, cx)
                }),
        )
}

impl HomePage {
    fn matches(&self, host: &Host, cx: &App) -> bool {
        if self.connected_only
            && connect::connection_status(&host.id, cx).dot != DotStatus::Connected
        {
            return false;
        }
        self.query.is_empty()
            || host.name.to_lowercase().contains(&self.query)
            || host.hostname.to_lowercase().contains(&self.query)
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        h_flex()
            .gap_3()
            .items_center()
            .child(
                div().w(px(280.)).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                ButtonGroup::new("home-show")
                    .small()
                    .outline()
                    .child(
                        Button::new("home-show-all")
                            .label(t("dashboard.toolbar.all", "All"))
                            .selected(!self.connected_only),
                    )
                    .child(
                        Button::new("home-show-connected")
                            .label(t("dashboard.toolbar.connected", "Connected"))
                            .selected(self.connected_only),
                    )
                    .on_click(move |selected, _, cx| {
                        let only = selected.contains(&1);
                        let _ = this.update(cx, |page, cx| {
                            page.connected_only = only;
                            cx.notify();
                        });
                    }),
            )
    }
}

impl Render for HomePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        if let Some(error) = &model.load_error {
            return EmptyState::new(t("home.loadFailed", "The configuration could not be read"))
                .icon(IconName::TriangleAlert)
                .description(error.message.clone())
                .size_full()
                .into_any_element();
        }
        let project = model.scope.project_id().map(str::to_owned);
        let scope_name: SharedString = match project.as_deref().and_then(|id| model.project(id)) {
            Some(p) => p.name.clone().into(),
            None => t("shell.home", "Home"),
        };
        let hosts: Vec<Host> = model
            .config
            .iter()
            .flat_map(|c| c.nodes.iter())
            .filter(|n| n.project_id() == project.as_deref())
            .filter_map(Node::as_host)
            .cloned()
            .collect();
        let collection_count = model
            .config
            .iter()
            .flat_map(|c| c.nodes.iter())
            .filter(|n| n.project_id() == project.as_deref())
            .filter(|n| matches!(n, Node::Collection(_)))
            .count();
        // Projects list their requests in their own tab; Home shows them under its hosts.
        let home_requests = project.is_none()
            && model
                .config
                .iter()
                .flat_map(|c| c.nodes.iter())
                .any(|n| matches!(n, Node::Request(_)) && n.project_id().is_none());
        if hosts.is_empty() && collection_count == 0 && !home_requests {
            let (title, hint) = match project {
                None => (
                    t("welcome.empty.title", "Nothing here yet"),
                    t(
                        "dashboard.emptyHint",
                        "Add a host to connect to it over SSH, or a request to call an HTTP API.",
                    ),
                ),
                Some(_) => (
                    t("dashboard.stats.noHosts", "No hosts yet"),
                    t(
                        "dashboard.emptyHostsHint",
                        "Add a host to connect to it over SSH.",
                    ),
                ),
            };
            return EmptyState::new(title)
                .icon(IconName::Server)
                .description(hint)
                .size_full()
                .child(add_buttons(project))
                .into_any_element();
        }
        let groups = groups(model, project.as_deref(), scope_name.clone());
        let connected = hosts
            .iter()
            .filter(|h| connect::connection_status(&h.id, cx).dot == DotStatus::Connected)
            .count();
        let mut stats = vec![
            tf(
                "dashboard.stats.hosts",
                "{count, plural, one {# host} other {# hosts}}",
                &[("count", &hosts.len().to_string())],
            ),
            tf(
                "dashboard.stats.connected",
                "{count} connected",
                &[("count", &connected.to_string())],
            ),
        ];
        if collection_count > 0 {
            stats.push(tf(
                "dashboard.stats.collections",
                "{count, plural, one {# collection} other {# collections}}",
                &[("count", &collection_count.to_string())],
            ));
        }
        let summary = SharedString::from(
            stats
                .iter()
                .map(|s| s.as_ref())
                .collect::<Vec<&str>>()
                .join(" · "),
        );
        let muted = cx.theme().muted_foreground;
        let mut sections = Vec::new();
        for (i, group) in groups.iter().enumerate() {
            let cards: Vec<AnyElement> = group
                .hosts
                .iter()
                .filter(|h| self.matches(h, cx))
                .map(|h| card(h, cx))
                .collect();
            if cards.is_empty() {
                continue;
            }
            sections.push(
                v_flex()
                    .id(("home-group", i))
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .font_semibold()
                            .text_color(muted)
                            .child(Icon::new(IconName::Folder).small())
                            .child(group.label.clone()),
                    )
                    .child(h_flex().flex_wrap().gap_3().children(cards))
                    .into_any_element(),
            );
        }
        if home_requests && self.query.is_empty() && !self.connected_only {
            sections.push(
                v_flex()
                    .id("home-requests")
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .font_semibold()
                            .text_color(muted)
                            .child(Icon::new(IconName::Globe).small())
                            .child(t("requests.dashboard.tab", "Requests")),
                    )
                    .child(crate::http::RequestList::new(None))
                    .into_any_element(),
            );
        }
        let body = if sections.is_empty() {
            EmptyState::new(t("sidebar.noMatch", "Nothing matches"))
                .icon(IconName::Search)
                .into_any_element()
        } else {
            v_flex().gap_6().children(sections).into_any_element()
        };
        let toolbar = self.toolbar(cx);
        div()
            .id("home-page")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .p_6()
                    .gap_5()
                    .child(match project {
                        // The project page shows the name and the add actions above its tabs.
                        Some(_) => div()
                            .text_sm()
                            .text_color(muted)
                            .child(summary)
                            .into_any_element(),
                        None => h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(div().text_xl().font_semibold().child(scope_name))
                                    .child(div().text_sm().text_color(muted).child(summary)),
                            )
                            .child(add_buttons(project))
                            .into_any_element(),
                    })
                    .child(toolbar)
                    .child(body),
            )
            .into_any_element()
    }
}
