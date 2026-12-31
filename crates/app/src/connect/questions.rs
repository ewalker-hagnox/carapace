//! What the core and the server ask during one connect or test: answered in dialogs that wait
//! for their turn, so that none takes the keys of a user busy with something else.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use carapace_core::ssh::{ConnectEvent, InteractiveAnswers, SshManager};
use futures::FutureExt as _;
use futures::future::{LocalBoxFuture, pending};
use futures::stream::FuturesUnordered;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AsyncWindowContext, Global, Subscription, Window};

use super::dialogs::{self, CloseOnDrop, HostKeyQuestion, InteractiveQuestion, SecretAsk};
use super::prompts::HopContext;
use crate::i18n::tf;
use crate::ui::notice;

/// Without a key for that long, the user is not typing any more.
const PAUSE: Duration = Duration::from_secs(1);
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// A server that takes longer to reply gets a dialog that says so, with a Cancel button.
const SLOW: Duration = Duration::from_secs(1);
/// What the server said is read once shown for that long.
const READ: Duration = Duration::from_secs(3);
/// A question that soon after an answer is the rest of the same exchange.
const FOLLOW_UP: Duration = Duration::from_secs(5);

/// The connect dialogs of all windows. Each dialog holds the other end until it is gone.
#[derive(Default)]
struct Shown {
    prompts: Vec<Weak<()>>,
    waits: Vec<(AnyWindowHandle, Weak<()>)>,
    /// Dialogs that wait for a connect themselves.
    callers: Vec<(AnyWindowHandle, Weak<()>)>,
}

impl Global for Shown {}

fn in_window(list: &mut Vec<(AnyWindowHandle, Weak<()>)>, window: AnyWindowHandle) -> bool {
    list.retain(|(_, mark)| mark.strong_count() > 0);
    list.iter().any(|(at, _)| *at == window)
}

/// Kept by a dialog that takes an answer.
pub(super) fn prompt_shown(cx: &mut App) -> Rc<()> {
    let mark = Rc::new(());
    let shown = cx.default_global::<Shown>();
    shown.prompts.push(Rc::downgrade(&mark));
    mark
}

/// Held while the dialog open in `window` waits for a connect, such as the one that deploys a
/// key: the prompts of the connect open over it instead of after it.
#[must_use]
pub fn dialog_waits(window: AnyWindowHandle, cx: &mut App) -> Rc<()> {
    let mark = Rc::new(());
    let shown = cx.default_global::<Shown>();
    shown.callers.push((window, Rc::downgrade(&mark)));
    mark
}

/// The last key pressed in any window, and how many there were.
#[derive(Default)]
struct Keys {
    pressed: u64,
    last: Option<Instant>,
    watch: Option<Subscription>,
}

impl Global for Keys {}

/// Notes when keys are pressed from now on.
pub(super) fn watch_keys(cx: &mut App) {
    if cx.default_global::<Keys>().watch.is_some() {
        return;
    }
    // Ahead of the views that handle keys themselves, such as the terminal.
    let watch = cx.intercept_keystrokes(|_, _, cx| {
        let now = cx.background_executor().now();
        let keys = cx.default_global::<Keys>();
        keys.pressed += 1;
        keys.last = Some(now);
    });
    cx.default_global::<Keys>().watch = Some(watch);
}

/// Tells when a dialog can open: no other one is open and nobody is typing. One for all the hosts
/// of a route, so that the keys pressed during one of them count for the next.
#[derive(Clone)]
pub struct Turn {
    /// When the user last answered a prompt of this connect, and the keys pressed until then.
    answered: Rc<Cell<Option<(Instant, u64)>>>,
    /// The wait dialog of this connect.
    wait: Rc<RefCell<Weak<()>>>,
}

impl Turn {
    pub fn new(_: &mut Window, cx: &mut App) -> Self {
        watch_keys(cx);
        Self {
            answered: Rc::default(),
            wait: Rc::default(),
        }
    }

