//! Authentication of a connection whose host key was accepted: the host's own method, then
//! keyboard-interactive (RFC 4256) when the server offers it and wants something else or more.
//! What the server says is shown to the user, so it is cleaned and capped here.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse as Reply, Prompt};
use russh::{MethodKind, MethodSet};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use tokio::sync::oneshot;
use tokio::time::timeout;
use uuid::Uuid;

use super::{
    ClientHandler, ConnectEvent, Credentials, Emit, InPrompt, Shared, SshError, Target,
    try_configured,
};

/// Prompts of one round; OpenSSH and the PAM modules in use send one or two.
pub(super) const MAX_PROMPTS: usize = 8;
/// Rounds of one connect, the ones without prompts included.
pub(super) const MAX_ROUNDS: usize = 20;
/// Times the user may answer again after a refusal, as in OpenSSH (`NumberOfPasswordPrompts`).
const MAX_TRIES: usize = 3;
/// Methods run one after the other; servers ask for two or three.
const MAX_STEPS: usize = 6;

const NAME_CHARS: usize = 80;
/// Some modules put a menu in the prompt itself, one line per device.
const TEXT_CHARS: usize = 1000;
const TEXT_LINES: usize = 20;

/// Why the server asks, when there is something to say about what came before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InteractiveReason {
    PasswordRefused,
    KeyRefused,
    /// The first step was accepted; the server wants another one.
    MoreNeeded,
    /// The last answers of the user were refused.
    AnswerRefused,
}

/// One question of the server, cleaned. `text` can be empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractivePrompt {
    pub text: String,
    pub echo: bool,
}

/// One answer per prompt, in order; `None` cancels the connect.
pub type InteractiveAnswers = Option<Vec<SecretString>>;

pub(super) type PendingAnswers = Arc<Mutex<HashMap<String, oneshot::Sender<InteractiveAnswers>>>>;

/// What became of the host's password. A saved one is deleted, and a typed one stored, on this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum PasswordUse {
    #[default]
    Unused,
    Accepted,
    /// By the password method: it is wrong.
    Refused,
    /// As the answer to a prompt, which may have been about something else.
    RefusedInPrompt,
}

/// What a caller of `open` needs to know about the authentication, failed ones included.
#[derive(Debug, Default)]
pub(super) struct Seen {
    pub password: PasswordUse,
    /// The user answered prompts: the connection cannot be made again without them.
    pub asked: bool,
    /// The server waits for answers that will not come. russh reads nothing else until then, a
    /// disconnect included.
    pub unanswered: bool,
}

/// How far one method got.
pub(super) enum Step {
    Done,
    Refused(MethodSet),
    /// Accepted, and the server wants one of these too.
    Partial(MethodSet),
}

impl From<AuthResult> for Step {
    fn from(result: AuthResult) -> Self {
        match result {
            AuthResult::Success => Self::Done,
            AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            } => Self::Partial(remaining_methods),
            AuthResult::Failure {
                remaining_methods, ..
            } => Self::Refused(remaining_methods),
        }
    }
}

/// Reaches the user with the server's questions.
pub(super) struct Asker<'a> {
    pub target: &'a Target,
    pub emit: &'a Emit,
    pub pending: &'a PendingAnswers,
    pub shared: &'a Arc<Shared>,
    pub timeout: Duration,
    /// `false` for an extra connection: nobody is there to answer.
    pub allowed: bool,
}

struct PendingGuard<'a> {
    pending: &'a PendingAnswers,
    id: String,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.pending.lock() {
            map.remove(&self.id);
        }
    }
}

