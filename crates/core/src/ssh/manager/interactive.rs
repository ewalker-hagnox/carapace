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

use super::super::cut::Cutter;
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
/// Marks stacked on one character; Vietnamese or Hebrew use two or three.
const MARKS: usize = 3;
/// A reply slower than this may have waited for the user, on a phone for example.
const BY_HAND: Duration = Duration::from_secs(3);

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
    /// It is wrong: refused by the password method, or as the only answer to a prompt that asks
    /// for the password and nothing else.
    Refused,
    /// Sent without a clear answer: none came, or it was refused with other answers, any of which
    /// may be the wrong one, or after something else happened, such as an approval on a phone.
    Doubtful,
}

/// What a caller of `open` needs to know about the authentication, failed ones included.
#[derive(Debug, Default)]
pub(super) struct Seen {
    pub password: PasswordUse,
    /// The user answered prompts or had something to do elsewhere: the connection cannot be made
    /// again without them.
    pub asked: bool,
    /// The server waits for answers that will not come. russh reads nothing else until then, a
    /// disconnect included.
    pub unanswered: bool,
}

impl Seen {
    /// One that was accepted once stays right, whatever the server says of a later use.
    fn refused(&mut self, how: PasswordUse) {
        if self.password != PasswordUse::Accepted {
            self.password = how;
        }
    }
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
    pub wire: &'a Cutter,
    /// Of one prompt, and of all the time spent waiting for the server.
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
        let answered = tokio::select! {
            biased;
            answered = timeout(self.timeout, rx) => answered,
            () = self.wire.hung_up() => return Err(SshError::Network),
        };
        match answered {
            Ok(Ok(Some(answers))) if answers.len() == prompts.len() => Ok(answers),
            Ok(_) => Err(SshError::Cancelled),
            Err(_) => Err(SshError::Timeout),
        }
    }

    fn started(&self) {
        (self.emit)(ConnectEvent::InteractiveStarted {
            hostname: self.target.hostname.clone(),
            port: self.target.port,
            username: self.target.username.clone(),
        });
    }

    /// Shows what the server says without asking anything; `false` when it said nothing.
    fn notice(&self, name: &str, instructions: &str) -> bool {
        let name = clean(name, NAME_CHARS, 1);
        let instructions = clean(instructions, TEXT_CHARS, TEXT_LINES);
        let said = !name.is_empty() || !instructions.is_empty();
        if said {
            (self.emit)(ConnectEvent::InteractiveNotice { name, instructions });
        }
        said
    }
}

/// The time the server may take over all its replies, prompts apart: one that keeps the user
/// waiting round after round is given up.
struct Patience(Duration);

impl Patience {
    async fn wait<T>(
        &mut self,
        limit: Duration,
        call: impl Future<Output = Result<T, SshError>>,
    ) -> Result<T, SshError> {
        let started = Instant::now();
        let result = timeout(limit.min(self.0), call).await;
        self.0 = self.0.saturating_sub(started.elapsed());
        result.map_err(|_| SshError::Timeout)?
    }
}

/// By language: a prompt that is one of the first words, and nothing more, asks for the user's
/// password. The others change nothing to what is asked, next to a word of the same language: "su"
/// is Spanish for "your", and a command.
const PASSWORD: &[(&str, &str)] = &[
    ("password|passwd", "please|enter|type|your|the|for|user"),
    ("passwort|kennwort", "bitte|geben|sie|ihr|ein|für"),
    ("mot de passe", "veuillez|entrer|saisir|votre|le|pour"),
    ("contraseña", "introduzca|ingrese|su|la|para"),
    ("senha|palavra-passe", "digite|sua|a|para"),
    (
        "wachtwoord|lösenord|adgangskode|passord|salasana|hasło|heslo|jelszó|parola|пароль",
        "",
    ),
    ("密码|密碼|口令|パスワード|암호|비밀번호", ""),
];

/// Whether `text` asks for the password of `username`, and nothing else: "Password:",
/// "(me@db) Password:", "Password for me:". A word that is not known leaves it to the user: it
/// can make it a code or another password, in more ways than a list can hold.
fn asks_password(text: &str, username: &str) -> bool {
    let text = clean(text, TEXT_CHARS, TEXT_LINES).to_lowercase();
    let username = username.to_lowercase();
    let account = |word: &str| {
        word.strip_prefix(username.as_str())
            .is_some_and(|rest| matches!(rest, "'s" | "’s") || rest.starts_with('@'))
    };
    let mut words = Vec::new();
    let mut before = "";
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c| "()[]<>\"'`‘’“”«»:;,.?!：。（）".contains(c));
        let named = matches!(before, "for" | "user" | "für" | "pour" | "para") && word == username;
        if !(word.is_empty() || named || account(word)) {
            words.push(word);
        }
        before = word;
    }
    PASSWORD.iter().any(|(password, filler)| {
        let left: Vec<&str> = (words.iter().copied())
            .filter(|word| !filler.split('|').any(|w| w == *word))
            .collect();
        let left = left.join(" ");
        password.split('|').any(|w| w == left)
    })
}

