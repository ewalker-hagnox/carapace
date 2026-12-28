use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};
use smallvec::SmallVec;

use super::{DotStatus, StatusDot};

type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// A host on a dashboard: name, address, connection state, how it connects, an actions menu and
/// the buttons passed as children in its footer. Its height does not depend on the state.
#[derive(IntoElement)]
pub struct HostCard {
    id: ElementId,
    name: SharedString,
    address: SharedString,
    status: DotStatus,
    status_word: SharedString,
    details: Vec<SharedString>,
    problem: Option<SharedString>,
    menu: Option<(SharedString, MenuBuilder)>,
    actions: SmallVec<[AnyElement; 2]>,
    style: StyleRefinement,
}

impl HostCard {
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        address: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            address: address.into(),
            status: DotStatus::Idle,
            status_word: SharedString::default(),
            details: Vec::new(),
            problem: None,
            menu: None,
            actions: SmallVec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn status(mut self, status: DotStatus, word: impl Into<SharedString>) -> Self {
        self.status = status;
        self.status_word = word.into();
        self
    }

    /// How the host connects, on a line under the state. The end is cut first.
    pub fn details(mut self, details: Vec<SharedString>) -> Self {
        self.details = details;
        self
    }

    /// What keeps the host from connecting, on a line under the details.
    pub fn problem(mut self, problem: Option<SharedString>) -> Self {
        self.problem = problem;
        self
    }

    /// The "…" menu; `label` names the button for assistive technology.
    pub fn menu(
        mut self,
        label: impl Into<SharedString>,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.menu = Some((label.into(), Rc::new(build)));
        self
    }

    /// "Not connected. Password, via web-1"
    fn spoken(&self) -> SharedString {
        let mut parts = vec![self.status_word.clone()];
        if !self.details.is_empty() {
            parts.push(self.details.join(", ").into());
        }
        parts.extend(self.problem.clone());
        parts.join(". ").into()
    }
}

/// The icon shown instead of the dot: among many cards, the color of a dot is too weak to tell a
/// lost or failed connection from an idle one.
fn state_icon(status: DotStatus) -> Option<IconName> {
    (status == DotStatus::Lost).then_some(IconName::CircleX)
}

fn state_color(status: DotStatus, cx: &App) -> Hsla {
    let theme = cx.theme();
    match status {
        DotStatus::Idle => theme.muted_foreground,
        DotStatus::Connecting | DotStatus::Connected => theme.foreground,
        DotStatus::Lost => crate::theme::status_text(theme.danger, cx),
    }
}

/// A line of the status block. The mark has a fixed place, as tall as one line of text, so that
/// the texts line up and a dot or an icon takes the same height.
fn line(mark: Option<AnyElement>, text: impl IntoElement) -> Div {
    h_flex()
        .items_start()
        .gap_2()
        .child(
            h_flex()
                .flex_none()
                .justify_center()
                .w_4()
                .h_5()
                .children(mark),
        )
        .child(text)
}

/// A text cut at the end of its line, with all of it in a tooltip.
fn cut(id: &'static str, text: SharedString) -> impl IntoElement {
    let full = text.clone();
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .truncate()
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .child(text)
}

impl ParentElement for HostCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.actions.extend(elements);
    }
}

impl Styled for HostCard {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for HostCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let danger = crate::theme::status_text(theme.danger, cx);
        let spoken = self.spoken();
        let mark = match state_icon(self.status) {
            Some(icon) => Icon::new(icon).small().into_any_element(),
            None => StatusDot::new(self.status).into_any_element(),
        };
        let menu_id = ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "menu".into());
        v_flex()
            // Scopes the ids below, which every card repeats.
            .id(self.id)
            .test_support()
            .gap_3()
            .p_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .refine_style(&self.style)
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().font_semibold().truncate().child(self.name))
                            .child({
                                // The full address when the card cuts it.
                                let full = self.address.clone();
                                div()
                                    .id("host-card-address")
                                    .text_sm()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(full.clone()).build(window, cx)
                                    })
                                    .child(self.address)
                            }),
                    )
                    .when_some(self.menu, |row, (label, build)| {
                        row.child(
                            Button::new(menu_id)
                                .ghost()
                                .xsmall()
                                .icon(IconName::Ellipsis)
                                .tooltip(label.clone())
                                .accessibility_label(label)
                                .dropdown_menu(move |menu, window, cx| build(menu, window, cx)),
                        )
                    }),
            )
            .child(
                v_flex()
                    .id("host-card-state")
                    .test_support()
                    // Not a status: a network cut would read every card out. The text of a label
                    // is its value.
                    .role(Role::Label)
                    .aria_value(spoken)
                    .text_sm()
                    .line_height(rems(1.25))
                    .text_color(theme.muted_foreground)
                    .child(
                        line(Some(mark), cut("host-card-status", self.status_word))
                            .text_color(state_color(self.status, cx)),
                    )
                    .when(!self.details.is_empty(), |block| {
                        let details = self.details.join(" · ");
                        block.child(line(None, cut("host-card-details", details.into())))
                    })
                    .when_some(self.problem, |block, problem| {
                        let icon = Icon::new(IconName::CircleX).small().into_any_element();
                        block.child(
                            line(Some(icon), div().flex_1().min_w_0().child(problem))
                                .text_color(danger),
                        )
                    }),
            )
            .when(!self.actions.is_empty(), |card| {
                card.child(h_flex().gap_2().children(self.actions))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_speaks_its_state_then_how_it_connects_then_the_problem() {
        let card = HostCard::new("card", "web-1", "deploy@10.0.0.5")
            .status(DotStatus::Idle, "Not connected");
        assert_eq!(card.spoken(), "Not connected");
        let card = card.details(vec!["Password".into(), "via web-1".into()]);
        assert_eq!(card.spoken(), "Not connected. Password, via web-1");
        let card = card
            .details(vec!["Password".into()])
            .problem(Some("Jump host missing".into()));
        assert_eq!(card.spoken(), "Not connected. Password. Jump host missing");
    }

    #[test]
    fn only_a_lost_or_failed_connection_has_an_icon_for_its_dot() {
        assert!(state_icon(DotStatus::Lost).is_some());
        for status in [DotStatus::Idle, DotStatus::Connecting, DotStatus::Connected] {
            assert!(state_icon(status).is_none(), "{status:?}");
        }
    }
}
