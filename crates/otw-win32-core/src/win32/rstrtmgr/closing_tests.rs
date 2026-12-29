//! What programs are told as they are closed, in the order `rm1866.c`'s
//! children logged it on Windows (runs 52582944408 and 52584006432), with
//! pretend programs and a pretend clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::*;

/// What a pretend program does.
#[derive(Clone, Copy, Default)]
struct Habits {
    refuses: bool,
    /// It never answers.
    hangs: bool,
    /// It stays when told WM_CLOSE.
    stays: bool,
    /// It goes at WM_ENDSESSION already.
    early: bool,
    console: bool,
}

#[derive(Default)]
struct Fake {
    now: u64,
    programs: BTreeMap<u32, Habits>,
    dead: Vec<u32>,
    ended: Vec<u32>,
    log: Vec<(u32, u32, u32, u32)>,
    events: Vec<(u32, u32)>,
    answers: Vec<Option<u32>>,
    abandoned: usize,
}

impl Messenger for Fake {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
        let habits = self.programs[&pid];
        let answer = if habits.hangs {
            None
        } else {
            self.log.push((hwnd, message, wparam, lparam));
            // (Its first window is its main one: the program ends with it.)
            let goes = hwnd == pid * 0x10 && ((message == WM_CLOSE && !habits.stays) || (message == WM_ENDSESSION && wparam == 1 && habits.early));
            if goes {
                self.dead.push(pid);
            }
            Some(u32::from(message == WM_QUERYENDSESSION && !habits.refuses))
        };
        self.answers.push(answer);
        self.answers.len() as u64 - 1
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        self.answers[id as usize].take()
    }
    fn abandon(&mut self, _pid: u32, _id: u64) {
        self.abandoned += 1;
    }
    fn console_event(&mut self, pid: u32, event: u32) -> bool {
        if !self.programs[&pid].console {
            return false;
        }
        self.events.push((pid, event));
        self.dead.push(pid);
        true
    }
    fn alive(&mut self, pid: u32) -> bool {
        !self.dead.contains(&pid)
    }
    fn now_ms(&mut self) -> u64 {
        self.now
    }
}

impl Ender for Fake {
    fn end(&mut self, pid: u32) {
        self.ended.push(pid);
        self.dead.push(pid);
    }
}

/// Close `programs` (each with its windows, the newest first), a tenth of
/// a second between looks: how it went and how long it took, in seconds.
fn close(programs: &[(u32, &[u32], Habits)], force: bool) -> (Step, u64, Fake) {
    let mut m = Fake { programs: programs.iter().map(|&(pid, _, habits)| (pid, habits)).collect(), ..Fake::default() };
    let targets = programs.iter().map(|&(pid, windows, _)| Target { pid, windows: windows.to_vec() }).collect();
    let mut closing = Closing::start(targets, force, &mut m);
    // (It ends by itself within the two limits.)
    for _ in 0..600 {
        match closing.step(&mut m) {
            Step::Asking | Step::Ending => m.now += 100,
            step => return (step, m.now / 1000, m),
        }
    }
    panic!("still at it after a minute");
}

const Q: u32 = WM_QUERYENDSESSION;
const E: u32 = WM_ENDSESSION;
const C: u32 = WM_CLOSE;

#[test]
fn a_program_that_agrees_is_asked_told_and_closed() {
    let (step, took, m) = close(&[(1, &[0x10], Habits::default())], false);
    assert_eq!((step, took), (Step::Over(vec![]), 0));
    assert_eq!(m.log, [(0x10, Q, 0, 1), (0x10, E, 1, 1), (0x10, C, 0, 0)]);
    assert!(m.ended.is_empty());
}

#[test]
fn every_window_hears_each_message_before_the_next_the_newest_first() {
    let (step, _, m) = close(&[(1, &[0x11, 0x10], Habits::default())], false);
    assert_eq!(step, Step::Over(vec![]));
    let heard: Vec<(u32, u32)> = m.log.iter().map(|&(hwnd, message, ..)| (hwnd, message)).collect();
    assert_eq!(heard, [(0x11, Q), (0x10, Q), (0x11, E), (0x10, E), (0x11, C), (0x10, C)]);
}