/// Characters that show nothing or reorder the text around them.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{ffa0}' | '\u{1d173}'..='\u{1d17a}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// Marks drawn on the character before them, which pile up over the lines around.
fn mark(c: char) -> bool {
    use icu_properties::CodePointMapData;
    use icu_properties::props::GeneralCategory::{self, EnclosingMark, NonspacingMark};
    matches!(
        CodePointMapData::<GeneralCategory>::new().get(c),
        NonspacingMark | EnclosingMark
    )
}

/// Server text made safe to show: line breaks kept (as spaces when `max_lines` is 1), other
/// control and invisible characters removed, few marks on one character, at most
/// `max_chars` characters and `max_lines` lines, with an ellipsis where it was cut.
fn clean(text: &str, max_chars: usize, max_lines: usize) -> String {
    let mut out = String::new();
    let (mut chars, mut lines, mut breaks) = (0, 1, 0);
    let mut spaces = String::new();
    let mut marks = 0;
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
        marks = if mark(c) { marks + 1 } else { 0 };
        if marks > MARKS {
            continue;
        }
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

fn not_offered() -> SshError {
    SshError::Interactive(crate::text!(
        "errors.ssh.methodNotOffered",
        "the server does not accept a password; choose another authentication for this host"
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
/// user does elsewhere, such as approving a sign-in on a phone: it gets the time of a prompt, once
/// for the whole connect.
pub(super) async fn authenticate(
    handle: &mut Handle<ClientHandler>,
    credentials: &Credentials,
    asker: &Asker<'_>,
    limit: Duration,
    seen: &mut Seen,
) -> Result<(), SshError> {
    let username = asker.target.username.as_str();
    let mut patience = Patience(asker.timeout.max(limit));
    let is_password = matches!(credentials, Credentials::Password(_));
    let (method, own_refused) = if is_password {
        (MethodKind::Password, InteractiveReason::PasswordRefused)
    } else {
        (MethodKind::PublicKey, InteractiveReason::KeyRefused)
    };
    // Asked first for a password: one the server does not take by this method is not sent to it,
    // and can answer its prompt instead.
    let mut offered = None;
    if is_password {
        let none = network(handle.authenticate_none(username));
        match patience.wait(limit, none).await? {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure {
                remaining_methods, ..
            } => offered = Some(remaining_methods).filter(|m| !m.is_empty()),
        }
    }
    let mut own = Own::Waiting;
    let mut accepted = false;
    let mut reason = None;
    let mut rounds = 0;
    for _ in 0..MAX_STEPS {
        // Not known yet: only the method itself will tell.
        let has = |m: MethodKind| offered.as_ref().is_some_and(|o| o.contains(&m));
        if own == Own::Waiting && (offered.is_none() || has(method)) {
            if is_password {
                seen.refused(PasswordUse::Doubtful);
            }
            let step = try_configured(handle, username, credentials);
            let (left, failure) = match patience.wait(limit, step).await? {
                Step::Done => {
                    if is_password {
                        seen.password = PasswordUse::Accepted;
                    }
                    return Ok(());
                }
                Step::Partial(left) => {
                    own = Own::Accepted;
                    accepted = true;
                    reason = Some(InteractiveReason::MoreNeeded);
                    if is_password {
                        seen.password = PasswordUse::Accepted;
                    }
                    (left, more_not_supported())
                }
                Step::Refused(left) => {
                    if is_password {
                        seen.refused(PasswordUse::Refused);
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
        if !has(MethodKind::KeyboardInteractive) {
            return Err(if accepted {
                more_not_supported()
            } else {
                not_offered()
            });
        }
        let password = match credentials {
            Credentials::Password(p)
                if own == Own::Waiting && seen.password == PasswordUse::Unused =>
            {
                Some(p)
            }
            _ => None,
        };
        let mut exchange = Exchanging {
            handle,
            asker,
            patience: &mut patience,
            rounds: &mut rounds,
            seen,
        };
        match exchange.run(password, reason).await? {
            Exchange::Done => return Ok(()),
            Exchange::Partial(left) => {
                offered = Some(left);
                accepted = true;
                reason = Some(InteractiveReason::MoreNeeded);
            }
            Exchange::Refused { by_user: true } => return Err(answers_refused()),
            Exchange::Refused { by_user: false } => return Err(refused()),
        }
    }
    Err(too_many_questions())
}

/// What answered the rounds of one try.
#[derive(Default)]
struct Try {
    by_user: bool,
    /// The host's password.
    by_password: bool,
    /// More came after the host's password, or its reply took long: it may be right.
    more: bool,
    /// The user answered a prompt for a password, with the host's.
    repeated: bool,
    /// The same, with another one.
    corrected: bool,
}

struct Exchanging<'a, 'h> {
    handle: &'h mut Handle<ClientHandler>,
    asker: &'a Asker<'a>,
    patience: &'a mut Patience,
    rounds: &'a mut usize,
    seen: &'a mut Seen,
}

impl Exchanging<'_, '_> {
    /// Runs keyboard-interactive until the server accepts, refuses for good or wants another
    /// method. `own` answers the first round that is a single masked prompt for a password, once.
    async fn run(
        &mut self,
        own: Option<&SecretString>,
        mut reason: Option<InteractiveReason>,
    ) -> Result<Exchange, SshError> {
        let username = self.asker.target.username.as_str();
        let mut unused = own;
        let mut tries = 0;
        loop {
            let mut this = Try::default();
            // Anything the server says besides can make its prompt about something else.
            let mut other = false;
            self.asker.started();
            let sent = Instant::now();
            let start = self
                .handle
                .authenticate_keyboard_interactive_start(username, None);
            let mut reply = self
                .patience
                .wait(self.asker.timeout, network(start))
                .await?;
            // An approval on a phone can take the place of the questions.
            self.seen.asked |= sent.elapsed() > BY_HAND;
            let left = loop {
                let (name, instructions, prompts) = match reply {
                    Reply::Success => {
                        self.passed(&this);
                        return Ok(Exchange::Done);
                    }
                    Reply::Failure {
                        remaining_methods,
                        partial_success: true,
                    } => {
                        self.passed(&this);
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
                *self.rounds += 1;
                this.more |= this.by_password;
                if *self.rounds > MAX_ROUNDS || prompts.len() > MAX_PROMPTS {
                    self.seen.unanswered = true;
                    return Err(too_many_questions());
                }
                other |= [&name, &instructions].into_iter().any(|text| {
                    !clean(text, TEXT_CHARS, TEXT_LINES).is_empty()
                        && !asks_password(text, username)
                });
                let for_password = matches!(prompts.as_slice(),
                    [only] if !only.echo && !other && asks_password(&only.prompt, username));
                let answers = if prompts.is_empty() {
                    if self.asker.notice(&name, &instructions) {
                        self.seen.asked = true;
                        if !self.asker.allowed {
                            self.seen.unanswered = true;
                            return Err(SshError::SecretRequired);
                        }
                    }
                    Vec::new()
                } else if for_password && let Some(password) = unused.take() {
                    this.by_password = true;
                    self.seen.refused(PasswordUse::Doubtful);
                    vec![password.clone()]
                } else {
                    this.by_user = true;
                    self.seen.asked = true;
                    // While the user is asked, the server refused nothing: given up here, also by
                    // dropping the connect, it leaves no doubt on the host's password.
                    let password = self.seen.password;
                    if this.by_password && password == PasswordUse::Doubtful {
                        self.seen.password = PasswordUse::Unused;
                    }
                    let asked = self
                        .asker
                        .ask(reason.take(), &name, &instructions, &prompts)
                        .await;
                    if !matches!(asked, Err(SshError::Cancelled | SshError::Timeout)) {
                        self.seen.password = password;
                    }
                    let answers = asked.inspect_err(|_| self.seen.unanswered = true)?;
                    if for_password && let Some(own) = own {
                        let same = own.expose_secret() == answers[0].expose_secret();
                        this.repeated |= same;
                        this.corrected |= !same;
                    }
                    self.asker.started();
                    answers
                };
                // russh takes plain strings.
                let answers = answers
                    .iter()
                    .map(|a| a.expose_secret().to_owned())
                    .collect();
                let sent = Instant::now();
                let respond = self
                    .handle
                    .authenticate_keyboard_interactive_respond(answers);
                reply = self
                    .patience
                    .wait(self.asker.timeout, network(respond))
                    .await?;
                if sent.elapsed() > BY_HAND {
                    self.seen.asked = true;
                    this.more |= this.by_password;
                }
            };
            if this.by_password {
                self.seen.refused(if this.more || this.by_user {
                    PasswordUse::Doubtful
                } else {
                    PasswordUse::Refused
                });
            }
            tries += usize::from(this.by_user);
            let again = left.contains(&MethodKind::KeyboardInteractive) && tries < MAX_TRIES;
            if !again || !(this.by_user || this.by_password) {
                return Ok(Exchange::Refused { by_user: tries > 0 });
            }
            reason = Some(if this.by_user || this.more {
                InteractiveReason::AnswerRefused
            } else {
                InteractiveReason::PasswordRefused
            });
        }
    }

    fn passed(&mut self, this: &Try) {
        if this.by_password || this.repeated {
            self.seen.password = PasswordUse::Accepted;
        } else if this.corrected && self.seen.password == PasswordUse::Doubtful {
            // Another password did it.
            self.seen.password = PasswordUse::Refused;
        }
    }
}

async fn network<T>(call: impl Future<Output = Result<T, russh::Error>>) -> Result<T, SshError> {
    call.await.map_err(|_| SshError::Network)
}

#[cfg(test)]
mod tests {
    use super::{asks_password, clean};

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
    fn fillers_and_piles_of_marks_are_removed() {
        assert_eq!(
            text("a\u{34f}b\u{115f}c\u{1160}d\u{3164}e\u{2800}f\u{fe0f}g\u{e0101}h"),
            "abcdefgh"
        );
        assert_eq!(text("\u{3164}\u{2800}"), "", "nothing to show");
        let pile = format!("a{}b", "\u{301}".repeat(50));
        assert_eq!(text(&pile), "a\u{301}\u{301}\u{301}b");
        // Of any script, whatever the order.
        let mixed = format!("a{}b", "\u{8e4}\u{301}\u{6df}".repeat(20));
        assert_eq!(text(&mixed), "a\u{8e4}\u{301}\u{6df}b");
        assert_eq!(text("Mâ\u{323}t khâ\u{309}u"), "Mâ\u{323}t khâ\u{309}u");
    }

    #[test]
    fn only_a_plain_password_prompt_gets_the_password() {
        for prompt in [
            "Password: ",
            "Password for me@host:",
            "Password for me:",
            "Password for user me:",
            "(me@db1) Password:",
            "me@db1's password:",
            "ME's Password:",
            "Please enter your password: ",
            "Passwort: ",
            "Bitte geben Sie Ihr Passwort ein:",
            "Mot de passe : ",
            "Veuillez saisir votre mot de passe :",
            "Contraseña: ",
            "Introduzca su contraseña:",
            "Digite a sua senha:",
            "Senha:",
            "密码：",
            "パスワード:",
            "Wachtwoord:",
            "Lösenord:",
            "Hasło:",
            "Heslo:",
            "Jelszó:",
            "Salasana:",
            "Пароль:",
            "비밀번호:",
        ] {
            assert!(asks_password(prompt, "me"), "{prompt}");
        }
        for prompt in [
            "",
            "me@db1",
            "Verification code: ",
            "Dynamic password:",
            "Secondary password:",
            "Password + tokencode:",
            "Password+tokencode:",
            "Password +",
            "Password 2:",
            "Password (dynamic):",
            "Contraseña dinámica:",
            "Mot de passe dynamique :",
            "短信密码：",
            "动态密码：",
            "Password for you@host:",
            "Password for token:",
            "Password for home@vault:",
            "VPN password:",
            "su password:",
            "Password for su:",
            "Password for a:",
            "Password for la:",
            "Le password:",
            "Password or code:",
            "Not your password:",
            "One-time password (OATH) for `me': ",
            "One time password:",
            "New password: ",
            "Retype new password: ",
            "Current password: ",
            "Passcode or option (1-3): ",
            "Neues Passwort: ",
            "Einmalpasswort: ",
            "Mot de passe à usage unique : ",
            "新密码：",
            "一次性密码：",
            "Hasło jednorazowe:",
            "Engangspassord:",
            "Nove\u{301} heslo:",
            "Одноразовый пароль:",
            "새 비밀번호:",
            "Approve on your phone.\nPassword:",
            "PIN: ",
            "Answer: ",
        ] {
            assert!(!asks_password(prompt, "me"), "{prompt}");
        }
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
