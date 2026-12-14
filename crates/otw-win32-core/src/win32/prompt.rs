//! System prompts: questions the system asks the user on a program's
//! behalf ("OTW Firewall has blocked some features of this app", "Do you
//! want to allow this app to make changes to your device?").
//!
//! Elevation prompts (User Account Control) are a kind of their own: the
//! shell shows them on a screen of its own, with no program's input
//! reaching it, and only the shell records their answer (with the
//! administrator account whose password it checked). Programs never
//! answer a prompt: no Win32 API leads here but posting one.
//!
//! Whoever asks posts a [`Request`] and goes on (it never waits for the
//! answer). The desktop shell, when there is one, takes the requests,
//! shows each as a dialog on top of everything and records the choice;
//! the asker reads it back with [`take_answer`], or is told through a hook
//! registered with [`on_answer`]. Without a shell (the Linux test runner)
//! nobody takes them: askers check [`host_attached`] first and fall back
//! to a default.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
};

/// A question for the user, with two answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    /// The dialog's caption.
    pub title: String,
    /// The question, in a line or two.
    pub text: String,
    /// The program it is about: its name and full path.
    pub app_name: String,
    pub app_path: String,
    /// The two answers, the first the one the dialog suggests; closing the
    /// dialog chooses the second.
    pub choices: [String; 2],
    pub kind: Kind,
}

/// What kind of question a prompt is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A question with two answers.
    Question,
    /// A question whose first answer changes the computer for everyone
    /// (the firewall's "Allow access"): the shell takes it only with an
    /// administrator's rights, asked for on the User Account Control
    /// screen, as Windows' button with the shield does.
    Change,
    /// May the program run with an administrator's full rights? Asked of
    /// `user`: an administrator consents, a standard user types an
    /// administrator's password.
    Elevation { user: String, admin: bool, publisher: String },
}

/// The prompts waiting to be shown and the answers not yet read.
#[derive(Debug, Default)]
pub struct Prompts {
    next_id: u64,
    waiting: VecDeque<Request>,
    /// Taken by the shell, not answered yet.
    shown: Vec<u64>,
    answers: Vec<(u64, usize, Option<String>)>,
}

impl Prompts {
    pub const fn new() -> Self {
        Self { next_id: 0, waiting: VecDeque::new(), shown: Vec::new(), answers: Vec::new() }
    }

    /// Queue a prompt; returns its id.
    pub fn post(&mut self, title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2]) -> u64 {
        self.post_kind(title, text, app_name, app_path, choices, Kind::Question)
    }

    /// Queue a question whose first answer takes an administrator.
    pub fn post_change(&mut self, title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2]) -> u64 {
        self.post_kind(title, text, app_name, app_path, choices, Kind::Change)
    }

    /// Queue an elevation prompt for `user` (an administrator or not).
    pub fn post_elevation(&mut self, app_name: &str, app_path: &str, publisher: &str, user: &str, admin: bool) -> u64 {
        let (question, _) = crate::win32::security::elevation::prompt_text(if admin {
            crate::win32::security::elevation::Ask::Consent
        } else {
            crate::win32::security::elevation::Ask::Credentials
        });
        let kind = Kind::Elevation { user: user.into(), admin, publisher: publisher.into() };
        self.post_kind("User Account Control", question, app_name, app_path, ["Yes", "No"], kind)
    }

    fn post_kind(&mut self, title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2], kind: Kind) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.waiting.push_back(Request {
            id,
            title: title.into(),
            text: text.into(),
            app_name: app_name.into(),
            app_path: app_path.into(),
            choices: choices.map(String::from),
            kind,
        });
        id
    }

    /// The next prompt to show, oldest first.
    pub fn take_next(&mut self) -> Option<Request> {
        let request = self.waiting.pop_front()?;
        self.shown.push(request.id);
        Some(request)
    }

    /// The user chose `choice` (0 or 1). Only prompts asked and not yet
    /// answered take an answer; returns whether this one did.
    pub fn answer(&mut self, id: u64, choice: usize) -> bool {
        self.answer_with(id, choice, None)
    }

    /// Answer with the account the shell checked (elevation by credentials).
    pub fn answer_with(&mut self, id: u64, choice: usize, account: Option<String>) -> bool {
        if choice > 1 {
            return false;
        }
        let before = self.shown.len() + self.waiting.len();
        self.shown.retain(|&shown| shown != id);
        self.waiting.retain(|request| request.id != id);
        if self.shown.len() + self.waiting.len() == before {
            return false;
        }
        self.answers.push((id, choice, account));
        true
    }

    /// The answer to prompt `id`, once (`None` while unanswered).
    pub fn take_answer(&mut self, id: u64) -> Option<usize> {
        self.take_full(id).map(|(choice, _)| choice)
    }

    fn take_full(&mut self, id: u64) -> Option<(usize, Option<String>)> {
        let at = self.answers.iter().position(|(answered, _, _)| *answered == id)?;
        let (_, choice, account) = self.answers.remove(at);
        Some((choice, account))
    }

    /// The answer to elevation prompt `id`, once.
    pub fn take_elevation(&mut self, id: u64) -> Option<Answer> {
        self.take_full(id).map(|(choice, account)| Answer { allowed: choice == 0, account: account.filter(|_| choice == 0) })
    }

    /// The asker no longer waits (it ended): the prompt goes, unanswered.
    /// Returns whether it was open.
    pub fn withdraw(&mut self, id: u64) -> bool {
        let before = self.shown.len() + self.waiting.len();
        self.shown.retain(|&shown| shown != id);
        self.waiting.retain(|request| request.id != id);
        self.answers.retain(|(answered, _, _)| *answered != id);
        self.shown.len() + self.waiting.len() != before
    }

    /// Whether prompt `id` was withdrawn or answered and the shell still
    /// shows it (it should close it).
    pub fn is_shown(&self, id: u64) -> bool {
        self.shown.contains(&id)
    }

    /// Whether prompt `id` waits for the user.
    pub fn is_open(&self, id: u64) -> bool {
        self.shown.contains(&id) || self.waiting.iter().any(|request| request.id == id)
    }
}

