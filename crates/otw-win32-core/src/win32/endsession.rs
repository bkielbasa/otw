//! Ending the session as Windows does: every program's top-level windows
//! are asked `WM_QUERYENDSESSION` first; a program that says no (unsaved
//! work) or does not answer in time holds the session up, and the user
//! picks between ending it anyway and going back. Then each window gets
//! `WM_ENDSESSION` (TRUE: the session ends; FALSE: it goes on after all)
//! and the programs are ended.
//!
//! The order of the messages is all here, over [`Messenger`]: the kernel
//! delivers them to other processes (`xmsg`), the tests to pretend ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::power::{ENDSESSION_CRITICAL, ENDSESSION_LOGOFF, WM_ENDSESSION, WM_QUERYENDSESSION};

/// How long a program has to answer WM_QUERYENDSESSION (Windows'
/// HungAppTimeout) and WM_ENDSESSION (WaitToKillAppTimeout).
pub const ANSWER_MS: u64 = 5_000;

/// A program with windows, as the session sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    pub name: String,
    /// Its top-level windows.
    pub windows: Vec<u32>,
}

/// How the session's messages reach programs.
pub trait Messenger {
    /// Send `message` to a window of process `pid` (as SendMessage does,
    /// not waiting): an id to look for the answer by.
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64;
    /// The window procedure's answer, once it came.
    fn answer(&mut self, id: u64) -> Option<u32>;
    /// The sender stops waiting for `id`.
    fn abandon(&mut self, _pid: u32, _id: u64) {}
    /// Whether the process still runs.
    fn alive(&mut self, pid: u32) -> bool;
    fn now_ms(&mut self) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Waiting(u64),
    Yes,
    No,
    /// It did not answer in time (or the program is gone).
    Silent,
}

#[derive(Clone, Debug)]
struct State {
    program: Program,
    queries: Vec<Answer>,
    ends: Vec<Answer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Asking { since: u64 },
    Blocked,
    Ending { since: u64 },
    Done,
}

/// Why a program holds the session up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holdup {
    Refused,
    NotResponding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Programs are still answering.
    Asking,
    /// These programs hold it up: the user decides (`force` or `cancel`).
    Blocked(Vec<(u32, String, Holdup)>),
    /// WM_ENDSESSION is out; waiting for the programs to take it.
    Ending,
    /// End these processes; the session is over.
    Finished(Vec<u32>),
    /// The user went back: the session goes on.
    Cancelled,
}

pub struct EndSession {
    states: Vec<State>,
    phase: Phase,
    lparam: u32,
    /// Programs that do not answer are not waited for.
    force_if_hung: bool,
    cancelled: bool,
}

impl EndSession {
    /// Start ending the session of `programs`. `logoff`: the user logs
    /// off (the machine stays on). `force`: programs are not asked
    /// (EWX_FORCE): they only get WM_ENDSESSION.
    pub fn start(programs: Vec<Program>, logoff: bool, force: bool, force_if_hung: bool, m: &mut dyn Messenger) -> Self {
        let lparam = if logoff { ENDSESSION_LOGOFF } else { 0 } | if force { ENDSESSION_CRITICAL } else { 0 };
        let now = m.now_ms();
        let mut session = EndSession {
            states: programs.into_iter().map(|program| State { program, queries: Vec::new(), ends: Vec::new() }).collect(),
            phase: Phase::Asking { since: now },
            lparam,
            force_if_hung,
            cancelled: false,
        };
        if force {
            session.send_end(true, m);
        } else {
            for state in &mut session.states {
                for &hwnd in &state.program.windows {
                    let id = m.send(state.program.pid, hwnd, WM_QUERYENDSESSION, 0, lparam);
                    state.queries.push(Answer::Waiting(id));
                }
            }
        }
        session
    }

