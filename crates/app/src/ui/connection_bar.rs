use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, IconNamed, Sizable as _, StyledExt as _};
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement, RenderOnce,
    Role, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Window, div,
    prelude::FluentBuilder as _,
};
use smallvec::SmallVec;

/// A bar above content whose connection ended or is being opened again: what happened, and the
/// action for it (passed as a child). Screen readers announce its text when it changes.
#[derive(IntoElement)]
pub struct ConnectionBar {
    id: ElementId,
    text: SharedString,
    icon: Option<Icon>,
    warning: bool,
    busy: bool,
    actions: SmallVec<[AnyElement; 1]>,
    style: StyleRefinement,
}

impl ConnectionBar {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            icon: None,
            warning: false,
            busy: false,
            actions: SmallVec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn icon(mut self, icon: impl IconNamed) -> Self {
        self.icon = Some(Icon::new(icon));
        self
    }

    /// Something went wrong, as opposed to what the user asked for.
    pub fn warning(mut self, warning: bool) -> Self {
        self.warning = warning;
        self
    }

    /// Shows a spinner in the place of the icon.
    pub fn busy(mut self) -> Self {
        self.busy = true;
        self
    }
}

impl ParentElement for ConnectionBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.actions.extend(elements);
    }
}

impl Styled for ConnectionBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ConnectionBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let mark = if self.busy {
            Some(Spinner::new().small().into_any_element())
        } else {
            self.icon.map(|icon| icon.small().into_any_element())
        };
        div()
            .id(self.id)
            .role(Role::Status)
            .aria_label(self.text.clone())
            .flex()
            // In a narrow pane the action goes under the text.
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .map(|d| {
                if self.warning {
                    d.bg(theme.warning.opacity(0.15))
                } else {
                    d.bg(theme.muted)
                }
            })
            .text_sm()
            .text_color(theme.foreground)
            .refine_style(&self.style)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_40()
                    .items_center()
                    .gap_2()
                    .when_some(mark, |d, mark| d.child(div().flex_none().child(mark)))
                    .child(div().flex_1().min_w_0().child(self.text)),
            )
            .child(div().flex_none().ml_auto().flex().children(self.actions))
    }
}
