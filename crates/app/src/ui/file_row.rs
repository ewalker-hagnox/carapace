use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _,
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

/// The columns after the name that fit in a list. In a narrow one the permissions go first, then
/// the date, then the size, so that the name keeps 7 rem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileColumns {
    pub size: bool,
    pub modified: bool,
    pub permissions: bool,
}

impl FileColumns {
    /// `permissions`: the list has them. The widths are those of the row and its columns.
    pub fn fitting(width: Pixels, rem: Pixels, permissions: bool) -> Self {
        let with_size = rem * 16.;
        let with_modified = with_size + rem * 8.5;
        let with_permissions = with_modified + rem * 6.5;
        Self {
            size: width >= with_size,
            modified: width >= with_modified,
            permissions: permissions && width >= with_permissions,
        }
    }
}

/// One entry of a file list: kind icon, name, size, modification date and, on remote panes,
/// the permissions. Interaction (clicks, drag) belongs to the caller's wrapper.
#[derive(IntoElement)]
pub struct FileRow {
    icon: IconName,
    name: SharedString,
    size: Option<SharedString>,
    modified: Option<SharedString>,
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
            size: None,
            modified: None,
            permissions: None,
            selected: false,
            dimmed: false,
            style: StyleRefinement::default(),
        }
    }

    /// Adds the size column.
    pub fn size(mut self, size: impl Into<SharedString>) -> Self {
        self.size = Some(size.into());
        self
    }

    /// Adds the modification date column.
    pub fn modified(mut self, modified: impl Into<SharedString>) -> Self {
        self.modified = Some(modified.into());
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
            // Always there, so that selecting does not move the content.
            .border_1()
            .border_color(theme.transparent)
            .when(self.selected, |d| {
                d.bg(theme.list_active)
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
            .when_some(self.size, |d, size| {
                d.child(size_column(div().flex().text_color(muted)).child(size))
            })
            .when_some(self.modified, |d, modified| {
                d.child(modified_column(div().text_color(muted).truncate()).child(modified))
            })
            .when_some(self.permissions, |d, permissions| {
                d.child(
                    permissions_column(div().font_family("monospace").text_color(muted))
                        .child(permissions),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::FileColumns;

    #[test]
    fn a_narrow_list_drops_columns_to_keep_the_name() {
        let shown = |width: f32, permissions| {
            let c = FileColumns::fitting(px(width), px(16.), permissions);
            (c.size, c.modified, c.permissions)
        };
        assert_eq!(shown(800., true), (true, true, true));
        assert_eq!(shown(800., false), (true, true, false));
        assert_eq!(shown(495., true), (true, true, false));
        assert_eq!(shown(391., true), (true, false, false));
        assert_eq!(shown(255., true), (false, false, false));
    }
}
