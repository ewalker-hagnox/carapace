//! The buttons at the bottom of a dialog, and the two answers of a question.
//!
//! Kit gives Enter to the dialog, not to the focused button, so that Enter with the focus on
//! Cancel would delete. In this row Enter presses the focused button, as Space does; everywhere
//! else in the dialog it still runs the default action.

use gpui_kit::base::actions::{Cancel, Confirm};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::{AlertDialog, DialogFooter};
use gpui_kit::{
    AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement, KeyBinding, NoAction,
    ParentElement, RenderOnce, SharedString, StyleRefinement, Styled, Window, div,
};

/// For a row of buttons that is not the footer of a dialog.
pub const CONTEXT: &str = "DialogButtons";

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", NoAction, Some(CONTEXT))]);
}

/// Use it for `footer` in place of Kit's `DialogFooter`.
#[derive(IntoElement, Default)]
pub struct DialogButtons {
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl DialogButtons {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ParentElement for DialogButtons {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for DialogButtons {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for DialogButtons {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().key_context(CONTEXT).child(
            DialogFooter::new()
                .refine_style(&self.style)
                .children(self.children),
        )
    }
}

/// Whether Enter, which reached the default action of a dialog, is for its close button: a
/// control outside `content`. The caller then lets it through with `cx.propagate()`.
pub fn on_close_button(content: &FocusHandle, window: &Window, cx: &App) -> bool {
    window.focused(cx).is_some_and(|focus| focus.tab_stop) && !content.contains_focused(window, cx)
}

pub trait Answers {
    /// The Cancel and OK buttons of a question, in place of `cancel_text`, `ok_text` and
    /// `ok_variant`. The question opens with the focus on Cancel when OK is a danger, on OK
    /// otherwise.
    fn answers(
        self,
        cancel: impl Into<SharedString>,
        ok: impl Into<SharedString>,
        variant: ButtonVariant,
    ) -> Self;
}

impl Answers for AlertDialog {
    fn answers(
        self,
        cancel: impl Into<SharedString>,
        ok: impl Into<SharedString>,
        variant: ButtonVariant,
    ) -> Self {
        self.footer(AnswerButtons {
            cancel: cancel.into(),
            ok: ok.into(),
            variant,
        })
    }
}

#[derive(IntoElement)]
struct AnswerButtons {
    cancel: SharedString,
    ok: SharedString,
    variant: ButtonVariant,
}

impl RenderOnce for AnswerButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let danger = self.variant == ButtonVariant::Danger;
        let (cancel, ok) = window
            .use_keyed_state("answers", cx, |window, cx| {
                let handles = (cx.focus_handle(), cx.focus_handle());
                let first = if danger { &handles.0 } else { &handles.1 };
                first.focus(window, cx);
                handles
            })
            .read(cx)
            .clone();
        // Sent from the button, so that they reach this dialog wherever the focus is.
        let (cancelled, confirmed) = (cancel.clone(), ok.clone());
        DialogButtons::new()
            .child(
                Button::new("cancel")
                    .label(self.cancel)
                    .track_focus(&cancel)
                    .on_click(move |_, window, cx| cancelled.dispatch_action(&Cancel, window, cx)),
            )
            .child(
                Button::new("ok")
                    .label(self.ok)
                    .with_variant(self.variant)
                    .track_focus(&ok)
                    .on_click(move |_, window, cx| {
                        confirmed.dispatch_action(&Confirm { secondary: false }, window, cx)
                    }),
            )
    }
}

/// Keys in the dialogs of a window, for the tests of each dialog.
#[cfg(test)]
pub mod testing {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, App, AppContext as _, Context, ElementId, InputEvent as _, IntoElement,
        KeyDownEvent, KeyUpEvent, Keystroke, Render, TestAppContext, Window, div,
    };

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    pub fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
        window_of(cx, |_, _| Blank)
    }

    pub fn window_of<V: Render>(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            super::init(cx);
            crate::ui::held_enter::init(cx);
            cx.set_reduce_motion(true);
        });
        cx.add_window(|window, cx| {
            let view = cx.new(|cx| build(window, cx));
            gpui_kit::base::Root::new(view, window, cx)
        })
        .into()
    }

    pub fn act<T>(
        window: AnyWindowHandle,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Window, &mut App) -> T,
    ) -> T {
        let result = cx.update_window(window, |_, w, cx| act(w, cx)).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| w.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        result
    }

    pub fn is_open(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
        act(window, cx, |w, _| w.try_find("dialog").is_some())
    }

    pub fn focused(
        id: impl Into<ElementId>,
        window: AnyWindowHandle,
        cx: &mut TestAppContext,
    ) -> bool {
        let id = id.into();
        act(window, cx, |w, _| w.find(id).focused() == Some(true))
    }

    pub fn tab_to(id: &'static str, window: AnyWindowHandle, cx: &mut TestAppContext) {
        for _ in 0..8 {
            act(window, cx, |w, cx| w.press("tab", cx));
            if focused(id, window, cx) {
                return;
            }
        }
        panic!("Tab does not reach {id}");
    }

    /// A key down of Enter, sent to the window as it is, without a frame first. Like a repeat
    /// on X11, one of a held Enter is not marked.
    pub fn enter_down(window: &mut Window, cx: &mut App) {
        let event = KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        window.dispatch_event(event.to_platform_input(), cx);
    }

    pub fn enter_up(window: &mut Window, cx: &mut App) {
        let event = KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        };
        window.dispatch_event(event.to_platform_input(), cx);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::checkbox::Checkbox;
    use gpui_kit::test::TestWindowExt as _;

    use super::testing::*;
    use super::*;

    /// The keys pressed as the question opens, and whether that answered OK or Cancel.
    fn answer(variant: ButtonVariant, keys: &[&str], cx: &mut TestAppContext) -> &'static str {
        let window = window(cx);
        let answer = Rc::new(Cell::new("none"));
        let given = answer.clone();
        act(window, cx, |w, cx| {
            w.open_alert_dialog(cx, move |alert, _, _| {
                let (ok, cancel) = (given.clone(), given.clone());
                alert
                    .title("Sure?")
                    .child(Checkbox::new("files").label("Files too"))
                    .answers("No", "Yes", variant)
                    .on_ok(move |_, _, _| {
                        ok.set("ok");
                        true
                    })
                    .on_cancel(move |_, _, _| {
                        cancel.set("cancel");
                        true
                    })
            });
        });
        for key in keys {
            act(window, cx, |w, cx| w.press(key, cx));
        }
        assert_eq!(is_open(window, cx), answer.get() == "none");
        answer.get()
    }

    #[gpui_kit::test]
    fn a_dangerous_question_opens_on_cancel(cx: &mut TestAppContext) {
        for (keys, expected) in [
            (["enter"].as_slice(), "cancel"),
            (&["space"], "cancel"),
            (&["escape"], "cancel"),
            (&["tab", "enter"], "ok"),
            (&["tab", "space"], "ok"),
        ] {
            assert_eq!(
                answer(ButtonVariant::Danger, keys, cx),
                expected,
                "{keys:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn another_question_opens_on_ok(cx: &mut TestAppContext) {
        for (keys, expected) in [
            (["enter"].as_slice(), "ok"),
            (&["escape"], "cancel"),
            (&["shift-tab", "enter"], "cancel"),
            // From the rest of the dialog, Enter is the default action as before.
            (&["tab", "enter"], "ok"),
        ] {
            assert_eq!(
                answer(ButtonVariant::Primary, keys, cx),
                expected,
                "{keys:?}"
            );
        }
    }
}
