//! The hosts of the preview and the notes of the current one. Kit's `List` confirms a row on
//! Enter as on a click and has no Space, Home, End or page keys, so this one is a
//! `uniform_list` of rows with Kit's `Checkbox`, the focus staying on the list.

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Role, ScrollHandle, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Toggled,
    UniformListScrollHandle, Window, actions, div, point, prelude::FluentBuilder as _, px,
    relative, rems, uniform_list,
};

use super::choice::Status;
use super::{Preview, SshConfigImportView, text};
use crate::i18n::{t, tf};
use crate::theme::status_text;

/// Rows on screen, and how far a page key goes.
const PAGE: usize = 8;
const ROW_REMS: f32 = 3.;

const LIST: &str = "SshConfigImportList";
const NOTES: &str = "SshConfigImportNotes";

actions!(
    ssh_config_import,
    [
        /// To the previous host, or scrolls the notes up.
        Previous,
        /// To the next host, or scrolls the notes down.
        Next,
        /// To the first host.
        First,
        /// To the last host.
        Last,
        /// Up by a page.
        PageBack,
        /// Down by a page.
        PageForward,
        /// Checks or unchecks the current host.
        ToggleHost,
    ]
);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", Previous, Some(LIST)),
        KeyBinding::new("down", Next, Some(LIST)),
        KeyBinding::new("home", First, Some(LIST)),
        KeyBinding::new("end", Last, Some(LIST)),
        KeyBinding::new("pageup", PageBack, Some(LIST)),
        KeyBinding::new("pagedown", PageForward, Some(LIST)),
        KeyBinding::new("space", ToggleHost, Some(LIST)),
        KeyBinding::new("up", Previous, Some(NOTES)),
        KeyBinding::new("down", Next, Some(NOTES)),
    ]);
}

/// The rows on screen and the current one.
pub struct HostList {
    /// Indices of the plan's hosts.
    shown: Vec<usize>,
    /// Position in `shown`.
    current: usize,
    scroll: UniformListScrollHandle,
    notes_scroll: ScrollHandle,
}

impl HostList {
    pub fn new(shown: Vec<usize>) -> Self {
        Self {
            shown,
            current: 0,
            scroll: UniformListScrollHandle::new(),
            notes_scroll: ScrollHandle::new(),
        }
    }

    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// The host whose notes show.
    pub fn current(&self) -> Option<usize> {
        self.shown.get(self.current).copied()
    }

    /// Changes the rows; the current host stays current when it is still there.
    pub fn show(&mut self, shown: Vec<usize>) {
        let current = self.current();
        self.shown = shown;
        let at = current.and_then(|host| self.shown.iter().position(|&i| i == host));
        self.go(at.unwrap_or(0));
    }

    fn go(&mut self, position: usize) {
        let position = position.min(self.shown.len().saturating_sub(1));
        if position != self.current {
            self.notes_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.current = position;
        self.scroll
            .scroll_to_item(self.current, ScrollStrategy::Nearest);
    }
}

/// The icon and color that go with a status, which always has its text too.
fn look(status: &Status<'_>, cx: &App) -> Option<(IconName, Hsla)> {
    let theme = cx.theme();
    Some(match status {
        Status::Ready => return None,
        Status::Check(_) | Status::NeededBy(_, 1..) => {
            (IconName::TriangleAlert, status_text(theme.warning, cx))
        }
        Status::Exists => (IconName::CircleCheck, theme.muted_foreground),
        Status::NeededBy(_, 0) => (IconName::Lock, theme.muted_foreground),
        Status::Refused(_) => (IconName::CircleX, status_text(theme.danger, cx)),
    })
}

impl SshConfigImportView {
    fn go(&mut self, to: impl FnOnce(usize, usize) -> usize, cx: &mut Context<Self>) {
        if let Some(p) = self.preview_mut() {
            let last = p.list.shown.len().saturating_sub(1);
            p.list.go(to(p.list.current, last));
            cx.notify();
        }
    }

    fn toggle_current(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.preview().and_then(|p| p.list.current()) {
            self.change(|c| c.toggle(host), cx);
        }
    }

