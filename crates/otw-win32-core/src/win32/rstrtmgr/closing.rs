//! RmShutdown's work on the programs it is to close: what each is told, in
//! which order, and how long it is waited for. As measured (`super`,
//! `rm1866.c shutdown`), each message sent, not posted, to every top-level
//! window, hidden ones too, the newest first:
//!
//! 1. `WM_QUERYENDSESSION` (0, ENDSESSION_CLOSEAPP). A program that says no,
//!    or nothing for 5 seconds, stops the whole thing unless it is forced:
//!    the windows that answered are told `WM_ENDSESSION` FALSE and nothing
//!    is closed.
//! 2. `WM_ENDSESSION` (TRUE, ENDSESSION_CLOSEAPP), then `WM_CLOSE`. A
//!    program with no window on a console gets CTRL_CLOSE_EVENT instead.
//! 3. The programs have 30 seconds to end. One still there is left running
//!    and counts as failed; only a forced shutdown ends it (exit code 0).
//!    One with neither window nor console cannot be asked: failed, or ended,
//!    at once.
//!
//! Over [`Ender`], as `endsession` is over its [`Messenger`]: the tests
//! have pretend programs and a pretend clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::console_base::CTRL_CLOSE_EVENT;
use crate::win32::endsession::Messenger;
use crate::win32::power::{WM_ENDSESSION, WM_QUERYENDSESSION};

const WM_CLOSE: u32 = 0x0010;
/// The lParam of both messages: the Restart Manager closes the program,
/// the session goes on.
pub const ENDSESSION_CLOSEAPP: u32 = 1;
/// How long the programs have to answer whether they may be closed.
pub const ANSWER_MS: u64 = 5_000;
/// How long they have to end.
pub const END_MS: u64 = 30_000;

/// How the messages reach the programs, and how one is ended.
pub trait Ender: Messenger {
    /// End the process (a forced shutdown's last step).
    fn end(&mut self, pid: u32);
}

/// A program to close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pid: u32,
    /// Its top-level windows, the newest first.
    pub windows: Vec<u32>,
}

#[derive(Clone, Debug)]
struct State {
    target: Target,
    /// The messages it was sent and has not answered: (id, window).
    waiting: Vec<(u64, u32)>,
    /// Its windows that answered the query, and whether one said no.
    answered: Vec<u32>,
    refused: bool,
    /// WM_CLOSE is out.
    closing: bool,
    /// It cannot be asked to close, and is not to be forced.
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Asking,
    /// Refused: the windows that answered hear that nothing ends.
    TakingBack,
    Ending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The programs are answering.
    Asking,
    /// They agreed (or are forced) and are ending.
    Ending,
    /// A program refused or did not answer: all go on.
    Refused,
    /// Over: the processes that did not end.
    Over(Vec<u32>),
}

#[derive(Debug)]
pub struct Closing {
    states: Vec<State>,
    force: bool,
    phase: Phase,
    since: u64,
}

impl Closing {
    /// Ask `targets` whether they may be closed.
    pub fn start(targets: Vec<Target>, force: bool, m: &mut dyn Ender) -> Self {
        let since = m.now_ms();
        let states = targets
            .into_iter()
            .map(|target| {
                let waiting = target.windows.iter().map(|&hwnd| (m.send(target.pid, hwnd, WM_QUERYENDSESSION, 0, ENDSESSION_CLOSEAPP), hwnd)).collect();
                State { target, waiting, answered: Vec::new(), refused: false, closing: false, failed: false }
            })
            .collect();
        Self { states, force, phase: Phase::Asking, since }
    }

    /// Take the answers that came; whether none is awaited any more.
    fn collect(&mut self, m: &mut dyn Ender) -> bool {
        for state in &mut self.states {
            // (One that ended is as good as one that agreed.)
            if !m.alive(state.target.pid) {
                state.waiting.clear();
                continue;
            }
            let mut left = Vec::new();
            for (id, hwnd) in core::mem::take(&mut state.waiting) {
                match m.answer(id) {
                    Some(answer) => {
                        state.answered.push(hwnd);
                        state.refused |= self.phase == Phase::Asking && answer == 0;
                    }
                    None => left.push((id, hwnd)),
                }
            }
            state.waiting = left;
        }
        self.states.iter().all(|state| state.waiting.is_empty())
    }

    /// Stop waiting for the answers that did not come: what is not
    /// delivered yet is taken back.
    pub fn give_up(&mut self, m: &mut dyn Ender) {
        for state in &mut self.states {
            for (id, _) in state.waiting.drain(..) {
                m.abandon(state.target.pid, id);
            }
        }
    }

    /// Send `message` to `windows` of a program and wait for its answers.
    fn tell(state: &mut State, windows: &[u32], message: u32, ending: u32, lparam: u32, m: &mut dyn Ender) {
        for &hwnd in windows {
            state.waiting.push((m.send(state.target.pid, hwnd, message, ending, lparam), hwnd));
        }
    }

    fn end_all(&mut self, m: &mut dyn Ender) {
        self.phase = Phase::Ending;
        self.since = m.now_ms();
        for state in &mut self.states {
            let pid = state.target.pid;
            if !m.alive(pid) {
                continue;
            }
            if !state.target.windows.is_empty() {
                let windows = state.target.windows.clone();
                Self::tell(state, &windows, WM_ENDSESSION, 1, ENDSESSION_CLOSEAPP, m);
            } else if !m.console_event(pid, CTRL_CLOSE_EVENT) {
                if self.force {
                    m.end(pid);
                } else {
                    state.failed = true;
                }
            }
        }
    }

    /// Look at the answers so far.
    pub fn step(&mut self, m: &mut dyn Ender) -> Step {
        let done = self.collect(m);
        let waited = m.now_ms().saturating_sub(self.since);
        match self.phase {
            Phase::Asking => {
                if !done && waited < ANSWER_MS {
                    return Step::Asking;
                }
                let refused = !done || self.states.iter().any(|state| state.refused);
                self.give_up(m);
                if refused && !self.force {
                    self.phase = Phase::TakingBack;
                    self.since = m.now_ms();
                    for state in &mut self.states {
                        let windows = core::mem::take(&mut state.answered);
                        Self::tell(state, &windows, WM_ENDSESSION, 0, ENDSESSION_CLOSEAPP, m);
                    }
                    return Step::Asking;
                }
                self.end_all(m);
                Step::Ending
            }
            Phase::TakingBack => {
                if !done && waited < ANSWER_MS {
                    return Step::Asking;
                }
                self.give_up(m);
                Step::Refused
            }
            Phase::Ending => {
                for state in &mut self.states {
                    if state.waiting.is_empty() && !state.closing && !state.target.windows.is_empty() && m.alive(state.target.pid) {
                        state.closing = true;
                        let windows = state.target.windows.clone();
                        Self::tell(state, &windows, WM_CLOSE, 0, 0, m);
                    }
                }
                let late = waited >= END_MS;
                let there: Vec<u32> = self.states.iter().filter(|state| m.alive(state.target.pid)).map(|state| state.target.pid).collect();
                if !late && self.states.iter().any(|state| !state.failed && there.contains(&state.target.pid)) {
                    return Step::Ending;
                }
                self.give_up(m);
                if !self.force {
                    return Step::Over(there);
                }
                for pid in there {
                    m.end(pid);
                }
                Step::Over(Vec::new())
            }
        }
    }
}

#[cfg(test)]
#[path = "closing_tests.rs"]
mod tests;
