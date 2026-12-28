use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};

use super::file_row::{FileColumns, modified_column, permissions_column, size_column};
use crate::files::listing::{SortDirection, SortKey};
use crate::i18n::t;

type OnSort = Rc<dyn Fn(SortKey, &mut Window, &mut App)>;

/// The column titles above [`super::FileRow`]s. Name, size and date sort when clicked; the
/// sorted one shows its direction.
#[derive(IntoElement)]
pub struct FileHeader {
    id: SharedString,
    key: SortKey,
    direction: SortDirection,
    columns: FileColumns,
    on_sort: Option<OnSort>,
    style: StyleRefinement,
}

impl FileHeader {
    pub fn new(id: impl Into<SharedString>, key: SortKey, direction: SortDirection) -> Self {
        Self {
            id: id.into(),
            key,
            direction,
            columns: FileColumns {
                size: true,
                modified: true,
                permissions: false,
            },
            on_sort: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn columns(mut self, columns: FileColumns) -> Self {
        self.columns = columns;
        self
    }

    pub fn on_sort(mut self, f: impl Fn(SortKey, &mut Window, &mut App) + 'static) -> Self {
        self.on_sort = Some(Rc::new(f));
        self
    }

    fn title(&self, key: SortKey, label: SharedString, cx: &App) -> impl IntoElement + use<> {
        let sorted = self.key == key;
        let icon = match self.direction {
            SortDirection::Ascending => IconName::SortAscending,
            SortDirection::Descending => IconName::SortDescending,
        };
        let on_sort = self.on_sort.clone();
        div()
            .id((self.id.clone(), key as usize))
            .test_support()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .hover(|s| s.text_color(cx.theme().foreground))
            .when(sorted, |d| d.text_color(cx.theme().foreground))
            .child(label)
            .when(sorted, |d| d.child(Icon::new(icon).xsmall()))
            .when_some(on_sort, |d, on_sort| {
                d.on_click(move |_, window, cx| on_sort(key, window, cx))
            })
    }
}

impl Styled for FileHeader {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for FileHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let name = self.title(SortKey::Name, t("files.pane.name", "Name"), cx);
        let size = self.title(SortKey::Size, t("files.pane.size", "Size"), cx);
        let modified = self.title(SortKey::Modified, t("files.pane.modified", "Modified"), cx);
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.list_head)
            .refine_style(&self.style)
            // The kind icon's slot, so titles sit above their cells.
            .child(div().size_4().flex_none())
            .child(div().flex_1().min_w_0().child(name))
            .when(self.columns.size, |d| {
                d.child(size_column(div().flex()).child(size))
            })
            .when(self.columns.modified, |d| {
                d.child(modified_column(div()).child(modified))
            })
            .when(self.columns.permissions, |d| {
                d.child(permissions_column(div()).child(t("files.pane.permissions", "Permissions")))
            })
    }
}
