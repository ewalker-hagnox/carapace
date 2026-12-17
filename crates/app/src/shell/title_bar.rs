//! Title bar: app name, the scope selector (Home or a project) and the theme menu.

use carapace_core::config::ThemeMode as Choice;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, TitleBar};
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window,
    div,
};

use super::workspace::{Route, Workspace};
use crate::i18n::t;
use crate::model::{AppModel, Scope};
use crate::theme;

pub struct AppTitleBar {
    model: Entity<AppModel>,
}

impl AppTitleBar {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::global(cx);
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self { model }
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
        let current = theme::choice(cx);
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
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child("Carapace"),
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
                        ),
                )
                .child(
                    Button::new("theme-menu")
                        .ghost()
                        .small()
                        .icon(match current {
                            Choice::Light => IconName::Sun,
                            Choice::Dark => IconName::Moon,
                            Choice::System => IconName::SunMoon,
                        })
                        .tooltip(t("shell.theme", "Theme"))
                        .dropdown_menu(move |menu, _, _| {
                            [
                                (Choice::System, t("shell.themeSystem", "System")),
                                (Choice::Light, t("shell.themeLight", "Light")),
                                (Choice::Dark, t("shell.themeDark", "Dark")),
                            ]
                            .into_iter()
                            .fold(menu, |menu, (choice, label)| {
                                menu.item(
                                    PopupMenuItem::new(label)
                                        .checked(choice == current)
                                        .on_click(move |_, window, cx| {
                                            theme::set(choice, Some(window), cx)
                                        }),
                                )
                            })
                        }),
                ),
        )
    }
}