pub use crate::win32::security::elevation::Answer;

/// The system's prompts, shared by every process and the desktop.
static PROMPTS: Mutex<Prompts> = Mutex::new(Prompts::new());
/// A shell is there to show prompts.
static HOST: AtomicBool = AtomicBool::new(false);
// Unit tests run in parallel: each thread its own prompts and desktop.
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_PROMPTS: Mutex<Prompts> = const { Mutex::new(Prompts::new()) };
    static TEST_HOST: AtomicBool = const { AtomicBool::new(false) };
}
/// Told after each answer (outside the lock).
static HOOKS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

fn with_prompts<T>(f: impl FnOnce(&mut Prompts) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_PROMPTS.with(|p| f(&mut p.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut PROMPTS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The desktop shell shows prompts from now on.
pub fn attach_host() {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_HOST.with(|h| h.store(true, Ordering::SeqCst));
    }
    HOST.store(true, Ordering::SeqCst);
}

/// Whether a shell shows prompts (none on the Linux test runner).
pub fn host_attached() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_HOST.with(|h| h.load(Ordering::SeqCst));
    }
    HOST.load(Ordering::SeqCst)
}

/// Ask the user; returns the prompt's id. Does not wait.
pub fn post(title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2]) -> u64 {
    with_prompts(|p| p.post(title, text, app_name, app_path, choices))
}

/// Ask a question whose first answer takes an administrator's rights
/// (`Kind::Change`); returns its id.
pub fn post_change(title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2]) -> u64 {
    with_prompts(|p| p.post_change(title, text, app_name, app_path, choices))
}

/// Ask `user` whether the program may run elevated; returns its id.
pub fn post_elevation(app_name: &str, app_path: &str, publisher: &str, user: &str, admin: bool) -> u64 {
    with_prompts(|p| p.post_elevation(app_name, app_path, publisher, user, admin))
}

/// For the shell: the answer to elevation prompt `id`, with the
/// administrator whose password it checked (credential prompts).
pub fn answer_elevation(id: u64, answer: &Answer) {
    let choice = if answer.allowed { 0 } else { 1 };
    if !with_prompts(|p| p.answer_with(id, choice, answer.account.clone())) {
        return;
    }
    let hooks = HOOKS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for hook in hooks {
        hook();
    }
}

/// The answer to elevation prompt `id`, once.
pub fn take_elevation(id: u64) -> Option<Answer> {
    with_prompts(|p| p.take_elevation(id))
}