#[test]
fn a_program_that_goes_at_wm_endsession_gets_no_wm_close() {
    let (step, _, m) = close(&[(1, &[0x10], Habits { early: true, ..Habits::default() })], false);
    assert_eq!(step, Step::Over(vec![]));
    assert_eq!(m.log, [(0x10, Q, 0, 1), (0x10, E, 1, 1)]);
}

#[test]
fn one_refusal_leaves_every_program_running() {
    let refuses = Habits { refuses: true, ..Habits::default() };
    let console = Habits { console: true, ..Habits::default() };
    let (step, took, m) = close(&[(1, &[0x10], Habits::default()), (2, &[0x20], refuses), (3, &[], console)], false);
    assert_eq!((step, took), (Step::Refused, 0));
    assert_eq!(m.log, [(0x10, Q, 0, 1), (0x20, Q, 0, 1), (0x10, E, 0, 1), (0x20, E, 0, 1)], "both hear that nothing ends");
    assert!(m.dead.is_empty() && m.events.is_empty());
}

#[test]
fn a_forced_refusal_is_told_the_session_ends_and_closed() {
    let (step, _, m) = close(&[(1, &[0x10], Habits { refuses: true, ..Habits::default() })], true);
    assert_eq!(step, Step::Over(vec![]));
    assert_eq!(m.log, [(0x10, Q, 0, 1), (0x10, E, 1, 1), (0x10, C, 0, 0)]);
    assert!(m.ended.is_empty(), "it went by itself");
}

#[test]
fn a_program_that_stays_has_thirty_seconds() {
    let stays = Habits { stays: true, ..Habits::default() };
    let (step, took, m) = close(&[(1, &[0x10], stays)], false);
    assert_eq!((step, took), (Step::Over(vec![1]), 30));
    assert!(m.dead.is_empty(), "left running");
    let (step, took, m) = close(&[(1, &[0x10], stays)], true);
    assert_eq!((step, took), (Step::Over(vec![]), 30));
    assert_eq!(m.ended, [1]);
}

#[test]
fn a_program_that_does_not_answer_stops_it_after_five_seconds() {
    let hangs = Habits { hangs: true, ..Habits::default() };
    let (step, took, m) = close(&[(1, &[0x10], hangs)], false);
    assert_eq!((step, took), (Step::Refused, 5));
    assert!(m.dead.is_empty());
    assert_eq!(m.abandoned, 1, "the question is taken back");
    let (step, took, m) = close(&[(1, &[0x10], hangs)], true);
    assert_eq!((step, took), (Step::Over(vec![]), 35));
    assert_eq!(m.ended, [1]);
    assert_eq!(m.abandoned, 2, "the question and WM_ENDSESSION");
}

#[test]
fn a_console_program_gets_the_close_event() {
    let console = Habits { console: true, ..Habits::default() };
    let (step, took, m) = close(&[(1, &[], console)], false);
    assert_eq!((step, took), (Step::Over(vec![]), 0));
    assert_eq!(m.events, [(1, CTRL_CLOSE_EVENT)]);
    assert!(m.ended.is_empty());
    // With a window, it is asked by it, and hears nothing by the console.
    let (_, _, m) = close(&[(1, &[0x10], console)], false);
    assert!(m.events.is_empty());
    assert_eq!(m.log.len(), 3);
}

#[test]
fn a_program_with_neither_fails_at_once_and_is_ended_only_by_force() {
    let (step, took, m) = close(&[(1, &[], Habits::default())], false);
    assert_eq!((step, took), (Step::Over(vec![1]), 0));
    assert!(m.ended.is_empty());
    let (step, took, m) = close(&[(1, &[], Habits::default())], true);
    assert_eq!((step, took), (Step::Over(vec![]), 0));
    assert_eq!(m.ended, [1]);
}
