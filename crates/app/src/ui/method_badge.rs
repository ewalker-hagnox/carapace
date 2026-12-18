use carapace_core::config::model::HttpMethod;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::{
    App, Hsla, IntoElement, ParentElement as _, RenderOnce, StyleRefinement, Styled, Window, div,
};

/// An HTTP method in its colour, in the monospace font. `short` writes `DEL` and `OPT` so a
/// column of badges keeps one width.
#[derive(IntoElement)]
pub struct MethodBadge {
    method: HttpMethod,
    short: bool,
    style: StyleRefinement,
}

impl MethodBadge {
    pub fn new(method: HttpMethod) -> Self {
        Self {
            method,
            short: false,
            style: StyleRefinement::default(),
        }
    }

    pub fn short(mut self, short: bool) -> Self {
        self.short = short;
        self
    }
}

pub fn method_color(method: HttpMethod, cx: &App) -> Hsla {
    let theme = cx.theme();
    match method {
        HttpMethod::Get => theme.green,
        HttpMethod::Post => theme.yellow,
        HttpMethod::Put => theme.blue,
        HttpMethod::Patch => theme.magenta,
        HttpMethod::Delete => theme.red,
        HttpMethod::Head | HttpMethod::Options => theme.cyan,
    }
}

pub fn method_label(method: HttpMethod, short: bool) -> &'static str {
    match (method, short) {
        (HttpMethod::Delete, true) => "DEL",
        (HttpMethod::Options, true) => "OPT",
        (m, _) => m.as_str(),
    }
}

impl Styled for MethodBadge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MethodBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .font_family(crate::terminal::mono_font(cx))
            .font_semibold()
            .text_xs()
            .text_color(method_color(self.method, cx))
            .refine_style(&self.style)
            .child(method_label(self.method, self.short))
    }
}
