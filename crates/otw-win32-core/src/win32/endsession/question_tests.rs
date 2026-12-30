//! A shutdown that does not wait for hung programs (the power button,
//! InitiateSystemShutdownEx) still waits for one that asks the user
//! whether to save (#3038).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use std::collections::BTreeMap;

const EDITOR: u32 = 1;
const PAINT: u32 = 2;
/// The editor's window, and Paint's.
const EDIT: u32 = 0x10;
const PICTURE: u32 = 0x20;

/// Two programs; `silent` says which window leaves which message
/// unanswered, `asking` which of them still take their messages.
#[derive(Default)]
struct Programs {
    now: u64,
    sent: Vec<(u32, u32, u32)>,
    answers: BTreeMap<u64, Option<u32>>,
    silent: Vec<(u32, u32)>,
    asking: Vec<u32>,
    dead: Vec<u32>,
}

impl Messenger for Programs {
    fn send(&mut self, _pid: u32, hwnd: u32, message: u32, wparam: u32, _lparam: u32) -> u64 {
        self.sent.push((hwnd, message, wparam));
        let id = self.sent.len() as u64;
        self.answers.insert(id, (!self.silent.contains(&(hwnd, message))).then_some(1));
        id
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        self.answers.get(&id).copied().flatten()
    }
    fn alive(&mut self, pid: u32) -> bool {
        !self.dead.contains(&pid)
    }
    fn asking(&mut self, _pid: u32, hwnd: u32) -> bool {
        self.asking.contains(&hwnd)
    }
    fn now_ms(&mut self) -> u64 {
        self.now
    }
}

/// The shutdown of both, forced if hung.
fn start(m: &mut Programs) -> EndSession {
    let program = |pid, name: &str, hwnd| Program { pid, name: name.into(), windows: vec![hwnd] };
    EndSession::start(vec![program(EDITOR, "Editor", EDIT), program(PAINT, "Paint", PICTURE)], false, false, true, m)
}

fn editor_holds() -> Progress {
    Progress::Blocked(vec![(EDITOR, "Editor".into(), Holdup::NotResponding)])
}

#[test]
fn a_hung_program_is_not_waited_for() {
    let mut m = Programs { silent: vec![(PICTURE, WM_QUERYENDSESSION), (PICTURE, WM_ENDSESSION)], ..Programs::default() };
    let mut session = start(&mut m);
    m.now = ANSWER_MS + HUNG_MS - 1;
    assert_eq!(session.step(&mut m), Progress::Asking);
    m.now += 1;
    assert_eq!(session.step(&mut m), Progress::Ending);
    m.now += ANSWER_MS + HUNG_MS;
    assert_eq!(session.step(&mut m), Progress::Finished(vec![EDITOR, PAINT]));
}

#[test]
fn one_that_hangs_over_the_end_is_not_waited_for_either() {
    let mut m = Programs { silent: vec![(PICTURE, WM_ENDSESSION)], ..Programs::default() };
    let mut session = start(&mut m);
    assert_eq!(session.step(&mut m), Progress::Ending);
    m.now = ANSWER_MS + HUNG_MS;
    assert_eq!(session.step(&mut m), Progress::Finished(vec![EDITOR, PAINT]));
}

/// Real programs with unsaved work, as they answered on Windows: those that
/// put their question up hold the shutdown, from the Start menu and from the
/// power button; the others ended after agreeing, Dev-C++ without a word
/// about its unsaved file.
#[test]
fn the_programs_measured_on_windows_hold_the_shutdown_when_they_ask() {
    let lines: Vec<Vec<&str>> = include_str!("../testdata/endq3038-windows.txt").lines().filter(|l| !l.starts_with('#')).map(|l| l.split(' ').collect()).collect();
    let held: Vec<&str> = ["treesheets", "notepadnext", "libreoffice"].into();
    for name in ["devcpp", "treesheets", "npp", "notepadnext", "naps2", "libreoffice"] {
        for power_button in [false, true] {
            let mut m = Programs::default();
            let mut windows = Vec::new();
            for line in lines.iter().filter(|l| l[0] == name) {
                let hwnd = line[1].parse().unwrap();
                windows.push(hwnd);
                for (message, answer) in [(WM_QUERYENDSESSION, line[3]), (WM_ENDSESSION, line[4])] {
                    if answer == "silent" {
                        m.silent.push((hwnd, message));
                        m.asking.push(hwnd);
                    }
                }
            }
            assert!(!windows.is_empty(), "{name}");
            let mut session = EndSession::start(vec![Program { pid: EDITOR, name: name.into(), windows }], false, false, power_button, &mut m);
            session.step(&mut m);
            m.now = ANSWER_MS + HUNG_MS;
            let expected = if held.contains(&name) {
                Progress::Blocked(vec![(EDITOR, name.into(), Holdup::NotResponding)])
            } else {
                Progress::Finished(vec![EDITOR])
            };
            assert_eq!(session.step(&mut m), expected, "{name}, power button: {power_button}");
        }
    }
}

#[test]
fn a_question_asked_in_the_query_holds_the_shutdown() {
    let mut m = Programs { silent: vec![(EDIT, WM_QUERYENDSESSION)], asking: vec![EDIT], ..Programs::default() };
    let mut session = start(&mut m);
    m.now = ANSWER_MS + HUNG_MS;
    assert_eq!(session.step(&mut m), editor_holds());
    // Saving after the answer, it takes no messages for a while: it was
    // not hung when it counted, and is not ended for it.
    m.asking.clear();
    m.now *= 10;
    assert_eq!(session.step(&mut m), editor_holds());
    assert!(!m.sent.iter().any(|s| s.1 == WM_ENDSESSION), "nobody was told that the session ends");
    session.cancel(&mut m);
    assert_eq!(session.step(&mut m), Progress::Cancelled);
    // The one that asked hears it too: LibreOffice asks no second time,
    // and loses the text at the next shutdown, until it does.
    assert_eq!(m.sent[2..], [(EDIT, WM_ENDSESSION, 0), (PICTURE, WM_ENDSESSION, 0)]);
}

#[test]
fn a_question_asked_at_the_end_holds_the_shutdown() {
    // As Qt 6 programs ask (#51).
    let mut m = Programs { silent: vec![(EDIT, WM_ENDSESSION)], asking: vec![EDIT], ..Programs::default() };
    let mut session = start(&mut m);
    assert_eq!(session.step(&mut m), Progress::Ending);
    m.now = ANSWER_MS + HUNG_MS;
    assert_eq!(session.step(&mut m), editor_holds());
    m.dead.push(EDITOR);
    assert_eq!(session.step(&mut m), Progress::Finished(vec![EDITOR, PAINT]));
}

#[test]
fn beside_a_question_the_hung_program_is_neither_named_nor_waited_for() {
    let mut m = Programs {
        silent: vec![(EDIT, WM_QUERYENDSESSION), (PICTURE, WM_QUERYENDSESSION), (PICTURE, WM_ENDSESSION)],
        asking: vec![EDIT],
        ..Programs::default()
    };
    let mut session = start(&mut m);
    m.now = ANSWER_MS + HUNG_MS;
    assert_eq!(session.step(&mut m), editor_holds());
    // The user ends the editor anyway: Paint is still not waited for.
    session.force(&mut m);
    assert_eq!(session.step(&mut m), Progress::Ending);
    m.now *= 2;
    assert_eq!(session.step(&mut m), Progress::Finished(vec![EDITOR, PAINT]));
}
