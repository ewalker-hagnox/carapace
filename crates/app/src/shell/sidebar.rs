//! Sidebar: host filter, the tree of the current scope (collections, hosts, requests) and the
//! links to global pages.

use carapace_core::config::Node;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::sidebar::{
    Sidebar as KitSidebar, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, WeakEntity, Window, div,
};

use super::workspace::{Route, Workspace};
use crate::i18n::t;
use crate::model::AppModel;

pub struct Sidebar {
    model: Entity<AppModel>,
    workspace: Entity<Workspace>,
    filter: Entity<InputState>,
    query: String,
    selected: Option<String>,
}

impl Sidebar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::global(cx);
        let workspace = Workspace::global(cx);
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        let filter = cx
            .new(|cx| InputState::new(window, cx).placeholder(t("sidebar.filter", "Filter hosts")));
        cx.subscribe(&filter, |this, input, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.query = input.read(cx).value().trim().to_lowercase();
                cx.notify();
            }
        })
        .detach();
        Self {
            model,
            workspace,
            filter,
            query: String::new(),
            selected: None,
        }
    }

    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Whether `node` or something under it matches the filter.
    fn matches(&self, model: &AppModel, node: &Node) -> bool {
        if self.query.is_empty() || node.name().to_lowercase().contains(&self.query) {
            return true;
        }
        matches!(node, Node::Collection(_))
            && model
                .children(node.project_id(), Some(node.id()))
                .any(|child| self.matches(model, child))
    }

    fn items(
        &self,
        model: &AppModel,
        parent: Option<&str>,
        this: &WeakEntity<Self>,
    ) -> Vec<SidebarMenuItem> {
        let project = model.scope.project_id();
        model
            .children(project, parent)
            .filter(|node| self.matches(model, node))
            .map(|node| {
                let id = node.id().to_owned();
                let label = SharedString::from(node.name().to_owned());
                match node {
                    Node::Collection(_) => SidebarMenuItem::new(label)
                        .id(SharedString::from(format!("node-{id}")))
                        .icon(IconName::Folder)
                        .default_open(true)
                        .children(self.items(model, Some(&id), this)),
                    Node::Host(_) => {
                        let menu_id = id.clone();
                        SidebarMenuItem::new(label)
                            .id(SharedString::from(format!("node-{id}")))
                            .icon(IconName::Server)
                            .active(self.selected.as_deref() == Some(id.as_str()))
                            .on_click(select(this, id))
                            .context_menu(move |menu, _, _| host_menu(menu, &menu_id))
                    }
                    Node::Request(_) => SidebarMenuItem::new(label)
                        .id(SharedString::from(format!("node-{id}")))
                        .icon(IconName::Globe)
                        .active(self.selected.as_deref() == Some(id.as_str()))
                        .on_click(select(this, id)),
                }
            })
            .collect()
    }

    fn page_link(
        &self,
        label: SharedString,
        icon: IconName,
        route: Route,
        current: &Route,
    ) -> SidebarMenuItem {
        let workspace = self.workspace.clone();
        let active = *current == route;
        SidebarMenuItem::new(label)
            .icon(icon)
            .active(active)
            .on_click(move |_, _, cx| {
                workspace.update(cx, |w, cx| w.navigate(route.clone(), cx));
            })
    }
}

/// The actions on a host row: open a terminal, open its files.
fn host_menu(menu: PopupMenu, host_id: &str) -> PopupMenu {
    let terminal = host_id.to_owned();
    let files = host_id.to_owned();
    menu.item(
        PopupMenuItem::new(t("sidebar.openTerminal", "Open terminal"))
            .icon(IconName::SquareTerminal)
            .on_click(move |_, window, cx| crate::terminal::open(terminal.clone(), window, cx)),
    )
    .item(
        PopupMenuItem::new(t("sidebar.openFiles", "Open files"))
            .icon(IconName::FolderOpen)
            .on_click(move |_, window, cx| crate::files::open(files.clone(), window, cx)),
    )
}

fn select(
    this: &WeakEntity<Sidebar>,
    id: String,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static {
    let this = this.clone();
    move |_, _, cx| {
        let _ = this.update(cx, |sidebar, cx| {
            sidebar.selected = Some(id.clone());
            cx.notify();
        });
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let items = self.items(self.model.read(cx), None, &this);
        let empty = items.is_empty();
        let workspace = self.workspace.read(cx);
        let route = if workspace.active.is_some() {
            None
        } else {
            Some(workspace.route.clone())
        };
        let current = route.unwrap_or(Route::Home);
        let footer = SidebarMenu::new().children([
            self.page_link(
                t("sidebar.globalVariables", "Global variables"),
                IconName::Variable,
                Route::GlobalVariables,
                &current,
            ),
            self.page_link(
                t("sidebar.keys", "SSH keys"),
                IconName::KeyRound,
                Route::Keys,
                &current,
            ),
            self.page_link(
                t("sidebar.settings", "Settings"),
                IconName::Settings,
                Route::Settings,
                &current,
            ),
        ]);
        KitSidebar::new("sidebar")
            .w_full()
            .header(
                SidebarHeader::new().child(
                    div().w_full().child(
                        Input::new(&self.filter)
                            .small()
                            .cleanable(true)
                            .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
                    ),
                ),
            )
            .child(
                SidebarGroup::new(t("sidebar.hosts", "Hosts")).child(if empty {
                    SidebarMenu::new().child(
                        SidebarMenuItem::new(if self.query.is_empty() {
                            t("sidebar.emptyTree", "Nothing here yet")
                        } else {
                            t("sidebar.noMatch", "No host matches")
                        })
                        .disable(true),
                    )
                } else {
                    SidebarMenu::new().children(items)
                }),
            )
            .child(SidebarGroup::new(t("sidebar.app", "App")).child(footer))
    }
}
