//! A held Enter only goes to what had the focus when it was pressed.
//!
//! When an Enter closes a dialog, the focus returns to what was behind it, and the repeats of the
//! held key would follow: in a terminal they run the line that waits at the prompt. In the other
//! direction, the Enter that opened a question would answer it.

use std::time::{Duration, Instant};

use gpui_kit::base::{Root, RootPlugin};
use gpui_kit::{
    App, Context, Div, Global, InteractiveElement as _, IntoElement, KeyUpEvent, Render, Stateful,
    WeakFocusHandle, Window, div,
};

/// The longest wait before the first repeat of a held key is 1 s, the slowest setting of Windows.
const LONGEST_GAP: Duration = Duration::from_millis(1100);

/// The Enter that is down.
struct Press {
    /// What had the focus. Weak, as Kit gives the focus back only once the handle of the closed
    /// dialog is gone.
    at: WeakFocusHandle,
    last_seen: Instant,
    repeats: bool,
}

#[derive(Default)]
struct Pressed(Option<Press>);

impl Global for Pressed {}

/// Before the windows are created.
pub fn init(cx: &mut App) {
    cx.set_global(Pressed::default());
    Root::register_plugin(cx, |_, _| Releases);
    // An interceptor sees the keys before the bindings do. It does not know `is_held`, which X11
    // never sets anyway: the release tells.
    cx.intercept_keystrokes(|event, window, cx| {
        let keystroke = &event.keystroke;
        if keystroke.key != "enter" {
            // The system repeats the last key only.
            if !keystroke.is_modifier_key() {
                forget(cx);
            }
            return;
        }
        let now = cx.background_executor().now();
        let focused = window.focused(cx);
        // The release is not seen while nothing has the focus, which is how Kit leaves the window
        // for a moment after a dialog closed: after too long a gap, this is a new press.
        let pressed = (cx.global_mut::<Pressed>().0.take())
            .filter(|press| now.duration_since(press.last_seen) < LONGEST_GAP);
        let press = match pressed {
            Some(press) => {
                if focused.is_none_or(|focused| press.at != focused) {
                    cx.stop_propagation();
                }
                Some(Press {
                    last_seen: now,
                    repeats: true,
                    ..press
                })
            }
            None => focused.map(|focused| Press {
                at: focused.downgrade(),
                last_seen: now,
                repeats: false,
            }),
        };
        cx.set_global(Pressed(press));
    })
    .detach();
}

/// Whether the key being handled repeats a held Enter, for what must act once per press.
pub fn repeats(window: &Window, cx: &App) -> bool {
    window.last_input_was_keyboard()
        && (cx.try_global::<Pressed>())
            .and_then(|pressed| pressed.0.as_ref())
            .is_some_and(|press| press.repeats)
}

fn forget(cx: &mut App) {
    cx.set_global(Pressed::default());
}

/// Sees the release of Enter wherever the focus is in the window, dialogs included.
struct Releases;

impl RootPlugin for Releases {
    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        surface
            .interactivity()
            .capture_key_up(|event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    forget(cx);
                }
            });
    }

    fn has_open_layers(&self, _: &App) -> bool {
        false
    }
}

impl Render for Releases {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::button::ButtonVariant;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, FocusHandle, KeyDownEvent, ParentElement as _, TestAppContext,
    };

    use super::*;
    use crate::ui::dialog_buttons::{Answers as _, testing::*};

    /// Counts each Enter, as a terminal takes them; it may open a question with it.
    struct Line {
        focus: FocusHandle,
        asks: bool,
        entered: Rc<Cell<usize>>,
        answered: Rc<Cell<usize>>,
    }

    impl Render for Line {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|line, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key != "enter" {
                        return;
                    }
                    line.entered.set(line.entered.get() + 1);
                    if line.asks {
                        ask(line.answered.clone(), window, cx);
                    }
                }))
                .child("line")
        }
    }

    fn ask(answered: Rc<Cell<usize>>, window: &mut Window, cx: &mut App) {
        window.open_alert_dialog(cx, move |alert, _, _| {
            let answered = answered.clone();
            alert
                .title("Sure?")
                .answers("No", "Yes", ButtonVariant::Danger)
                .on_ok(move |_, _, _| {
                    answered.set(answered.get() + 1);
                    true
                })
        });
    }

    fn line(
        asks: bool,
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Rc<Cell<usize>>, Rc<Cell<usize>>) {
        let (entered, answered) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let counts = (entered.clone(), answered.clone());
        let window = window_of(cx, |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            Line {
                focus,
                asks,
                entered,
                answered,
            }
        });
        act(window, cx, |_, _| {});
        (window, counts.0, counts.1)
    }

    /// A [`Line`] behind a dialog that an Enter has closed. The Enter is still down.
    fn closed(cx: &mut TestAppContext) -> (AnyWindowHandle, Rc<Cell<usize>>) {
        let (window, entered, _) = line(false, cx);
        act(window, cx, |w, cx| {
            let content = cx.focus_handle();
            let inside = content.clone();
            w.open_dialog(cx, move |dialog, _, _| {
                dialog.child(div().track_focus(&inside).child("text"))
            });
            content.focus(w, cx);
        });
        assert!(is_open(window, cx));
        act(window, cx, enter_down);
        assert!(!is_open(window, cx));
        (window, entered)
    }

    /// Kit gives the focus back once the dialog has faded out.
    fn faded(window: AnyWindowHandle, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(300));
        act(window, cx, |w, cx| assert!(w.focused(cx).is_some()));
    }

    #[gpui_kit::test]
    fn a_held_enter_stays_where_it_was_pressed(cx: &mut TestAppContext) {
        let (window, entered, _) = line(false, cx);
        for _ in 0..3 {
            act(window, cx, enter_down);
        }
        assert_eq!(entered.get(), 3);
    }

    #[gpui_kit::test]
    fn the_enter_that_closed_a_dialog_does_not_reach_what_is_behind(cx: &mut TestAppContext) {
        let (window, entered) = closed(cx);
        act(window, cx, enter_down);
        faded(window, cx);
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(500));
            act(window, cx, enter_down);
        }
        assert_eq!(entered.get(), 0);

        act(window, cx, enter_up);
        act(window, cx, enter_down);
        assert_eq!(entered.get(), 1);
    }

    #[gpui_kit::test]
    fn a_release_nobody_saw_costs_no_enter(cx: &mut TestAppContext) {
        // Released while nothing has the focus, then a command is typed.
        let (window, entered) = closed(cx);
        act(window, cx, enter_up);
        faded(window, cx);
        act(window, cx, |w, cx| {
            w.press("l", cx);
            w.press("enter", cx);
        });
        assert_eq!(entered.get(), 1);

        // Or nothing is typed.
        let (window, entered) = closed(cx);
        act(window, cx, enter_up);
        cx.executor().advance_clock(Duration::from_secs(2));
        act(window, cx, |w, cx| w.press("enter", cx));
        assert_eq!(entered.get(), 1);
    }

    #[gpui_kit::test]
    fn the_enter_that_opened_a_question_does_not_answer_it(cx: &mut TestAppContext) {
        let (window, entered, answered) = line(true, cx);
        act(window, cx, |w, cx| {
            enter_down(w, cx);
            enter_down(w, cx);
        });
        act(window, cx, enter_down);
        act(window, cx, enter_up);
        assert!(is_open(window, cx));
        assert_eq!((entered.get(), answered.get()), (1, 0));
        assert!(focused("cancel", window, cx));
    }
}
