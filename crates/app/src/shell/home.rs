//! Home and project dashboards. For now: the scope's collections and hosts with their edit
//! actions, or a welcome when it is empty.

use carapace_core::config::Node;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div,
};

use super::workspace::Route;
use crate::i18n::{t, tf};
use crate::manage::{self, NodeList};
use crate::model::AppModel;
use crate::ui::EmptyState;

pub struct HomePage {
    model: Entity<AppModel>,
}

impl HomePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let model = AppModel::global(cx);
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self { model }
    }
}

fn add_buttons(project: Option<String>) -> impl IntoElement {
    let collection = project.clone();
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
        let nodes = model
            .config
            .iter()
            .flat_map(|c| c.nodes.iter())
            .filter(|n| !matches!(n, Node::Request(_)) && n.project_id() == project.as_deref())
            .count();
        if nodes == 0 {
            return EmptyState::new(t("home.empty", "No hosts yet"))
                .icon(IconName::Server)
                .description(t(
                    "home.emptyHint",
                    "Add a host from the sidebar to connect to it over SSH.",
                ))
                .size_full()
                .child(add_buttons(project))
                .into_any_element();
        }
        let hosts = model
            .config
            .iter()
            .flat_map(|c| c.nodes.iter())
            .filter(|n| matches!(n, Node::Host(_)) && n.project_id() == project.as_deref())
            .count();
        let muted = cx.theme().muted_foreground;
        div()
            .id("home-page")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .p_6()
                    .gap_4()
                    .max_w(gpui_kit::rems(48.))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_lg().font_semibold().child(tf(
                                        "home.hostCount",
                                        "{count} hosts",
                                        &[("count", &hosts.to_string())],
                                    )))
                                    .child(div().text_sm().text_color(muted).child(t(
                                        "home.pickHost",
                                        "Pick a host in the sidebar to open a terminal or its files.",
                                    ))),
                            )
                            .child(add_buttons(project.clone())),
                    )
                    .child(NodeList::new(project)),
            )
            .into_any_element()
    }
}

/// Pages that are not built yet.
pub fn placeholder(route: &Route) -> impl IntoElement {
    let title = match route {
        Route::Keys => t("sidebar.keys", "SSH keys"),
        Route::GlobalVariables => t("sidebar.globalVariables", "Global variables"),
        Route::Settings => t("sidebar.settings", "Settings"),
        Route::EditedFiles => t("shell.pages.editedFiles", "Edited files"),
        Route::Home | Route::Project(_) => t("shell.home", "Home"),
    };
    div().size_full().child(
        EmptyState::new(title)
            .icon(IconName::Construction)
            .size_full(),
    )
}