impl Asker<'_> {
    async fn ask(
        &self,
        reason: Option<InteractiveReason>,
        name: &str,
        instructions: &str,
        prompts: &[Prompt],
    ) -> Result<Vec<SecretString>, SshError> {
        if !self.allowed {
            return Err(SshError::SecretRequired);
        }
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .map_err(|_| SshError::Io)?
            .insert(request_id.clone(), tx);
        let _guard = PendingGuard {
            pending: self.pending,
            id: request_id.clone(),
        };
        self.shared.in_prompt.store(true, Ordering::SeqCst);
        let _in_prompt = InPrompt {
            shared: self.shared.clone(),
            since: Instant::now(),
        };
        (self.emit)(ConnectEvent::Interactive {
            request_id,
            hostname: self.target.hostname.clone(),
            port: self.target.port,
            username: self.target.username.clone(),
            reason,
            name: clean(name, NAME_CHARS, 1),
            instructions: clean(instructions, TEXT_CHARS, TEXT_LINES),
            prompts: prompts
                .iter()
                .map(|p| InteractivePrompt {
                    text: clean(&p.prompt, TEXT_CHARS, TEXT_LINES),
                    echo: p.echo,
                })
                .collect(),
        });
        match timeout(self.timeout, rx).await {
            Ok(Ok(Some(answers))) if answers.len() == prompts.len() => Ok(answers),
            Ok(_) => Err(SshError::Cancelled),
            Err(_) => Err(SshError::Timeout),
        }
    }
}

/// Characters that show nothing or reorder the text around them.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

/// Server text made safe to show: line breaks kept (as spaces when `max_lines` is 1), other
/// control and invisible characters removed, at most `max_chars` characters and `max_lines`
/// lines, with an ellipsis where it was cut.
fn clean(text: &str, max_chars: usize, max_lines: usize) -> String {
    let mut out = String::new();
    let (mut chars, mut lines, mut breaks) = (0, 1, 0);
    let mut spaces = String::new();
    for c in text.chars() {
        let c = match c {
            '\n' | '\u{2028}' | '\u{2029}' if max_lines > 1 => {
                breaks += 1;
                spaces.clear();
                continue;
            }
            '\n' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            c if invisible(c) => continue,
            c => c,
        };
        if c.is_whitespace() {
            // Kept back: spaces at the end of a line are dropped.
            if chars + spaces.chars().count() < max_chars {
                spaces.push(c);
            }
            continue;
        }
        if breaks > 0 && !out.is_empty() {
            // One blank line at most between two others.
            let n = breaks.min(2);
            lines += n;
            if lines > max_lines {
                out.push('…');
                return out;
            }
            out.extend(std::iter::repeat_n('\n', n));
            chars += n;
        } else if out.is_empty() {
            spaces.clear();
        }
        breaks = 0;
        chars += spaces.chars().count() + 1;
        if chars > max_chars {
            out.push('…');
            return out;
        }
        out.push_str(&spaces);
        spaces.clear();
        out.push(c);
    }
    out
}

fn refused() -> SshError {
    SshError::AuthFailed(crate::text!(
        "errors.ssh.authRefused",
        "authentication was refused by the server"
    ))
}

fn answers_refused() -> SshError {
    SshError::Interactive(crate::text!(
        "errors.ssh.interactiveRefused",
        "the server refused the answers"
    ))
}

fn too_many_questions() -> SshError {
    SshError::Interactive(crate::text!(
        "errors.ssh.interactiveTooLong",
        "the server asked too many questions"
    ))
}

fn more_not_supported() -> SshError {
    SshError::Interactive(crate::text!(
        "errors.ssh.moreNotSupported",
        "the server accepted the first step, then asked for a method this host is not set up for"
    ))
}

/// Whether the host's own method is still to be run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Own {
    Waiting,
    Refused,
    Accepted,
}

/// How a keyboard-interactive exchange ended.
enum Exchange {
    Done,
    Partial(MethodSet),
    /// `by_user`: the user had answered, not only the host's password.
    Refused {
        by_user: bool,
    },
}