    pub(super) fn host_list(
        &self,
        p: &Preview,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = p.list.shown.len();
        let theme = cx.theme();
        let (border, muted, radius) = (theme.border, theme.muted_foreground, theme.radius);
        let focused = self.list_focus.is_focused(window);
        let frame = div()
            .id("ssh-import-list")
            .test_support()
            .track_focus(&self.list_focus)
            .key_context(LIST)
            .role(Role::ListBox)
            .aria_label(t("dataTransfer.kinds.host", "Hosts"))
            .relative()
            .w_full()
            .border_1()
            .border_color(border)
            .rounded(radius);
        if count == 0 {
            return frame
                .p_4()
                .text_sm()
                .text_center()
                .text_color(muted)
                .child(t("sshImport.noMatch", "No host matches the search."))
                .into_any_element();
        }
        let rows = uniform_list(
            "ssh-import-rows",
            count,
            cx.processor(
                move |this, range: Range<usize>, _, cx| match this.preview() {
                    Some(p) => range
                        .filter_map(|at| Some(this.row(p, at, *p.list.shown.get(at)?, focused, cx)))
                        .collect(),
                    None => Vec::new(),
                },
            ),
        )
        .track_scroll(&p.list.scroll)
        .size_full();
        frame
            .on_action(
                cx.listener(|this, _: &Previous, _, cx| this.go(|at, _| at.saturating_sub(1), cx)),
            )
            .on_action(cx.listener(|this, _: &Next, _, cx| this.go(|at, _| at + 1, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.go(|_, _| 0, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.go(|_, last| last, cx)))
            .on_action(
                cx.listener(|this, _: &PageBack, _, cx| {
                    this.go(|at, _| at.saturating_sub(PAGE), cx)
                }),
            )
            .on_action(cx.listener(|this, _: &PageForward, _, cx| this.go(|at, _| at + PAGE, cx)))
            .on_action(cx.listener(|this, _: &ToggleHost, _, cx| this.toggle_current(cx)))
            .child(div().h(rems(ROW_REMS * count.min(PAGE) as f32)).child(rows))
            .vertical_scrollbar(&p.list.scroll)
            .into_any_element()
    }

    fn row(
        &self,
        p: &Preview,
        at: usize,
        index: usize,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let choice = &p.choice;
        let host = &choice.plan.hosts[index];
        let current = at == p.list.current;
        let checked = choice.is_checked(index);
        let address = text::address(host);
        let status = choice.status(index);
        let look = look(&status, cx);
        // A host with nothing to check says what comes with it.
        let words = text::status(&status).or_else(|| {
            (!host.tunnels.is_empty()).then(|| {
                tf(
                    "tunnels.count",
                    "{count, plural, one {# tunnel} other {# tunnels}}",
                    &[("count", &host.tunnels.len().to_string())],
                )
            })
        });
        let spoken = [host.name.as_str(), &address, words.as_deref().unwrap_or("")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let right = words.map(|words| {
            let full = words.clone();
            h_flex()
                .id(SharedString::from(format!("ssh-import-status-{index}")))
                .test_support()
                .flex_shrink_0()
                .max_w(relative(0.6))
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .when_some(look, |d, (icon, color)| {
                    d.text_color(color).child(Icon::new(icon).xsmall())
                })
                .child(div().min_w_0().truncate().child(words))
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        });
        h_flex()
            .id(SharedString::from(format!("ssh-import-row-{index}")))
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(spoken.clone())
            .aria_selected(current)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .aria_position_in_set(at + 1)
            .aria_size_of_set(p.list.shown.len())
            .h(rems(ROW_REMS))
            .w_full()
            .pl_2()
            // Room for the scrollbar, which is drawn over the rows.
            .pr_4()
            .gap_3()
            .items_center()
            .border_1()
            .rounded(theme.radius)
            .map(|d| match (current, focused) {
                (true, true) => d.bg(theme.list_active).border_color(theme.ring),
                (true, false) => d
                    .bg(theme.list_active)
                    .border_color(gpui_kit::transparent_black()),
                (false, _) => d
                    .border_color(gpui_kit::transparent_black())
                    .hover(|s| s.bg(theme.list_hover)),
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.list_focus.focus(window, cx);
                this.go(|_, _| at, cx);
            }))
            .child(
                Checkbox::new(("ssh-import-check", index))
                    .accessibility_label(spoken)
                    .checked(checked)
                    .disabled(!choice.can_toggle(index) || self.busy)
                    .tab_stop(false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(|c| c.toggle(index), cx);
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(!host.importable(), |d| d.text_color(theme.muted_foreground))
                    .child(div().text_sm().truncate().child(host.name.clone()))
                    .when(!address.is_empty(), |d| {
                        let full = address.clone();
                        d.child(
                            div()
                                .id(("ssh-import-address", index))
                                .text_xs()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(address)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(full.clone()).build(window, cx)
                                }),
                        )
                    }),
            )
            .children(right)
            .into_any_element()
    }

    /// The notes of the current host. The height is fixed, so that the options below do not move
    /// from one row to the next.
    pub(super) fn host_notes(
        &self,
        p: &Preview,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (name, lines) = match p.list.current() {
            Some(index) => (
                SharedString::from(p.choice.plan.hosts[index].name.clone()),
                text::notes(&p.choice, index),
            ),
            None => Default::default(),
        };
        let spoken = format!("{name}: {}", lines.join(" "));
        let line = window.line_height();
        let focused = self.notes_focus.is_focused(window);
        div()
            .relative()
            .h(rems(5.))
            .rounded(theme.radius)
            .border_1()
            .border_color(if focused {
                theme.ring
            } else {
                gpui_kit::transparent_black()
            })
            .child(
                v_flex()
                    .id("ssh-import-notes")
                    .test_support()
                    .track_focus(&self.notes_focus)
                    .key_context(NOTES)
                    .role(Role::Note)
                    .aria_label(spoken)
                    .on_action(
                        cx.listener(move |this, _: &Previous, _, cx| this.scroll_notes(line, cx)),
                    )
                    .on_action(
                        cx.listener(move |this, _: &Next, _, cx| this.scroll_notes(-line, cx)),
                    )
                    .size_full()
                    .px_2()
                    .overflow_y_scroll()
                    .track_scroll(&p.list.notes_scroll)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .when(!lines.is_empty(), |d| {
                        d.child(
                            div()
                                .font_semibold()
                                .text_color(theme.foreground)
                                .truncate()
                                .child(name),
                        )
                    })
                    .children(lines),
            )
            .vertical_scrollbar(&p.list.notes_scroll)
            .into_any_element()
    }

    fn scroll_notes(&mut self, by: gpui_kit::Pixels, cx: &mut Context<Self>) {
        if let Some(p) = self.preview() {
            let handle = &p.list.notes_scroll;
            let (at, max) = (handle.offset(), handle.max_offset());
            let y = (at.y + by).min(px(0.)).max(-max.y);
            handle.set_offset(point(at.x, y));
            cx.notify();
        }
    }
}
