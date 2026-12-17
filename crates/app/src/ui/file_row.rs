use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _,
};

/// Column widths shared by [`FileRow`] and [`super::FileHeader`], so cells line up.
pub(crate) fn size_column<E: Styled>(e: E) -> E {
    e.w_24().flex_none().justify_end()
}

pub(crate) fn modified_column<E: Styled>(e: E) -> E {
    e.w_32().flex_none()
}

pub(crate) fn permissions_column<E: Styled>(e: E) -> E {
    e.w_24().flex_none()
}

/// One entry of a file list: kind icon, name, size, modification date and, on remote panes,
/// the permissions. Interaction (clicks, drag) belongs to the caller's wrapper.
#[derive(IntoElement)]
pub struct FileRow {
    icon: IconName,
    name: SharedString,
    size: SharedString,
    modified: SharedString,
    permissions: Option<SharedString>,
    selected: bool,
    dimmed: bool,
    style: StyleRefinement,
}

impl FileRow {
    pub fn new(icon: IconName, name: impl Into<SharedString>) -> Self {
        Self {
            icon,
            name: name.into(),
            size: SharedString::default(),
            modified: SharedString::default(),
            permissions: None,
            selected: false,
            dimmed: false,
            style: StyleRefinement::default(),
        }
    }

    pub fn size(mut self, size: impl Into<SharedString>) -> Self {
        self.size = size.into();
        self
    }

    pub fn modified(mut self, modified: impl Into<SharedString>) -> Self {
        self.modified = modified.into();
        self
    }

    /// Adds the permissions column (remote panes).
    pub fn permissions(mut self, permissions: Option<SharedString>) -> Self {
        self.permissions = Some(permissions.unwrap_or_default());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Hidden entries, shown on request, read as secondary.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }
}

impl Styled for FileRow {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for FileRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .h_full()
            .px_2()
            .text_sm()
            .rounded(theme.radius)
            .when(self.selected, |d| {
                d.bg(theme.list_active)
                    .border_1()
                    .border_color(theme.list_active_border)
            })
            .when(!self.selected, |d| d.hover(|s| s.bg(theme.list_hover)))
            .refine_style(&self.style)
            .child(Icon::new(self.icon).small().text_color(muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(self.dimmed, |d| d.text_color(muted))
                    .child(self.name),
            )
            .child(size_column(div().flex().text_color(muted)).child(self.size))
            .child(modified_column(div().text_color(muted).truncate()).child(self.modified))
            .when_some(self.permissions, |d, permissions| {
                d.child(
                    permissions_column(div().font_family("monospace").text_color(muted))
                        .child(permissions),
                )
            })
    }
}
