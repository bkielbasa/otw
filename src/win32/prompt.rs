//! System prompts: questions the system asks the user on a program's
//! behalf ("OTW Firewall has blocked some features of this app", and later
//! "Do you want to allow this app to make changes to your device?").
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
}

/// The prompts waiting to be shown and the answers not yet read.
#[derive(Debug, Default)]
pub struct Prompts {
    next_id: u64,
    waiting: VecDeque<Request>,
    /// Taken by the shell, not answered yet.
    shown: Vec<u64>,
    answers: Vec<(u64, usize)>,
}

impl Prompts {
    pub const fn new() -> Self {
        Self { next_id: 0, waiting: VecDeque::new(), shown: Vec::new(), answers: Vec::new() }
    }

    /// Queue a prompt; returns its id.
    pub fn post(&mut self, title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2]) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.waiting.push_back(Request {
            id,
            title: title.into(),
            text: text.into(),
            app_name: app_name.into(),
            app_path: app_path.into(),
            choices: choices.map(String::from),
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
        if choice > 1 {
            return false;
        }
        let before = self.shown.len() + self.waiting.len();
        self.shown.retain(|&shown| shown != id);
        self.waiting.retain(|request| request.id != id);
        if self.shown.len() + self.waiting.len() == before {
            return false;
        }
        self.answers.push((id, choice));
        true
    }

    /// The answer to prompt `id`, once (`None` while unanswered).
    pub fn take_answer(&mut self, id: u64) -> Option<usize> {
        let at = self.answers.iter().position(|&(answered, _)| answered == id)?;
        Some(self.answers.remove(at).1)
    }

    /// Whether prompt `id` waits for the user.
    pub fn is_open(&self, id: u64) -> bool {
        self.shown.contains(&id) || self.waiting.iter().any(|request| request.id == id)
    }
}

/// The system's prompts, shared by every process and the desktop.
static PROMPTS: Mutex<Prompts> = Mutex::new(Prompts::new());
/// A shell is there to show prompts.
static HOST: AtomicBool = AtomicBool::new(false);
/// Told after each answer (outside the lock).
static HOOKS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

fn prompts() -> std::sync::MutexGuard<'static, Prompts> {
    PROMPTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The desktop shell shows prompts from now on.
pub fn attach_host() {
    HOST.store(true, Ordering::SeqCst);
}

/// Whether a shell shows prompts (none on the Linux test runner).
pub fn host_attached() -> bool {
    HOST.load(Ordering::SeqCst)
}

/// Ask the user; returns the prompt's id. Does not wait.
pub fn post(title: &str, text: &str, app_name: &str, app_path: &str, choices: [&str; 2]) -> u64 {
    prompts().post(title, text, app_name, app_path, choices)
}

/// For the shell: the next prompt to show.
pub fn take_next() -> Option<Request> {
    prompts().take_next()
}

/// For the shell: the user's answer to prompt `id`. The hooks are told.
pub fn answer(id: u64, choice: usize) {
    if !prompts().answer(id, choice) {
        return;
    }
    let hooks = HOOKS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for hook in hooks {
        hook();
    }
}

/// The answer to prompt `id`, once.
pub fn take_answer(id: u64) -> Option<usize> {
    prompts().take_answer(id)
}

/// Whether prompt `id` still waits for the user.
pub fn is_open(id: u64) -> bool {
    prompts().is_open(id)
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
    fn a_prompt_can_be_answered_before_it_is_shown() {
        let mut prompts = Prompts::new();
        let id = prompts.post("T", "x", "A", "A", ["a", "b"]);
        assert!(prompts.answer(id, 0));
        assert_eq!(prompts.take_next(), None);
        assert_eq!(prompts.take_answer(id), Some(0));
    }
}