    /// The user just answered a prompt of this connect: the keys were for it.
    pub fn answered(&self, cx: &mut AsyncWindowContext) {
        let now = cx.background_executor().now();
        let pressed = cx.update(|_, cx| cx.default_global::<Keys>().pressed);
        self.answered
            .set(pressed.ok().map(|pressed| (now, pressed)));
    }

    /// Whether the user may be busy with something else when a prompt opens now: always, unless
    /// it takes the place of one they just answered.
    pub fn unexpected(&self, cx: &mut App) -> bool {
        let now = cx.background_executor().now();
        let keys = cx.default_global::<Keys>();
        !(self.answered.get()).is_some_and(|(at, pressed)| {
            pressed == keys.pressed && now.duration_since(at) < FOLLOW_UP
        })
    }

    fn typing(&self, cx: &mut App) -> bool {
        let now = cx.background_executor().now();
        let keys = cx.default_global::<Keys>();
        // The keys of the last answer were for its prompt.
        let own = (self.answered.get()).is_some_and(|(_, pressed)| pressed == keys.pressed);
        !own && (keys.last).is_some_and(|at| now.duration_since(at) < PAUSE)
    }

    fn wait_shown(&self, window: &Window, cx: &mut App) -> Rc<()> {
        let mark = Rc::new(());
        *self.wait.borrow_mut() = Rc::downgrade(&mark);
        let shown = cx.default_global::<Shown>();
        shown
            .waits
            .push((window.window_handle(), Rc::downgrade(&mark)));
        mark
    }

    /// A question can open over a wait dialog, which can stay for minutes and takes no answer;
    /// `for_wait`, another one of those cannot.
    fn blocked(&self, for_wait: bool, window: &mut Window, cx: &mut App) -> bool {
        let typing = self.typing(cx);
        let here = window.window_handle();
        let shown = cx.default_global::<Shown>();
        shown.prompts.retain(|mark| mark.strong_count() > 0);
        let waiting = in_window(&mut shown.waits, here);
        let open_over = in_window(&mut shown.callers, here) || waiting;
        let own = self.wait.borrow();
        let other_wait = shown.waits.iter().any(|(_, mark)| !mark.ptr_eq(&own));
        typing
            || !shown.prompts.is_empty()
            || (for_wait && other_wait)
            || (!open_over && window.has_active_dialog(cx))
    }

    /// Resolves once a prompt can open.
    pub fn comes(&self, cx: &AsyncWindowContext) -> impl Future<Output = ()> + use<> {
        self.free(false, cx)
    }

    fn free(&self, for_wait: bool, cx: &AsyncWindowContext) -> impl Future<Output = ()> + use<> {
        let (turn, mut cx) = (self.clone(), cx.clone());
        async move {
            while cx
                .update(|window, cx| turn.blocked(for_wait, window, cx))
                .unwrap_or(false)
            {
                cx.background_executor().timer(LOOK_AGAIN).await;
            }
        }
    }
}

enum Question {
    HostKey(String, HostKeyQuestion),
    Interactive(String, InteractiveQuestion),
}

/// Something to do next, out of [`Questions::next`].
pub struct Act(Todo);

enum Todo {
    Ask(Question),
    HostKey(String, bool),
    Answers(String, InteractiveAnswers),
    /// Show that the server is awaited, if it still is in the same step.
    Wait(u64),
    GiveUp,
}

/// What [`Questions::act`] did, where it matters to the connect.
#[derive(Debug, PartialEq, Eq)]
pub enum Acted {
    Other,
    HostKeyAccepted,
    /// The user cancelled while the server was awaited.
    GaveUp,
}

pub struct Questions {
    ssh: Arc<SshManager>,
    hop: Option<HopContext>,
    for_test: bool,
    turn: Turn,
    acts: FuturesUnordered<LocalBoxFuture<'static, Todo>>,
    /// Closed with the attempt: a prompt the core stopped waiting for has nothing to answer.
    open: Vec<CloseOnDrop>,
    wait: Option<(CloseOnDrop, Instant)>,
    /// `user@host:port` of the server asking.
    subject: String,
    /// What the server said since its last question.
    said: Vec<String>,
    step: u64,
}

