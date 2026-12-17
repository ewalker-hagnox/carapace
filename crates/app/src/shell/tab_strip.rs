//! One row of workspace tabs: status dot, title, close button. Hidden when no tab is open.

use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::{
    App, Entity, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div,
};

use super::workspace::Workspace;
use crate::i18n::t;
use crate::ui::StatusDot;

#[derive(IntoElement)]
pub struct TabStrip {
    workspace: Entity<Workspace>,
}

impl TabStrip {
    pub fn new(workspace: Entity<Workspace>) -> Self {
        Self { workspace }
    }
}

impl RenderOnce for TabStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        if workspace.tabs.is_empty() {
            return div().into_any_element();
        }
        let tabs: Vec<Tab> = workspace
            .tabs
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let info = entry.info(cx);
                let close = {
                    let workspace = self.workspace.clone();
                    Button::new(("close-tab", i))
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip(t("workspace.closeTab", "Close tab"))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            crate::editor::close_tab(&workspace, i, window, cx);
                        })
                };
                Tab::new()
                    .label(info.title)
                    .prefix(div().pl_2().child(StatusDot::new(info.status)))
                    .suffix(close)
            })
            .collect();
        let selected = workspace.active;
        let workspace = self.workspace.clone();
        let mut bar =
            TabBar::new("workspace-tabs")
                .children(tabs)
                .on_click(move |index: &usize, _, cx| {
                    let index = *index;
                    workspace.update(cx, |w, cx| w.activate(index, cx));
                });
        if let Some(selected) = selected {
            bar = bar.selected_index(selected);
        }
        bar.into_any_element()
    }
}
