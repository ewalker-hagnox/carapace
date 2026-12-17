//! The collections and hosts of a scope as an indented list, each row with its edit menu.

use carapace_core::config::Node;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StyleRefinement, Styled, Window, div, px,
};

use super::node_menu;
use crate::model::AppModel;

#[derive(IntoElement)]
pub struct NodeList {
    project_id: Option<String>,
    style: StyleRefinement,
}

impl NodeList {
    pub fn new(project_id: Option<String>) -> Self {
        Self {
            project_id,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for NodeList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

fn rows(
    model: &AppModel,
    project_id: Option<&str>,
    parent: Option<&str>,
    depth: usize,
    out: &mut Vec<(usize, Node)>,
) {
    for node in model.children(project_id, parent) {
        if matches!(node, Node::Request(_)) {
            continue;
        }
        out.push((depth, node.clone()));
        if let Node::Collection(c) = node {
            rows(model, project_id, Some(&c.id), depth + 1, out);
        }
    }
}

fn row(depth: usize, node: &Node, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let id = node.id().to_owned();
    let icon = match node {
        Node::Collection(_) => IconName::Folder,
        _ => IconName::Server,
    };
    h_flex()
        .id(SharedString::from(format!("node-row-{id}")))
        .gap_2()
        .items_center()
        .py_1()
        .pl(px(16. * depth as f32))
        .child(Icon::new(icon).small().text_color(muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(node.name().to_owned()),
        )
        .child(
            Button::new(SharedString::from(format!("node-menu-{id}")))
                .ghost()
                .xsmall()
                .icon(IconName::Ellipsis)
                .dropdown_menu(move |menu, window, cx| {
                    let node = AppModel::global(cx).read(cx).node(&id).cloned();
                    match node {
                        Some(node) => node_menu(menu, &node, window, cx),
                        None => menu,
                    }
                }),
        )
        .into_any_element()
}

impl RenderOnce for NodeList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut list = Vec::new();
        rows(
            AppModel::global(cx).read(cx),
            self.project_id.as_deref(),
            None,
            0,
            &mut list,
        );
        v_flex()
            .w_full()
            .refine_style(&self.style)
            .children(list.iter().map(|(depth, node)| row(*depth, node, cx)))
    }
}
