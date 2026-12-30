//! Ending the session as Windows does: every program's top-level windows
//! are asked `WM_QUERYENDSESSION` first; a program that says no (unsaved
//! work) or does not answer in time holds the session up, and the user
//! picks between ending it anyway and going back. Then each window gets
//! `WM_ENDSESSION` (TRUE: the session ends; FALSE: it goes on after all)
//! and the programs are ended.
//!
//! A program still busy with `WM_ENDSESSION` after the timeout holds the
//! session up too, as on Windows since Vista: a Qt 6 program (NotepadNext)
//! agrees to WM_QUERYENDSESSION and asks "Save file?" only once it is told
//! the session ends, inside WM_ENDSESSION (#51). The user sees it among the
//! programs that are still running and may go back; ended at once, its
//! unsaved work would be lost unasked.
//!
//! Forced if hung (the power button, a shutdown a program starts), only a
//! program that is hung is ended without the user's word: one whose window
//! has not answered but still takes its messages is asking the user
//! something, and holds the session up (#3038).
//!
//! Console programs (a program with no windows of its own, on a console)
//! get no messages: as Windows' console host tells them, they get
//! CTRL_LOGOFF_EVENT (a log off) or CTRL_SHUTDOWN_EVENT once the session
//! ends, and have the same time to end by themselves; then they are ended
//! with the rest. They never hold the session up (#559).
//!
//! The order of the messages is all here, over [`Messenger`]: the kernel
//! delivers them to other processes (`xmsg`), the tests to pretend ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::console::{CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT};
use crate::win32::power::{ENDSESSION_CRITICAL, ENDSESSION_LOGOFF, WM_ENDSESSION, WM_QUERYENDSESSION};

/// How long a program has to answer WM_QUERYENDSESSION (Windows'
/// HungAppTimeout) and WM_ENDSESSION (WaitToKillAppTimeout).
pub const ANSWER_MS: u64 = 5_000;

/// How much longer it has when hung programs are not waited for: one that
/// hangs over the message took it a moment after it was sent, and counts as
/// hung only 5 s after that ([`Messenger::asking`]).
const HUNG_MS: u64 = 1_000;

/// A program with windows, as the session sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    pub name: String,
    /// Its windows that are asked ([`asked`]), in the order they are.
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
    /// Raise ctrl event `event` (CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT) in
    /// process `pid`: false if it has no console to get it through.
    fn console_event(&mut self, _pid: u32, _event: u32) -> bool {
        false
    }
    /// Whether the process still runs.
    fn alive(&mut self, pid: u32) -> bool;
    /// Whether the thread of a window that has not answered still takes
    /// its messages: it has a question of its own on the screen, and is not
    /// hung.
    fn asking(&mut self, _pid: u32, _hwnd: u32) -> bool {
        true
    }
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
    /// A console program told the session ends: it is given the time to
    /// end by itself.
    console: bool,
    /// It held the session up and the user chose to end it anyway, or it is
    /// hung and hung programs are not waited for: its WM_ENDSESSION is not
    /// waited for past the timeout (a hung program would hold the session
    /// up a second time).
    given_up: bool,
}