impl Questions {
    /// `asking`: the credential prompt whose secret is being tried. Its Cancel ends the attempt.
    pub fn new(
        ssh: Arc<SshManager>,
        hop: Option<&HopContext>,
        for_test: bool,
        turn: &Turn,
        asking: Option<&SecretAsk>,
    ) -> Self {
        let acts: FuturesUnordered<LocalBoxFuture<'static, Todo>> = FuturesUnordered::new();
        if let Some(ask) = asking {
            let given_up = ask.given_up();
            acts.push(async move { give_up(given_up.await.is_ok()).await }.boxed_local());
        }
        Self {
            ssh,
            hop: hop.cloned(),
            for_test,
            turn: turn.clone(),
            acts,
            open: Vec::new(),
            wait: None,
            subject: String::new(),
            said: Vec::new(),
            step: 0,
        }
    }

    /// For a `select`: never resolves while there is nothing to do.
    pub async fn next(&mut self) -> Act {
        use futures::StreamExt as _;
        match self.acts.next().await {
            Some(todo) => Act(todo),
            None => pending().await,
        }
    }

    fn when_free(&mut self, todo: Todo, after: Duration, cx: &AsyncWindowContext) {
        let turn = self.turn.free(matches!(todo, Todo::Wait(_)), cx);
        let wait = cx.background_executor().timer(after);
        self.acts.push(
            async move {
                if !after.is_zero() {
                    wait.await;
                }
                turn.await;
                todo
            }
            .boxed_local(),
        );
    }

    /// Takes the events that ask or tell the user something; the others come back.
    pub fn event(
        &mut self,
        event: ConnectEvent,
        asking: &mut Option<SecretAsk>,
        cx: &mut AsyncWindowContext,
    ) -> Option<ConnectEvent> {
        let question = match event {
            ConnectEvent::HostKeyPrompt {
                request_id,
                hostname,
                port,
                algorithm,
                fingerprint,
                ..
            } => Question::HostKey(
                request_id,
                HostKeyQuestion {
                    hostname,
                    port,
                    algorithm,
                    fingerprint,
                },
            ),
            ConnectEvent::Interactive {
                request_id,
                hostname,
                port,
                username,
                reason,
                name,
                instructions,
                prompts,
            } => {
                self.step += 1;
                self.wait = None;
                Question::Interactive(
                    request_id,
                    InteractiveQuestion {
                        subject: format!("{username}@{hostname}:{port}"),
                        reason,
                        said: std::mem::take(&mut self.said),
                        name,
                        instructions,
                        prompts,
                    },
                )
            }
            ConnectEvent::InteractiveStarted {
                hostname,
                port,
                username,
            } => {
                self.subject = format!("{username}@{hostname}:{port}");
                self.step += 1;
                self.when_free(Todo::Wait(self.step), SLOW, cx);
                return None;
            }
            ConnectEvent::InteractiveNotice { name, instructions } => {
                let lines = [name, instructions];
                self.said.push(lines.iter().filter(|l| !l.is_empty()).fold(
                    String::new(),
                    |text, line| {
                        if text.is_empty() {
                            line.clone()
                        } else {
                            format!("{text}\n{line}")
                        }
                    },
                ));
                self.step += 1;
                if asking.is_some() {
                    self.show_wait(asking, cx);
                } else {
                    self.when_free(Todo::Wait(self.step), Duration::ZERO, cx);
                }
                return None;
            }
            other => return Some(other),
        };
        if asking.is_some() {
            // It takes the place of the prompt the user just answered.
            self.ask(question, asking, cx);
        } else {
            self.when_free(Todo::Ask(question), Duration::ZERO, cx);
        }
        None
    }

