use carapace_core::config::model::{HttpMethod, Request};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Window, div,
};

use super::MethodBadge;
use crate::i18n::t;

/// A saved request on a dashboard: method, name and URL as typed (variables unresolved). A
/// click opens the request's tab.
#[derive(IntoElement)]
pub struct RequestCard {
    request_id: String,
    method: HttpMethod,
    name: SharedString,
    url: SharedString,
    style: StyleRefinement,
}

impl RequestCard {
    pub fn new(request: &Request) -> Self {
        Self {
            request_id: request.id.clone(),
            method: request.definition.method,
            name: request.name.clone().into(),
            url: request.definition.url.clone().into(),
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for RequestCard {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for RequestCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let url = if self.url.trim().is_empty() {
            t("requests.dashboard.noUrl", "No URL yet")
        } else {
            self.url.clone()
        };
        let id = self.request_id.clone();
        div()
            .id(ElementId::Name(
                format!("request-card-{}", self.request_id).into(),
            ))
            .role(gpui_kit::Role::Button)
            .aria_label(self.name.clone())
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .cursor_pointer()
            .hover(|s| s.bg(theme.secondary_hover))
            .refine_style(&self.style)
            .on_click(move |_, window, cx| crate::http::open(id.clone(), window, cx))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(MethodBadge::new(self.method).short(true))
                            .child(div().font_semibold().truncate().child(self.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .font_family(crate::terminal::mono_font(cx))
                            .truncate()
                            .child(url),
                    ),
            )
    }
}
