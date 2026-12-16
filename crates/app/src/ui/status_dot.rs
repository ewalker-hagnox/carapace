use gpui_kit::component::{ActiveTheme as _, Sizable, Size, StyledExt as _};
use gpui_kit::{
    App, IntoElement, RenderOnce, StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _,
};

/// A connection or session state, shown as a coloured dot. Callers show the state's word next
/// to it or in a tooltip: colour is never the only signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotStatus {
    Idle,
    Connecting,
    Connected,
    Lost,
}

#[derive(IntoElement)]
pub struct StatusDot {
    status: DotStatus,
    size: Size,
    style: StyleRefinement,
}

impl StatusDot {
    pub fn new(status: DotStatus) -> Self {
        Self {
            status,
            size: Size::Medium,
            style: StyleRefinement::default(),
        }
    }
}

impl Sizable for StatusDot {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl Styled for StatusDot {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let color = match self.status {
            DotStatus::Idle => theme.muted_foreground,
            DotStatus::Connecting => theme.warning,
            DotStatus::Connected => theme.success,
            DotStatus::Lost => theme.danger,
        };
        div()
            .flex_none()
            .rounded_full()
            .map(|d| match self.size {
                Size::XSmall | Size::Small => d.size_1p5(),
                Size::Large => d.size_2p5(),
                _ => d.size_2(),
            })
            .bg(color)
            .refine_style(&self.style)
    }
}