    pub fn act(
        &mut self,
        Act(todo): Act,
        asking: &mut Option<SecretAsk>,
        cx: &mut AsyncWindowContext,
    ) -> Acted {
        match todo {
            Todo::Ask(question) => self.ask(question, asking, cx),
            Todo::HostKey(id, accept) => {
                self.turn.answered(cx);
                // A request already gone (timed out) fails the connect by itself.
                let _ = self.ssh.answer_host_key(&id, accept);
                if accept {
                    return Acted::HostKeyAccepted;
                }
            }
            Todo::Answers(id, answers) => {
                self.turn.answered(cx);
                let _ = self.ssh.answer_interactive(&id, answers);
            }
            Todo::Wait(step) if step == self.step => {
                // The credential prompt already shows that its secret is being tried.
                if asking.is_none() || !self.said.is_empty() {
                    self.show_wait(asking, cx);
                }
            }
            Todo::Wait(_) => {}
            Todo::GiveUp => return Acted::GaveUp,
        }
        Acted::Other
    }

    fn ask(
        &mut self,
        question: Question,
        asking: &mut Option<SecretAsk>,
        cx: &mut AsyncWindowContext,
    ) {
        let hop = self.hop.clone();
        let (hop, for_test) = (hop.as_ref(), self.for_test);
        match question {
            Question::HostKey(id, question) => {
                let turn = self.turn.clone();
                let asked = cx.update(|window, cx| {
                    let unexpected = turn.unexpected(cx);
                    if for_test {
                        dialogs::ask_test_host_key(question, hop, unexpected, window, cx)
                    } else {
                        dialogs::ask_host_key(question, hop, unexpected, window, cx)
                    }
                });
                let Ok(shown) = asked else {
                    let _ = self.ssh.answer_host_key(&id, false);
                    return;
                };
                self.open.push(shown.close);
                self.acts.push(
                    async move { Todo::HostKey(id, shown.answer.await == Ok(true)) }.boxed_local(),
                );
            }
            Question::Interactive(id, question) => {
                let turn = self.turn.clone();
                let asked = cx.update(|window, cx| {
                    let replaced = asking.take().map(|ask| ask.close(window, cx)).is_some();
                    let unexpected = !replaced && turn.unexpected(cx);
                    dialogs::ask_interactive(question, hop, unexpected, window, cx)
                });
                let Ok(shown) = asked else {
                    let _ = self.ssh.answer_interactive(&id, None);
                    return;
                };
                self.open.push(shown.close);
                self.acts.push(
                    async move { Todo::Answers(id, shown.answer.await.ok().flatten()) }
                        .boxed_local(),
                );
            }
        }
    }

    fn show_wait(&mut self, asking: &mut Option<SecretAsk>, cx: &mut AsyncWindowContext) {
        self.wait = None;
        let (subject, said, hop) = (self.subject.clone(), self.said.clone(), self.hop.clone());
        let turn = self.turn.clone();
        let shown = cx.update(|window, cx| {
            if let Some(ask) = asking.take() {
                ask.close(window, cx);
            }
            let mark = turn.wait_shown(window, cx);
            dialogs::show_wait(subject, said, hop, mark, window, cx)
        });
        if let Ok(shown) = shown {
            self.wait = Some((shown.close, cx.background_executor().now()));
            self.acts
                .push(async move { give_up(shown.answer.await.is_ok()).await }.boxed_local());
        }
    }

    /// The attempt is over, not cancelled: what the server said last stays readable, such as a
    /// password about to expire or an account that is locked.
    pub fn finish(self, cx: &mut AsyncWindowContext) {
        let now = cx.background_executor().now();
        let read = (self.wait.as_ref()).is_some_and(|(_, at)| now.duration_since(*at) >= READ);
        if self.said.is_empty() || read {
            return;
        }
        let title = tf(
            "credentialDialog.interactive.said",
            "Message from {host}",
            &[("host", &self.subject)],
        );
        let note = notice::info(self.said.join("\n\n")).title(title);
        let _ = cx.update(|window, cx| window.push_notification(note, cx));
    }
}

/// A dialog closed by the connect itself gives nothing up.
async fn give_up(by_user: bool) -> Todo {
    if by_user {
        Todo::GiveUp
    } else {
        pending().await
    }
}
