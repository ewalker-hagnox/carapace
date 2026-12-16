//! Home and project dashboards. For now: a welcome page with the scope's counts.

use carapace_core::config::Node;
use gpui_kit::assets::IconName;
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
};

use super::workspace::Route;
use crate::i18n::{t, tf};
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

impl Render for HomePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        if let Some(error) = &model.load_error {
            return EmptyState::new(t("home.loadFailed", "The configuration could not be read"))
                .icon(IconName::TriangleAlert)
                .description(error.message.clone())
                .size_full();
        }
        let project = model.scope.project_id();
        let hosts = model
            .config
            .iter()
            .flat_map(|c| c.nodes.iter())
            .filter(|n| matches!(n, Node::Host(_)) && n.project_id() == project)
            .count();
        if hosts == 0 {
            return EmptyState::new(t("home.empty", "No hosts yet"))
                .icon(IconName::Server)
                .description(t(
                    "home.emptyHint",
                    "Add a host from the sidebar to connect to it over SSH.",
                ))
                .size_full();
        }
        EmptyState::new(tf(
            "home.hostCount",
            "{count} hosts",
            &[("count", &hosts.to_string())],
        ))
        .icon(IconName::LayoutDashboard)
        .description(t(
            "home.pickHost",
            "Pick a host in the sidebar to open a terminal or its files.",
        ))
        .size_full()
    }
}

/// Pages that are not built yet.
pub fn placeholder(route: &Route) -> impl IntoElement {
    let title = match route {
        Route::GlobalVariables => t("sidebar.globalVariables", "Global variables"),
        Route::Keys => t("sidebar.keys", "SSH keys"),
        Route::Settings => t("sidebar.settings", "Settings"),
        Route::Home | Route::Project(_) => t("shell.home", "Home"),
    };
    div().size_full().child(
        EmptyState::new(title)
            .icon(IconName::Construction)
            .size_full(),
    )
}