/// `limit` bounds the host's own method. A keyboard-interactive reply can wait for something the
/// user does elsewhere, such as approving a sign-in on a phone: it gets the time of a prompt.
pub(super) async fn authenticate(
    handle: &mut Handle<ClientHandler>,
    credentials: &Credentials,
    asker: &Asker<'_>,
    limit: Duration,
    seen: &mut Seen,
) -> Result<(), SshError> {
    let username = asker.target.username.as_str();
    let (method, own_refused) = match credentials {
        Credentials::Password(_) => (MethodKind::Password, InteractiveReason::PasswordRefused),
        _ => (MethodKind::PublicKey, InteractiveReason::KeyRefused),
    };
    // Asked first for a password: one the server does not take by this method is not refused, and
    // can answer its prompt instead.
    let mut offered = match credentials {
        Credentials::Password(_) => match limited(limit, handle.authenticate_none(username)).await?
        {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure {
                remaining_methods, ..
            } => Some(remaining_methods),
        },
        _ => None,
    };
    let mut own = Own::Waiting;
    let mut reason = None;
    let mut rounds = 0;
    for _ in 0..MAX_STEPS {
        let has = |m: MethodKind| offered.as_ref().is_some_and(|o| o.contains(&m));
        let interactive = has(MethodKind::KeyboardInteractive);
        if own == Own::Waiting && (has(method) || !interactive) {
            let step = timeout(limit, try_configured(handle, username, credentials))
                .await
                .map_err(|_| SshError::Timeout)??;
            let is_password = method == MethodKind::Password;
            let (left, failure) = match step {
                Step::Done => {
                    if is_password {
                        seen.password = PasswordUse::Accepted;
                    }
                    return Ok(());
                }
                Step::Partial(left) => {
                    own = Own::Accepted;
                    reason = Some(InteractiveReason::MoreNeeded);
                    if is_password {
                        seen.password = PasswordUse::Accepted;
                    }
                    (left, more_not_supported())
                }
                Step::Refused(left) => {
                    if is_password {
                        seen.password = PasswordUse::Refused;
                    }
                    // A key can be wanted after keyboard-interactive only.
                    if is_password || left.contains(&method) {
                        own = Own::Refused;
                        reason = Some(own_refused);
                    }
                    (left, refused())
                }
            };
            if !left.contains(&MethodKind::KeyboardInteractive) {
                return Err(failure);
            }
            offered = Some(left);
            continue;
        }
        if !interactive {
            return Err(more_not_supported());
        }
        let password = match credentials {
            Credentials::Password(p)
                if own == Own::Waiting && seen.password == PasswordUse::Unused =>
            {
                Some(p)
            }
            _ => None,
        };
        match exchange(handle, asker, password, reason, &mut rounds, seen).await? {
            Exchange::Done => return Ok(()),
            Exchange::Partial(left) => {
                offered = Some(left);
                reason = Some(InteractiveReason::MoreNeeded);
            }
            Exchange::Refused { by_user: true } => return Err(answers_refused()),
            Exchange::Refused { by_user: false } => return Err(refused()),
        }
    }
    Err(too_many_questions())
}

