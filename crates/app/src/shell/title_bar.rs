//! Title bar: app icon and name, the scope selector (Home or a project), the project's
//! environment and the Settings button.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, StyledExt as _, TitleBar,
};
use std::sync::{Arc, LazyLock};

use gpui_kit::{
    AnyElement, Context, Entity, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, img, px,
};

use super::workspace::{Route, Workspace};
use crate::i18n::t;
use crate::manage::environments;
use crate::model::{AppModel, Scope};

static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../icons/64x64.png").to_vec(),
    ))
});

pub struct AppTitleBar {
    model: Entity<AppModel>,
    workspace: Entity<Workspace>,
}

impl AppTitleBar {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::global(cx);
        let workspace = Workspace::global(cx);
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self { model, workspace }
    }

    fn scope_label(&self, cx: &Context<Self>) -> SharedString {
        let model = self.model.read(cx);
        match &model.scope {
            Scope::Home => t("shell.home", "Home"),
            Scope::Project(id) => model
                .project(id)
                .map(|p| SharedString::from(p.name.clone()))
                .unwrap_or_else(|| t("shell.home", "Home")),
        }
    }
}

/// The current project's environment picker: none, its environments, new, manage.
fn environment_select(model: &AppModel) -> Option<AnyElement> {
    let Scope::Project(project_id) = &model.scope else {
        return None;
    };
    let project = model.project(project_id)?;
    let active = project.active_environment_id.clone();
    let label = active
        .as_deref()
        .and_then(|id| project.environments.iter().find(|e| e.id == id))
        .map(|e| SharedString::from(e.name.clone()))
        .unwrap_or_else(|| t("environments.none", "No environment"));
    let environments: Vec<(String, String)> = project
        .environments
        .iter()
        .map(|e| (e.id.clone(), e.name.clone()))
        .collect();
    let project_id = project_id.clone();
    Some(
        Button::new("environment-select")
            .ghost()
            .small()
            .label(label)
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                let none = project_id.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(t("environments.none", "No environment"))
                        .checked(active.is_none())
                        .on_click(move |_, _, cx| environments::set_active(none.clone(), None, cx)),
                );
                if !environments.is_empty() {
                    menu = menu.separator();
                }
                for (id, name) in &environments {
                    let (project, id) = (project_id.clone(), id.clone());
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(active.as_deref() == Some(id.as_str()))
                            .on_click(move |_, _, cx| {
                                environments::set_active(project.clone(), Some(id.clone()), cx)
                            }),
                    );
                }
                let (create, manage) = (project_id.clone(), project_id.clone());
                menu.separator()
                    .item(
                        PopupMenuItem::new(t("environments.select.new", "New environment…"))
                            .icon(IconName::Plus)
                            .on_click(move |_, window, cx| {
                                let project = create.clone();
                                environments::new_environment(
                                    project.clone(),
                                    move |id, cx| {
                                        environments::set_active(project.clone(), Some(id), cx)
                                    },
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .item(
                        PopupMenuItem::new(t("environments.select.manage", "Manage environments…"))
                            .icon(IconName::Settings)
                            .on_click(move |_, _, cx| {
                                Workspace::global(cx).update(cx, |w, cx| {
                                    w.navigate(Route::Project(manage.clone()), cx)
                                })
                            }),
                    )
            })
            .into_any_element(),
    )
}

/// Selects a scope and shows its dashboard.
fn go_to(scope: Scope, cx: &mut gpui_kit::App) {
    let route = match &scope {
        Scope::Home => Route::Home,
        Scope::Project(id) => Route::Project(id.clone()),
    };
    AppModel::global(cx).update(cx, |m, cx| m.set_scope(scope, cx));
    Workspace::global(cx).update(cx, |w, cx| w.navigate(route, cx));
}

impl Render for AppTitleBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let projects: Vec<(String, String)> = self
            .model
            .read(cx)
            .projects()
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let workspace = self.workspace.read(cx);
        let settings_open = workspace.settings_open();
        let app_page = workspace.active.is_none() && workspace.route.is_app_page();
        let environment = (!app_page)
            .then(|| environment_select(self.model.read(cx)))
            .flatten();
        TitleBar::new().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .pr_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(img(APP_ICON.clone()).size(px(18.)))
                                .child(
                                    div()
                                        .font_semibold()
                                        .text_color(cx.theme().foreground)
                                        .child("Carapace"),
                                ),
                        )
                        .child(
                            Button::new("scope-select")
                                .ghost()
                                .small()
                                .label(self.scope_label(cx))
                                .icon(IconName::ChevronDown)
                                .dropdown_menu(move |menu, _, _| {
                                    let mut menu = menu.item(
                                        PopupMenuItem::new(t("shell.home", "Home"))
                                            .icon(IconName::House)
                                            .on_click(|_, _, cx| go_to(Scope::Home, cx)),
                                    );
                                    if !projects.is_empty() {
                                        menu =
                                            menu.separator().label(t("shell.projects", "Projects"));
                                    }
                                    for (id, name) in &projects {
                                        let id = id.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(name.clone())
                                                .icon(IconName::FolderKanban)
                                                .on_click(move |_, _, cx| {
                                                    go_to(Scope::Project(id.clone()), cx)
                                                }),
                                        );
                                    }
                                    menu.separator().item(
                                        PopupMenuItem::new(t(
                                            "projectTree.actions.newProject",
                                            "New project",
                                        ))
                                        .icon(IconName::Plus)
                                        .on_click(
                                            |_, window, cx| crate::manage::new_project(window, cx),
                                        ),
                                    )
                                }),
                        )
                        .children(environment),
                )
                // Windows treats the bar as the caption: a plain button needs its area kept out of
                // the drag region, or the press starts a window move and the click is lost.
                .child(
                    div().occlude().child(
                        Button::new("settings-button")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .selected(settings_open)
                            .tooltip(t("shell.pages.settings", "Settings"))
                            .on_click(|_, _, cx| {
                                Workspace::global(cx).update(cx, |w, cx| w.toggle_settings(cx));
                            }),
                    ),
                ),
        )
    }
}
