use carapace_core::ssh::{InteractiveAnswers, InteractivePrompt, InteractiveReason};

use super::*;
use crate::connect::prompts::{HopContext, interactive_refusal};
use crate::connect::{InteractiveQuestion, ask_interactive};

fn prompt(text: &str, echo: bool) -> InteractivePrompt {
    InteractivePrompt {
        text: text.into(),
        echo,
    }
}

fn questions(prompts: Vec<InteractivePrompt>) -> InteractiveQuestion {
    InteractiveQuestion {
        subject: "me@example.test:2222".into(),
        reason: None,
        name: "PAM".into(),
        instructions: "Enter the code of your token.".into(),
        prompts,
    }
}

fn ask_them(
    question: InteractiveQuestion,
    handle: AnyWindowHandle,
    cx: &mut TestAppContext,
) -> Pending<InteractiveAnswers> {
    open(handle, cx, |w, cx| ask_interactive(question, None, w, cx))
}

fn answered(pending: &mut Pending<InteractiveAnswers>) -> Option<Option<Vec<String>>> {
    let answers = pending.answer.try_recv().unwrap()?;
    Some(answers.map(|a| a.iter().map(|s| s.expose_secret().to_owned()).collect()))
}

#[gpui_kit::test]
async fn enter_goes_through_the_questions_and_submits_the_last(cx: &mut TestAppContext) {
    let handle = window(cx);
    let two = questions(vec![prompt("Password:", false), prompt("Code:", true)]);
    let mut pending = ask_them(two, handle, cx);
    act(handle, cx, |w, cx| {
        w.input("pw", cx);
        w.press("enter", cx);
    });
    assert_eq!(answered(&mut pending), None);
    assert!(shown(handle, cx, "dialog"));
    act(handle, cx, |w, cx| {
        w.input("123", cx);
        w.press("enter", cx);
    });
    settled(handle, cx).await;
    assert_eq!(
        answered(&mut pending),
        Some(Some(vec!["pw".into(), "123".into()]))
    );
}

#[gpui_kit::test]
async fn an_empty_answer_can_be_sent(cx: &mut TestAppContext) {
    let handle = window(cx);
    let mut pending = ask_them(questions(vec![prompt("", true)]), handle, cx);
    act(handle, cx, |w, cx| w.click("interactive-submit", cx));
    settled(handle, cx).await;
    assert_eq!(answered(&mut pending), Some(Some(vec![String::new()])));
}

#[gpui_kit::test]
async fn questions_closed_without_an_answer_are_cancelled(cx: &mut TestAppContext) {
    let handle = window(cx);
    let one = || questions(vec![prompt("Code:", false)]);
    let mut pending = ask_them(one(), handle, cx);
    act(handle, cx, |w, cx| {
        w.input("12", cx);
        w.press("escape", cx);
    });
    settled(handle, cx).await;
    assert_eq!(answered(&mut pending), Some(None));

    let mut pending = ask_them(one(), handle, cx);
    act(handle, cx, |w, cx| w.click("interactive-cancel", cx));
    settled(handle, cx).await;
    assert_eq!(answered(&mut pending), Some(None));

    // The connect ended on its own.
    drop(ask_them(one(), handle, cx));
    settled(handle, cx).await;
}

#[gpui_kit::test]
async fn an_answer_is_shown_only_when_the_server_allows_it(cx: &mut TestAppContext) {
    let handle = window(cx);
    let two = questions(vec![prompt("Password:", false), prompt("Code:", true)]);
    let _pending = ask_them(two, handle, cx);
    act(handle, cx, |w, cx| {
        w.input("hidden-1", cx);
        w.press("enter", cx);
        w.input("shown-2", cx);
        w.render_frame(cx);
        assert_ne!(w.find("interactive-answer-0").value(), Some("hidden-1"));
        assert_eq!(w.find("interactive-answer-1").value(), Some("shown-2"));
    });
}

#[gpui_kit::test]
async fn the_dialog_names_the_hop_and_the_refusal(cx: &mut TestAppContext) {
    let handle = window(cx);
    let hop = HopContext {
        place: carapace_core::resolve::Place {
            name: "bastion".into(),
            n: 1,
            total: 2,
        },
        target: "db".into(),
        previous: None,
    };
    let refused = InteractiveQuestion {
        reason: Some(InteractiveReason::AnswerRefused),
        ..questions(vec![prompt("Code:", false)])
    };
    let _pending = open(handle, cx, |w, cx| {
        ask_interactive(refused, Some(&hop), w, cx)
    });
    assert!(shown(handle, cx, "interactive-refusal"));
    act(handle, cx, |w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("interactive-hop").value(), Some(&*hop.line()));
        assert_eq!(w.find("interactive-answer-0").label(), Some("Code:"));
    });
}

#[test]
fn an_accepted_first_step_is_no_refusal() {
    use InteractiveReason::*;
    assert_eq!(interactive_refusal(MoreNeeded), None);
    for refused in [PasswordRefused, KeyRefused, AnswerRefused] {
        assert!(interactive_refusal(refused).is_some());
    }
}

/// The most text the core lets through: the buttons stay in the window.
#[gpui_kit::test]
async fn long_questions_keep_the_buttons_in_reach(cx: &mut TestAppContext) {
    let handle = window(cx);
    let long = InteractiveQuestion {
        name: "n".repeat(80),
        instructions: ["w".repeat(49).as_str(); 20].join("\n"),
        reason: Some(InteractiveReason::AnswerRefused),
        prompts: (0..8).map(|_| prompt(&"p".repeat(1000), false)).collect(),
        ..questions(vec![])
    };
    let mut pending = ask_them(long, handle, cx);
    act(handle, cx, |w, cx| {
        w.render_frame(cx);
        let window = w.viewport_size();
        let button = w.find("interactive-submit").bounds();
        assert!(button.bottom() <= window.height && button.right() <= window.width);
        w.click("interactive-submit", cx);
    });
    settled(handle, cx).await;
    assert_eq!(answered(&mut pending).flatten().map(|a| a.len()), Some(8));
}