/// The asker gave up waiting: prompt `id` goes.
pub fn withdraw(id: u64) -> bool {
    with_prompts(|p| p.withdraw(id))
}

/// Whether the shell took prompt `id` and it is still unanswered.
pub fn is_shown(id: u64) -> bool {
    with_prompts(|p| p.is_shown(id))
}

/// For the shell: the next prompt to show.
pub fn take_next() -> Option<Request> {
    with_prompts(Prompts::take_next)
}

/// For the shell: the user's answer to prompt `id`. The hooks are told.
pub fn answer(id: u64, choice: usize) {
    if !with_prompts(|p| p.answer(id, choice)) {
        return;
    }
    let hooks = HOOKS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for hook in hooks {
        hook();
    }
}

/// The answer to prompt `id`, once.
pub fn take_answer(id: u64) -> Option<usize> {
    with_prompts(|p| p.take_answer(id))
}

/// Whether prompt `id` still waits for the user.
pub fn is_open(id: u64) -> bool {
    with_prompts(|p| p.is_open(id))
}

/// Call `hook` after every answer (once per hook, however often asked).
pub fn on_answer(hook: fn()) {
    let mut hooks = HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
    if !hooks.iter().any(|&known| known as usize == hook as usize) {
        hooks.push(hook);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn prompts_are_shown_in_order_and_answered_once() {
        let mut prompts = Prompts::new();
        let first = prompts.post("T", "one", "A", "C:\\A.EXE", ["Yes", "No"]);
        let second = prompts.post("T", "two", "B", "C:\\B.EXE", ["Allow", "Deny"]);
        assert_ne!(first, second);
        assert!(prompts.is_open(first));
        let shown = prompts.take_next().unwrap();
        assert_eq!((shown.id, shown.text.as_str(), shown.choices[1].as_str()), (first, "one", "No"));
        assert!(prompts.is_open(first));
        assert_eq!(prompts.take_answer(first), None);
        assert!(prompts.answer(first, 1));
        assert!(!prompts.is_open(first));
        // An answer counts once, and only for an open prompt.
        assert!(!prompts.answer(first, 0));
        assert_eq!(prompts.take_answer(first), Some(1));
        assert_eq!(prompts.take_answer(first), None);
        assert!(!prompts.answer(99, 0));
        assert!(!prompts.answer(second, 2));
        assert_eq!(prompts.take_next().map(|r| r.id), Some(second));
        assert_eq!(prompts.take_next(), None);
    }

    #[test]
    fn elevation_answers_carry_the_checked_account() {
        let mut prompts = Prompts::new();
        let consent = prompts.post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
        let credentials = prompts.post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Bob", false);
        let shown = prompts.take_next().unwrap();
        assert_eq!(shown.kind, Kind::Elevation { user: "Alice".into(), admin: true, publisher: "Unknown".into() });
        assert!(shown.text.contains("make changes to your device"));
        assert!(prompts.answer_with(consent, 0, None));
        assert_eq!(prompts.take_elevation(consent), Some(Answer::consent()));
        assert!(prompts.answer_with(credentials, 0, Some("Alice".into())));
        assert_eq!(prompts.take_elevation(credentials), Some(Answer::as_account("Alice")));
        // No: no account goes with it, whatever was recorded.
        let declined = prompts.post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Bob", false);
        assert!(prompts.answer_with(declined, 1, Some("Alice".into())));
        assert_eq!(prompts.take_elevation(declined), Some(Answer::declined()));
    }

    #[test]
    fn a_withdrawn_prompt_takes_no_answer() {
        let mut prompts = Prompts::new();
        let id = prompts.post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
        prompts.take_next();
        assert!(prompts.is_shown(id));
        assert!(prompts.withdraw(id));
        assert!(!prompts.is_shown(id) && !prompts.is_open(id));
        assert!(!prompts.answer(id, 0));
        assert_eq!(prompts.take_elevation(id), None);
        assert!(!prompts.withdraw(id));
    }

    #[test]
    fn a_prompt_can_be_answered_before_it_is_shown() {
        let mut prompts = Prompts::new();
        let id = prompts.post("T", "x", "A", "A", ["a", "b"]);
        assert!(prompts.answer(id, 0));
        assert_eq!(prompts.take_next(), None);
        assert_eq!(prompts.take_answer(id), Some(0));
    }
}