    fn send_end(&mut self, ending: bool, m: &mut dyn Messenger) {
        let now = m.now_ms();
        for state in &mut self.states {
            // Going back: only the programs that agreed are told (the
            // others never thought the session was ending).
            let agreed = state.queries.iter().all(|a| *a == Answer::Yes);
            if !ending && !agreed {
                continue;
            }
            if !m.alive(state.program.pid) {
                continue;
            }
            for &hwnd in &state.program.windows {
                let id = m.send(state.program.pid, hwnd, WM_ENDSESSION, ending as u32, self.lparam);
                state.ends.push(Answer::Waiting(id));
            }
        }
        self.phase = if ending { Phase::Ending { since: now } } else { Phase::Done };
    }

    fn collect(states: &mut [State], ends: bool, timed_out: bool, m: &mut dyn Messenger) -> bool {
        let mut all = true;
        for state in states.iter_mut() {
            let alive = m.alive(state.program.pid);
            let pid = state.program.pid;
            let answers = if ends { &mut state.ends } else { &mut state.queries };
            for answer in answers.iter_mut() {
                if let Answer::Waiting(id) = *answer {
                    *answer = match m.answer(id) {
                        Some(0) if !ends => Answer::No,
                        Some(_) => Answer::Yes,
                        // A program that ended is as good as one that agreed.
                        None if !alive => Answer::Yes,
                        None if timed_out => {
                            m.abandon(pid, id);
                            Answer::Silent
                        }
                        None => {
                            all = false;
                            Answer::Waiting(id)
                        }
                    };
                }
            }
        }
        all
    }

    /// Look at the answers so far.
    pub fn step(&mut self, m: &mut dyn Messenger) -> Progress {
        let now = m.now_ms();
        match self.phase {
            Phase::Asking { since } => {
                let timed_out = now.saturating_sub(since) >= ANSWER_MS;
                if !Self::collect(&mut self.states, false, timed_out, m) {
                    return Progress::Asking;
                }
                let holding = self.holding();
                let holding: Vec<_> = holding.into_iter().filter(|(_, _, why)| !(self.force_if_hung && *why == Holdup::NotResponding)).collect();
                if holding.is_empty() {
                    self.send_end(true, m);
                    return Progress::Ending;
                }
                self.phase = Phase::Blocked;
                Progress::Blocked(holding)
            }
            Phase::Blocked => {
                // A program that held it up may have ended since.
                let holding: Vec<_> = self.holding().into_iter().filter(|(pid, _, _)| m.alive(*pid)).collect();
                if holding.is_empty() {
                    self.send_end(true, m);
                    return Progress::Ending;
                }
                Progress::Blocked(holding)
            }
            Phase::Ending { since } => {
                let timed_out = now.saturating_sub(since) >= ANSWER_MS;
                if !Self::collect(&mut self.states, true, timed_out, m) {
                    return Progress::Ending;
                }
                self.phase = Phase::Done;
                self.step(m)
            }
            Phase::Done if self.cancelled => Progress::Cancelled,
            Phase::Done => Progress::Finished(self.states.iter().map(|s| s.program.pid).collect()),
        }
    }

    /// The programs that said no or did not answer.
    fn holding(&self) -> Vec<(u32, String, Holdup)> {
        let mut out = Vec::new();
        for state in &self.states {
            let why = if state.queries.contains(&Answer::No) {
                Holdup::Refused
            } else if state.queries.contains(&Answer::Silent) {
                Holdup::NotResponding
            } else {
                continue;
            };
            out.push((state.program.pid, state.program.name.clone(), why));
        }
        out
    }

    /// "Shut down anyway": the programs get WM_ENDSESSION and are ended.
    pub fn force(&mut self, m: &mut dyn Messenger) {
        if self.phase == Phase::Blocked {
            self.send_end(true, m);
        }
    }