/// Runs keyboard-interactive until the server accepts, refuses for good or wants another method.
/// `password` answers the first round that is a single masked prompt, once.
async fn exchange(
    handle: &mut Handle<ClientHandler>,
    asker: &Asker<'_>,
    mut password: Option<&SecretString>,
    mut reason: Option<InteractiveReason>,
    rounds: &mut usize,
    seen: &mut Seen,
) -> Result<Exchange, SshError> {
    let username = asker.target.username.as_str();
    let mut tries = 0;
    loop {
        let (mut by_user, mut by_password) = (false, false);
        let mut reply = limited(
            asker.timeout,
            handle.authenticate_keyboard_interactive_start(username, None),
        )
        .await?;
        let left = loop {
            let (name, instructions, prompts) = match reply {
                Reply::Success => {
                    if by_password {
                        seen.password = PasswordUse::Accepted;
                    }
                    return Ok(Exchange::Done);
                }
                Reply::Failure {
                    remaining_methods,
                    partial_success: true,
                } => {
                    if by_password {
                        seen.password = PasswordUse::Accepted;
                    }
                    return Ok(Exchange::Partial(remaining_methods));
                }
                Reply::Failure {
                    remaining_methods, ..
                } => break remaining_methods,
                Reply::InfoRequest {
                    name,
                    instructions,
                    prompts,
                } => (name, instructions, prompts),
            };
            *rounds += 1;
            if *rounds > MAX_ROUNDS || prompts.len() > MAX_PROMPTS {
                seen.unanswered = true;
                return Err(too_many_questions());
            }
            let masked = matches!(prompts.as_slice(), [only] if !only.echo);
            let answers = if prompts.is_empty() {
                Vec::new()
            } else if masked && let Some(password) = password.take() {
                by_password = true;
                vec![password.clone()]
            } else {
                by_user = true;
                seen.asked = true;
                let asked = asker
                    .ask(reason.take(), &name, &instructions, &prompts)
                    .await;
                asked.inspect_err(|_| seen.unanswered = true)?
            };
            // russh takes plain strings.
            let answers = answers
                .iter()
                .map(|a| a.expose_secret().to_owned())
                .collect();
            reply = limited(
                asker.timeout,
                handle.authenticate_keyboard_interactive_respond(answers),
            )
            .await?;
        };
        if by_password {
            seen.password = PasswordUse::RefusedInPrompt;
        }
        tries += usize::from(by_user);
        let again = left.contains(&MethodKind::KeyboardInteractive) && tries < MAX_TRIES;
        if !again || !(by_user || by_password) {
            return Ok(Exchange::Refused { by_user: tries > 0 });
        }
        reason = Some(if by_user {
            InteractiveReason::AnswerRefused
        } else {
            InteractiveReason::PasswordRefused
        });
    }
}

async fn limited<T>(
    limit: Duration,
    call: impl Future<Output = Result<T, russh::Error>>,
) -> Result<T, SshError> {
    timeout(limit, call)
        .await
        .map_err(|_| SshError::Timeout)?
        .map_err(|_| SshError::Network)
}

#[cfg(test)]
mod tests {
    use super::clean;

    fn text(s: &str) -> String {
        clean(s, 1000, 20)
    }

    #[test]
    fn a_menu_keeps_its_lines_and_indents() {
        let menu = "Duo login for me\r\n\r\nPick one:\n\n 1. Push to XXX-1234  \n 2. Call\n\nOption (1-2): ";
        assert_eq!(
            text(menu),
            "Duo login for me\n\nPick one:\n\n 1. Push to XXX-1234\n 2. Call\n\nOption (1-2):"
        );
        assert_eq!(text("a\n\n\n\n\nb"), "a\n\nb");
        assert_eq!(text(" \n\t \r\n"), "");
    }

    #[test]
    fn control_and_invisible_characters_are_removed() {
        assert_eq!(
            text("\u{1b}[31mPass\0wo\u{7}rd\u{9b}:\u{8}"),
            "[31mPassword:"
        );
        assert_eq!(
            text("a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{e0041}"),
            "abcde"
        );
        assert_eq!(text("a\tb"), "a b");
        assert_eq!(clean("two\nlines\u{2028}here", 80, 1), "two lines here");
        assert_eq!(
            text("Clé à usage unique : 验证码"),
            "Clé à usage unique : 验证码"
        );
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        assert_eq!(clean("abcdef", 6, 1), "abcdef");
        assert_eq!(clean("abcdefg", 6, 1), "abcdef…");
        assert_eq!(clean("a\nb\nc", 80, 2), "a\nb…");
        let spaces = format!("a{}b", " ".repeat(5000));
        assert!(text(&spaces).chars().count() <= 1001);
        assert!(text(&"\nx".repeat(5000)).lines().count() <= 20);
    }
}
