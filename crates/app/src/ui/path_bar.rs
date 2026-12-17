use std::rc::Rc;

use gpui_kit::component::StyledExt as _;
use gpui_kit::component::breadcrumb::{Breadcrumb, BreadcrumbItem};
use gpui_kit::{
    App, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString, StyleRefinement,
    Styled, Window, div,
};

type OnNavigate = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// The directories leading to the listed one, each a link back to it. The last is the
/// current directory and is not a link.
#[derive(IntoElement)]
pub struct PathBar {
    id: ElementId,
    crumbs: Vec<(SharedString, String)>,
    on_navigate: Option<OnNavigate>,
    style: StyleRefinement,
}

impl PathBar {
    /// `crumbs`: label and path of each level, from the root.
    pub fn new(id: impl Into<ElementId>, crumbs: Vec<(SharedString, String)>) -> Self {
        Self {
            id: id.into(),
            crumbs,
            on_navigate: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn on_navigate(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_navigate = Some(Rc::new(f));
        self
    }
}

impl Styled for PathBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for PathBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let last = self.crumbs.len().saturating_sub(1);
        let items = self
            .crumbs
            .into_iter()
            .enumerate()
            .map(|(i, (label, path))| {
                let item = BreadcrumbItem::new(label);
                match (&self.on_navigate, i < last) {
                    (Some(on_navigate), true) => {
                        let on_navigate = on_navigate.clone();
                        item.on_click(move |_, window, cx| on_navigate(&path, window, cx))
                    }
                    _ => item,
                }
            });
        // A path too long for the bar loses its start, not the folder being shown: the end is
        // pinned right and the inner box is at least as wide as the bar, so a short path stays
        // on the left.
        div()
            .min_w_0()
            .flex()
            .justify_end()
            .overflow_hidden()
            .text_sm()
            .refine_style(&self.style)
            .child(
                div()
                    .flex_none()
                    .min_w_full()
                    .child(Breadcrumb::new().id(self.id).children(items)),
            )
    }
}
