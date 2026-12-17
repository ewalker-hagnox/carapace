use carapace_core::config::model::Request;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, StyleRefinement, Styled, Window, px,
};

use crate::i18n::t;
use crate::model::AppModel;
use crate::ui::{EmptyState, RequestCard};

/// Every saved request of a scope (`None`: Home), at any depth, as cards sorted by name.
#[derive(IntoElement)]
pub struct RequestList {
    project_id: Option<String>,
    style: StyleRefinement,
}

impl RequestList {
    pub fn new(project_id: Option<String>) -> Self {
        Self {
            project_id,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for RequestList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

pub fn scope_requests(model: &AppModel, project_id: Option<&str>) -> Vec<Request> {
    let mut list: Vec<Request> = model
        .config
        .iter()
        .flat_map(|c| c.nodes.iter())
        .filter_map(|n| n.as_request())
        .filter(|r| r.project_id.as_deref() == project_id)
        .cloned()
        .collect();
    list.sort_by_key(|r| r.name.to_lowercase());
    list
}

impl RenderOnce for RequestList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let requests = scope_requests(AppModel::global(cx).read(cx), self.project_id.as_deref());
        let project = self.project_id.clone();
        let new = Button::new("requests-new")
            .small()
            .icon(IconName::Plus)
            .label(t("requests.new", "New request"))
            .on_click(move |_, window, cx| super::new_request(project.clone(), None, window, cx));
        if requests.is_empty() {
            return v_flex().child(
                EmptyState::new(t("requests.dashboard.noRequests", "No requests yet"))
                    .icon(IconName::Globe)
                    .description(t(
                        "requests.dashboard.noRequestsText",
                        "Add HTTP requests next to your hosts. They use the same variables and environments.",
                    ))
                    .child(new.primary()),
            );
        }
        v_flex().gap_3().pt_2().child(h_flex().child(new)).child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .children(requests.iter().map(|r| RequestCard::new(r).w(px(280.)))),
        )
    }
}