    /// "Cancel": the session goes on; the programs that agreed to end are
    /// told it does not (WM_ENDSESSION with FALSE).
    pub fn cancel(&mut self, m: &mut dyn Messenger) {
        if matches!(self.phase, Phase::Blocked | Phase::Asking { .. }) {
            self.cancelled = true;
            self.send_end(false, m);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::collections::BTreeMap;

    /// Pretend programs: each window answers by a rule; the messages
    /// sent are kept in order.
    #[derive(Default)]
    struct Fake {
        now: u64,
        next: u64,
        sent: Vec<(u32, u32, u32, u32)>,
        /// hwnd -> what it answers to WM_QUERYENDSESSION (None: never).
        query: BTreeMap<u32, Option<u32>>,
        pending: BTreeMap<u64, Option<u32>>,
        dead: Vec<u32>,
        abandoned: Vec<u64>,
    }

    impl Messenger for Fake {
        fn send(&mut self, _pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
            self.sent.push((hwnd, message, wparam, lparam));
            self.next += 1;
            let answer = if message == WM_QUERYENDSESSION { self.query.get(&hwnd).copied().unwrap_or(Some(1)) } else { Some(0) };
            self.pending.insert(self.next, answer);
            self.next
        }
        fn answer(&mut self, id: u64) -> Option<u32> {
            self.pending.get(&id).copied().flatten()
        }
        fn abandon(&mut self, _pid: u32, id: u64) {
            self.abandoned.push(id);
        }
        fn alive(&mut self, pid: u32) -> bool {
            !self.dead.contains(&pid)
        }
        fn now_ms(&mut self) -> u64 {
            self.now
        }
    }

    fn programs() -> Vec<Program> {
        vec![
            Program { pid: 1, name: "Notepad".into(), windows: vec![0x10, 0x11] },
            Program { pid: 2, name: "Paint".into(), windows: vec![0x20] },
        ]
    }

    fn messages(fake: &Fake) -> Vec<(u32, u32, u32)> {
        fake.sent.iter().map(|&(h, m, w, _)| (h, m, w)).collect()
    }

    #[test]
    fn everyone_agrees_then_everyone_ends() {
        let mut fake = Fake::default();
        let mut session = EndSession::start(programs(), false, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Ending);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
        // Every window is asked before any is told the session ends.
        assert_eq!(
            messages(&fake),
            [
                (0x10, WM_QUERYENDSESSION, 0),
                (0x11, WM_QUERYENDSESSION, 0),
                (0x20, WM_QUERYENDSESSION, 0),
                (0x10, WM_ENDSESSION, 1),
                (0x11, WM_ENDSESSION, 1),
                (0x20, WM_ENDSESSION, 1),
            ]
        );
        assert!(fake.sent.iter().all(|s| s.3 == 0), "a shutdown, not a log-off");
    }

    #[test]
    fn logging_off_says_so() {
        let mut fake = Fake::default();
        let mut session = EndSession::start(programs(), true, false, false, &mut fake);
        session.step(&mut fake);
        assert!(fake.sent.iter().all(|s| s.3 == ENDSESSION_LOGOFF));
    }

    #[test]
    fn logging_off_asks_everyone_before_telling_anyone() {
        let mut fake = Fake::default();
        let mut session = EndSession::start(programs(), true, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Ending);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
        let all: Vec<_> = fake.sent.iter().map(|&(h, m, w, l)| (h, m, w, l == ENDSESSION_LOGOFF)).collect();
        assert_eq!(
            all,
            [
                (0x10, WM_QUERYENDSESSION, 0, true),
                (0x11, WM_QUERYENDSESSION, 0, true),
                (0x20, WM_QUERYENDSESSION, 0, true),
                (0x10, WM_ENDSESSION, 1, true),
                (0x11, WM_ENDSESSION, 1, true),
                (0x20, WM_ENDSESSION, 1, true),
            ]
        );
    }

    #[test]
    fn cancelling_a_log_off_keeps_the_session_and_says_so() {
        let mut fake = Fake::default();
        fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(programs(), true, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Blocked(vec![(2, "Paint".into(), Holdup::Refused)]));
        session.cancel(&mut fake);
        assert_eq!(session.step(&mut fake), Progress::Cancelled);
        let ends: Vec<_> = fake.sent.iter().filter(|s| s.1 == WM_ENDSESSION).map(|s| (s.0, s.2, s.3)).collect();
        // The ones that agreed learn the log-off is off (FALSE, still
        // flagged as a log-off).
        assert_eq!(ends, [(0x10, 0, ENDSESSION_LOGOFF), (0x11, 0, ENDSESSION_LOGOFF)]);
    }

    #[test]
    fn a_program_that_refuses_holds_it_up_until_forced() {
        let mut fake = Fake::default();
        fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(programs(), false, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Blocked(vec![(2, "Paint".into(), Holdup::Refused)]));
        assert_eq!(session.step(&mut fake), Progress::Blocked(vec![(2, "Paint".into(), Holdup::Refused)]));
        assert!(!fake.sent.iter().any(|s| s.1 == WM_ENDSESSION));
        session.force(&mut fake);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
        assert_eq!(fake.sent.iter().filter(|s| s.1 == WM_ENDSESSION && s.2 == 1).count(), 3);
    }

    #[test]
    fn cancel_tells_those_that_agreed_the_session_goes_on() {
        let mut fake = Fake::default();
        fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(programs(), false, false, false, &mut fake);
        assert!(matches!(session.step(&mut fake), Progress::Blocked(_)));
        session.cancel(&mut fake);
        assert_eq!(session.step(&mut fake), Progress::Cancelled);
        let ends: Vec<_> = fake.sent.iter().filter(|s| s.1 == WM_ENDSESSION).map(|s| (s.0, s.2)).collect();
        // Notepad agreed: told FALSE; Paint refused: told nothing.
        assert_eq!(ends, [(0x10, 0), (0x11, 0)]);
    }

    #[test]
    fn a_program_that_does_not_answer_is_waited_for_then_named() {
        let mut fake = Fake::default();
        fake.query.insert(0x11, None);
        let mut session = EndSession::start(programs(), false, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Asking);
        fake.now = ANSWER_MS - 1;
        assert_eq!(session.step(&mut fake), Progress::Asking);
        fake.now = ANSWER_MS;
        assert_eq!(session.step(&mut fake), Progress::Blocked(vec![(1, "Notepad".into(), Holdup::NotResponding)]));
        assert_eq!(fake.abandoned, [2]);
        // It ends by itself meanwhile: the session goes on ending.
        fake.dead.push(1);
        assert_eq!(session.step(&mut fake), Progress::Ending);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
        // The ended program got no WM_ENDSESSION.
        assert!(!fake.sent.iter().any(|s| s.1 == WM_ENDSESSION && (s.0 == 0x10 || s.0 == 0x11)));
    }

    #[test]
    fn forced_if_hung_does_not_wait_for_the_silent() {
        let mut fake = Fake::default();
        fake.query.insert(0x20, None);
        let mut session = EndSession::start(programs(), false, false, true, &mut fake);
        fake.now = ANSWER_MS;
        assert_eq!(session.step(&mut fake), Progress::Ending);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
    }

    #[test]
    fn forced_programs_are_not_asked() {
        let mut fake = Fake::default();
        fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(programs(), false, true, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
        assert!(!fake.sent.iter().any(|s| s.1 == WM_QUERYENDSESSION));
        assert!(fake.sent.iter().all(|s| s.1 == WM_ENDSESSION && s.3 == ENDSESSION_CRITICAL));
    }

    #[test]
    fn a_program_that_hangs_in_wm_endsession_is_not_waited_for_long() {
        struct Stuck(Fake);
        impl Messenger for Stuck {
            fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
                let id = self.0.send(pid, hwnd, message, wparam, lparam);
                if message == WM_ENDSESSION {
                    self.0.pending.insert(id, None);
                }
                id
            }
            fn answer(&mut self, id: u64) -> Option<u32> {
                self.0.answer(id)
            }
            fn alive(&mut self, pid: u32) -> bool {
                self.0.alive(pid)
            }
            fn now_ms(&mut self) -> u64 {
                self.0.now
            }
        }
        let mut stuck = Stuck(Fake::default());
        let mut session = EndSession::start(programs(), false, false, false, &mut stuck);
        assert_eq!(session.step(&mut stuck), Progress::Ending);
        assert_eq!(session.step(&mut stuck), Progress::Ending);
        stuck.0.now = 2 * ANSWER_MS;
        assert_eq!(session.step(&mut stuck), Progress::Finished(vec![1, 2]));
    }
}