impl State {
    /// Whether a window that has not answered has the program's own
    /// question behind it.
    fn asking(&self, answers: &[Answer], m: &mut dyn Messenger) -> bool {
        answers
            .iter()
            .zip(&self.program.windows)
            .any(|(answer, &hwnd)| matches!(answer, Answer::Waiting(_) | Answer::Silent) && m.asking(self.program.pid, hwnd))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Asking { since: u64 },
    Blocked,
    Ending { since: u64 },
    /// Programs still busy with WM_ENDSESSION after the timeout hold it
    /// up: the user decides.
    EndingBlocked,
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
    /// Programs that are hung are not waited for.
    force_if_hung: bool,
    /// EWX_FORCE: programs are neither asked nor waited for.
    forced: bool,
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
            states: programs.into_iter().map(|program| State { program, queries: Vec::new(), ends: Vec::new(), console: false, given_up: false }).collect(),
            phase: Phase::Asking { since: now },
            lparam,
            force_if_hung,
            forced: force,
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
        let event = if self.lparam & ENDSESSION_LOGOFF != 0 { CTRL_LOGOFF_EVENT } else { CTRL_SHUTDOWN_EVENT };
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
            // A console program is told only that the session ends.
            if ending && state.program.windows.is_empty() {
                state.console = m.console_event(state.program.pid, event);
            }
            for &hwnd in &state.program.windows {
                let id = m.send(state.program.pid, hwnd, WM_ENDSESSION, ending as u32, self.lparam);
                state.ends.push(Answer::Waiting(id));
            }
        }
        self.phase = if ending { Phase::Ending { since: now } } else { Phase::Done };
    }

    /// Take the answers that came. Past the timeout (`timed_out`) the
    /// rest are given up on when `give_up`, or for the programs the user
    /// already chose to end. Whether none is awaited any more.
    fn collect(states: &mut [State], ends: bool, timed_out: bool, give_up: bool, m: &mut dyn Messenger) -> bool {
        let mut all = true;
        for state in states.iter_mut() {
            let timed_out = timed_out && (give_up || state.given_up);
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

    /// Whether the programs' time to answer, from `since`, is out.
    fn timed_out(&self, since: u64, now: u64) -> bool {
        let wait = if self.force_if_hung { ANSWER_MS + HUNG_MS } else { ANSWER_MS };
        now.saturating_sub(since) >= wait
    }

    /// Look at the answers so far.
    pub fn step(&mut self, m: &mut dyn Messenger) -> Progress {
        let now = m.now_ms();
        match self.phase {
            Phase::Asking { since } => {
                let timed_out = self.timed_out(since, now);
                if !Self::collect(&mut self.states, false, timed_out, true, m) {
                    return Progress::Asking;
                }
                if self.force_if_hung {
                    // Told once: a program that is busy saving after its
                    // question was answered is not ended for it.
                    for state in &mut self.states {
                        state.given_up = state.queries.contains(&Answer::Silent) && !state.asking(&state.queries, m);
                    }
                }
                let holding = self.holding();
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
                let timed_out = self.timed_out(since, now);
                // Unless it is forced (or the user chose to end it
                // already, or it is hung and those are not waited for), a
                // program still busy with WM_ENDSESSION is not given up
                // on: it holds the session up (it may be asking whether to
                // save).
                if timed_out && self.force_if_hung {
                    for state in &mut self.states {
                        state.given_up |= !state.asking(&state.ends, m);
                    }
                }
                if !Self::collect(&mut self.states, true, timed_out, self.forced, m) {
                    if timed_out {
                        self.phase = Phase::EndingBlocked;
                        return self.step(m);
                    }
                    return Progress::Ending;
                }
                // Console programs have until the timeout to end; then
                // they are ended (unless forced: at once).
                if !self.forced && !timed_out && self.states.iter().any(|s| s.console && m.alive(s.program.pid)) {
                    return Progress::Ending;
                }
                self.phase = Phase::Done;
                self.step(m)
            }
            Phase::EndingBlocked => {
                // Those that answer (or end) meanwhile no longer hold it
                // up; once none does, the session ends.
                if Self::collect(&mut self.states, true, false, false, m) {
                    self.phase = Phase::Done;
                    return self.step(m);
                }
                Progress::Blocked(self.busy_ending(m))
            }
            Phase::Done if self.cancelled => Progress::Cancelled,
            Phase::Done => Progress::Finished(self.states.iter().map(|s| s.program.pid).collect()),
        }
    }

    /// The programs that said no or did not answer (but for the hung ones
    /// not waited for).
    fn holding(&self) -> Vec<(u32, String, Holdup)> {
        let mut out = Vec::new();
        for state in &self.states {
            let why = if state.queries.contains(&Answer::No) {
                Holdup::Refused
            } else if state.queries.contains(&Answer::Silent) && !state.given_up {
                Holdup::NotResponding
            } else {
                continue;
            };
            out.push((state.program.pid, state.program.name.clone(), why));
        }
        out
    }

    /// The programs still busy with WM_ENDSESSION.
    fn busy_ending(&self, m: &mut dyn Messenger) -> Vec<(u32, String, Holdup)> {
        self.states
            .iter()
            .filter(|s| s.ends.iter().any(|a| matches!(a, Answer::Waiting(_))) && m.alive(s.program.pid))
            .map(|s| (s.program.pid, s.program.name.clone(), Holdup::NotResponding))
            .collect()
    }

    /// Stop waiting for the answers to WM_ENDSESSION.
    fn abandon_ends(&mut self, m: &mut dyn Messenger) {
        for state in &mut self.states {
            for answer in &mut state.ends {
                if let Answer::Waiting(id) = *answer {
                    m.abandon(state.program.pid, id);
                    *answer = Answer::Silent;
                }
            }
        }
    }

    /// "Shut down anyway": the programs get WM_ENDSESSION and are ended
    /// (those still busy with it, without waiting longer).
    pub fn force(&mut self, m: &mut dyn Messenger) {
        match self.phase {
            Phase::Blocked => {
                let holding: Vec<u32> = self.holding().iter().map(|(pid, _, _)| *pid).collect();
                for state in &mut self.states {
                    state.given_up |= holding.contains(&state.program.pid);
                }
                self.send_end(true, m);
            }
            Phase::EndingBlocked => {
                self.abandon_ends(m);
                self.phase = Phase::Done;
            }
            _ => {}
        }
    }

    /// "Cancel": the session goes on; the programs that agreed to end are
    /// told it does not (WM_ENDSESSION with FALSE).
    ///
    /// Once WM_ENDSESSION is out it cannot be taken back: going back while
    /// a program is still busy with it (asking whether to save) leaves the
    /// programs running, no longer waited for.
    pub fn cancel(&mut self, m: &mut dyn Messenger) {
        match self.phase {
            Phase::Blocked | Phase::Asking { .. } => {
                self.cancelled = true;
                self.send_end(false, m);
            }
            Phase::EndingBlocked => {
                self.cancelled = true;
                self.abandon_ends(m);
                self.phase = Phase::Done;
            }
            _ => {}
        }
    }
}

pub mod asked;
#[cfg(test)]
mod asked_tests;
#[cfg(test)]
mod question_tests;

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
        /// Processes on a console, and the ctrl events raised in them.
        consoles: Vec<u32>,
        events: Vec<(u32, u32)>,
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
        fn console_event(&mut self, pid: u32, event: u32) -> bool {
            if !self.consoles.contains(&pid) {
                return false;
            }
            self.events.push((pid, event));
            true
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
    fn forced_programs_are_not_asked() {
        let mut fake = Fake::default();
        fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(programs(), false, true, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2]));
        assert!(!fake.sent.iter().any(|s| s.1 == WM_QUERYENDSESSION));
        assert!(fake.sent.iter().all(|s| s.1 == WM_ENDSESSION && s.3 == ENDSESSION_CRITICAL));
    }

    #[test]
    fn a_program_still_busy_with_wm_endsession_holds_the_session_up() {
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
            fn abandon(&mut self, pid: u32, id: u64) {
                self.0.abandon(pid, id)
            }
            fn alive(&mut self, pid: u32) -> bool {
                self.0.alive(pid)
            }
            fn now_ms(&mut self) -> u64 {
                self.0.now
            }
        }
        // Waited for (it may be asking whether to save), then named
        // among the programs still running; "anyway" ends them.
        let mut stuck = Stuck(Fake::default());
        let mut session = EndSession::start(programs(), false, false, false, &mut stuck);
        assert_eq!(session.step(&mut stuck), Progress::Ending);
        stuck.0.now = ANSWER_MS - 1;
        assert_eq!(session.step(&mut stuck), Progress::Ending);
        stuck.0.now = ANSWER_MS;
        let busy = vec![(1, "Notepad".into(), Holdup::NotResponding), (2, "Paint".into(), Holdup::NotResponding)];
        assert_eq!(session.step(&mut stuck), Progress::Blocked(busy.clone()));
        stuck.0.now = 10 * ANSWER_MS;
        assert_eq!(session.step(&mut stuck), Progress::Blocked(busy));
        session.force(&mut stuck);
        assert_eq!(session.step(&mut stuck), Progress::Finished(vec![1, 2]));
        assert_eq!(stuck.0.abandoned.len(), 3, "each window's WM_ENDSESSION given up on");
    }

    /// As NotepadNext (Qt 6) does: it agrees to WM_QUERYENDSESSION, then,
    /// told the session ends, asks "Save file?" inside WM_ENDSESSION.
    struct AsksOnEnd {
        fake: Fake,
        /// WM_ENDSESSION's id of the window that asks.
        asking: Option<u64>,
    }

    impl Messenger for AsksOnEnd {
        fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
            let id = self.fake.send(pid, hwnd, message, wparam, lparam);
            if message == WM_ENDSESSION && wparam == 1 && hwnd == 0x11 {
                self.fake.pending.insert(id, None);
                self.asking = Some(id);
            }
            id
        }
        fn answer(&mut self, id: u64) -> Option<u32> {
            self.fake.answer(id)
        }
        fn abandon(&mut self, pid: u32, id: u64) {
            self.fake.abandon(pid, id)
        }
        fn alive(&mut self, pid: u32) -> bool {
            self.fake.alive(pid)
        }
        fn now_ms(&mut self) -> u64 {
            self.fake.now
        }
    }

    #[test]
    fn a_log_off_cancelled_while_a_program_asks_whether_to_save_keeps_the_session() {
        let mut m = AsksOnEnd { fake: Fake::default(), asking: None };
        let mut session = EndSession::start(programs(), true, false, false, &mut m);
        assert_eq!(session.step(&mut m), Progress::Ending);
        m.fake.now = ANSWER_MS;
        assert_eq!(session.step(&mut m), Progress::Blocked(vec![(1, "Notepad".into(), Holdup::NotResponding)]));
        session.cancel(&mut m);
        assert_eq!(session.step(&mut m), Progress::Cancelled);
        // Asked first, then told, each flagged as a log-off; nothing
        // after the user went back (WM_ENDSESSION cannot be taken back).
        let all: Vec<_> = m.fake.sent.iter().map(|&(h, msg, w, l)| (h, msg, w, l == ENDSESSION_LOGOFF)).collect();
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
        assert_eq!(m.fake.abandoned, [m.asking.unwrap()]);
    }

    #[test]
    fn a_program_that_answers_after_asking_lets_the_session_end() {
        let mut m = AsksOnEnd { fake: Fake::default(), asking: None };
        let mut session = EndSession::start(programs(), true, false, false, &mut m);
        assert_eq!(session.step(&mut m), Progress::Ending);
        m.fake.now = ANSWER_MS;
        assert!(matches!(session.step(&mut m), Progress::Blocked(_)));
        // The user saved (or did not) in the program's own box: it returns.
        let id = m.asking.unwrap();
        m.fake.pending.insert(id, Some(0));
        assert_eq!(session.step(&mut m), Progress::Finished(vec![1, 2]));
        // Or it ended meanwhile.
        let mut m = AsksOnEnd { fake: Fake::default(), asking: None };
        let mut session = EndSession::start(programs(), true, false, false, &mut m);
        session.step(&mut m);
        m.fake.now = ANSWER_MS;
        assert!(matches!(session.step(&mut m), Progress::Blocked(_)));
        m.fake.dead.push(1);
        assert_eq!(session.step(&mut m), Progress::Finished(vec![1, 2]));
    }

    /// Notepad and Paint, and two command prompts (#559): no windows of
    /// their own, on consoles.
    fn with_prompts() -> (Vec<Program>, Fake) {
        let mut all = programs();
        all.push(Program { pid: 3, name: "CMD.EXE".into(), windows: vec![] });
        all.push(Program { pid: 4, name: "CMD.EXE".into(), windows: vec![] });
        let fake = Fake { consoles: vec![3, 4], ..Fake::default() };
        (all, fake)
    }

    #[test]
    fn logging_off_tells_console_programs_and_waits_for_them_to_end() {
        let (all, mut fake) = with_prompts();
        let mut session = EndSession::start(all, true, false, false, &mut fake);
        // Not while the windows are asked: only once the session ends.
        assert!(fake.events.is_empty());
        assert_eq!(session.step(&mut fake), Progress::Ending);
        assert_eq!(fake.events, [(3, CTRL_LOGOFF_EVENT), (4, CTRL_LOGOFF_EVENT)]);
        // They get no window messages.
        assert_eq!(fake.sent.len(), 6);
        assert_eq!(session.step(&mut fake), Progress::Ending, "the prompts are given the time to end");
        fake.dead.push(3);
        assert_eq!(session.step(&mut fake), Progress::Ending);
        fake.dead.push(4);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2, 3, 4]));
    }

    #[test]
    fn a_console_program_that_does_not_end_is_ended_after_the_wait() {
        let (all, mut fake) = with_prompts();
        let mut session = EndSession::start(all, true, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Ending);
        fake.now = ANSWER_MS - 1;
        assert_eq!(session.step(&mut fake), Progress::Ending);
        // It never holds the session up: once the time is out the
        // session ends, and the prompts with it.
        fake.now = ANSWER_MS;
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2, 3, 4]));
    }

    #[test]
    fn a_shutdown_tells_console_programs_ctrl_shutdown_event() {
        let (all, mut fake) = with_prompts();
        let mut session = EndSession::start(all, false, false, false, &mut fake);
        session.step(&mut fake);
        assert_eq!(fake.events, [(3, CTRL_SHUTDOWN_EVENT), (4, CTRL_SHUTDOWN_EVENT)]);
    }

    #[test]
    fn a_cancelled_log_off_leaves_console_programs_alone() {
        let (all, mut fake) = with_prompts();
        fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(all, true, false, false, &mut fake);
        assert!(matches!(session.step(&mut fake), Progress::Blocked(_)));
        session.cancel(&mut fake);
        assert_eq!(session.step(&mut fake), Progress::Cancelled);
        assert!(fake.events.is_empty());
    }

    #[test]
    fn forced_console_programs_are_told_but_not_waited_for() {
        let (all, mut fake) = with_prompts();
        let mut session = EndSession::start(all, true, true, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2, 3, 4]));
        assert_eq!(fake.events, [(3, CTRL_LOGOFF_EVENT), (4, CTRL_LOGOFF_EVENT)]);
    }

    #[test]
    fn a_windowless_program_with_no_console_is_not_waited_for() {
        let mut all = programs();
        all.push(Program { pid: 5, name: "TRAYTEST.EXE".into(), windows: vec![] });
        let mut fake = Fake::default();
        let mut session = EndSession::start(all, true, false, false, &mut fake);
        assert_eq!(session.step(&mut fake), Progress::Ending);
        assert_eq!(session.step(&mut fake), Progress::Finished(vec![1, 2, 5]));
        assert!(fake.events.is_empty());
    }

    /// A program that answers nothing at all (its window procedure is in
    /// an endless loop): `hung`'s windows.
    struct Hung {
        fake: Fake,
        hung: Vec<u32>,
    }

    impl Messenger for Hung {
        fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
            let id = self.fake.send(pid, hwnd, message, wparam, lparam);
            if self.hung.contains(&hwnd) {
                self.fake.pending.insert(id, None);
            }
            id
        }
        fn answer(&mut self, id: u64) -> Option<u32> {
            self.fake.answer(id)
        }
        fn abandon(&mut self, pid: u32, id: u64) {
            self.fake.abandon(pid, id)
        }
        fn console_event(&mut self, pid: u32, event: u32) -> bool {
            self.fake.console_event(pid, event)
        }
        fn alive(&mut self, pid: u32) -> bool {
            self.fake.alive(pid)
        }
        fn now_ms(&mut self) -> u64 {
            self.fake.now
        }
    }

    #[test]
    fn a_hung_program_ended_anyway_does_not_hold_the_session_up_again() {
        // #559: "Log off anyway" with a hung program listed. It gets
        // WM_ENDSESSION too and answers that no more than the question:
        // once the wait is out it is ended with the rest, not listed a
        // second time (the screen said "Logging off..." for good).
        let (all, fake) = with_prompts();
        let mut m = Hung { fake, hung: vec![0x20] };
        let mut session = EndSession::start(all, true, false, false, &mut m);
        assert_eq!(session.step(&mut m), Progress::Asking);
        m.fake.now = ANSWER_MS;
        assert_eq!(session.step(&mut m), Progress::Blocked(vec![(2, "Paint".into(), Holdup::NotResponding)]));
        session.force(&mut m);
        assert_eq!(session.step(&mut m), Progress::Ending);
        assert_eq!(m.fake.events, [(3, CTRL_LOGOFF_EVENT), (4, CTRL_LOGOFF_EVENT)]);
        m.fake.dead.extend([3, 4]);
        m.fake.now = 2 * ANSWER_MS - 1;
        assert_eq!(session.step(&mut m), Progress::Ending, "given its time to take WM_ENDSESSION");
        m.fake.now = 2 * ANSWER_MS;
        assert_eq!(session.step(&mut m), Progress::Finished(vec![1, 2, 3, 4]));
    }

    #[test]
    fn a_program_that_agreed_and_then_asks_still_holds_up_a_forced_log_off() {
        // Ending anyway what held the session up does not end what
        // agreed and is busy asking whether to save (#51).
        let mut m = AsksOnEnd { fake: Fake::default(), asking: None };
        m.fake.query.insert(0x20, Some(0));
        let mut session = EndSession::start(programs(), true, false, false, &mut m);
        assert_eq!(session.step(&mut m), Progress::Blocked(vec![(2, "Paint".into(), Holdup::Refused)]));
        session.force(&mut m);
        assert_eq!(session.step(&mut m), Progress::Ending);
        m.fake.now = ANSWER_MS;
        assert_eq!(session.step(&mut m), Progress::Blocked(vec![(1, "Notepad".into(), Holdup::NotResponding)]));
    }
}
