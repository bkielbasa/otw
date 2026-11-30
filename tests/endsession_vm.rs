//! The end of the session with programs running: the hand-built
//! ENDSESS.EXE (scripts/build-endsess-pe.py) answers WM_QUERYENDSESSION
//! TRUE, or FALSE when started with "/refuse". The session's messages go
//! to them as the bare-metal desktop sends them (across processes,
//! `xmsg`), and are answered by the programs' own window procedures on
//! the emulated CPU.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{
        endsession::{EndSession, Holdup, Messenger, Program, Progress},
        xmsg, SharedState,
    },
};

const ENDSESS_EXE: &[u8] = include_bytes!("../binaries/guests/ENDSESS.EXE");

/// The messages as the desktop sends them; the programs run between
/// looks; time is counted in looks (10 ms each).
struct Desk<'a> {
    session: &'a Session,
    looks: u64,
}

impl Messenger for Desk<'_> {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
        let message = xmsg::Message { id: 0, from: 0, thread: 0, hwnd, message, wparam, lparam, wide: false, kind: xmsg::Kind::Sent, data: None };
        xmsg::deliver_to(pid, message)
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        xmsg::take_answer(id).map(|reply| reply.result)
    }
    fn alive(&mut self, pid: u32) -> bool {
        self.session.programs().iter().any(|p| p.shared.borrow().pid == pid)
    }
    fn now_ms(&mut self) -> u64 {
        self.looks * 10
    }
}

fn start(session: &Rc<Session>, command_line: &str) -> Program {
    let name = command_line.to_string();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(ENDSESS_EXE.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![("ENDSESS.EXE".into(), image)], shared, name.clone()).map_err(|e| e.to_string())
    };
    let pid = session.spawn("ENDSESS.EXE", (1024, 700), load).unwrap();
    for _ in 0..8 {
        session.run_programs();
    }
    let program = session.program(pid).expect("running");
    let shared = program.shared.borrow();
    let windows: Vec<u32> = shared.gui.windows.iter().filter(|w| w.style & otw_vm::win32::user::WS_CHILD == 0).map(|w| w.hwnd).collect();
    assert_eq!(windows.len(), 1, "one top-level window");
    // The process's own id (the one messages are addressed to).
    Program { pid: shared.pid, name: command_line.into(), windows }
}

/// Step the session's end until it is past asking (or 300 looks).
fn run(session: &Session, desk: &mut Desk, end: &mut EndSession) -> Progress {
    for _ in 0..300 {
        session.run_programs();
        desk.looks += 1;
        let progress = end.step(desk);
        if !matches!(progress, Progress::Asking | Progress::Ending) {
            return progress;
        }
    }
    panic!("the programs did not answer");
}

// The headless runner gives every program of a session the same process
// id (and the message inboxes are a process's), so each program here has
// its session alone, one after the other in one test.
#[test]
fn programs_are_asked_and_the_one_with_work_holds_it_up() {
    // A program that agrees: the session ends.
    let session = Session::new();
    let willing = start(&session, "ENDSESS.EXE");
    let mut desk = Desk { session: &session, looks: 0 };
    let mut end = EndSession::start(vec![willing.clone()], false, false, false, &mut desk);
    assert_eq!(run(&session, &mut desk, &mut end), Progress::Finished(vec![willing.pid]));
    // Answered by its window procedure well before the 5 s timeout.
    assert!(desk.looks < 100, "{} looks", desk.looks);
    drop(desk);
    drop(session);

    // One with unsaved work holds it up, until "Shut down anyway".
    let session = Session::new();
    let unwilling = start(&session, "ENDSESS.EXE /refuse");
    let mut desk = Desk { session: &session, looks: 0 };
    let mut end = EndSession::start(vec![unwilling.clone()], false, false, false, &mut desk);
    assert_eq!(run(&session, &mut desk, &mut end), Progress::Blocked(vec![(unwilling.pid, "ENDSESS.EXE /refuse".into(), Holdup::Refused)]));
    assert!(desk.looks < 100, "{} looks", desk.looks);
    end.force(&mut desk);
    assert_eq!(run(&session, &mut desk, &mut end), Progress::Finished(vec![unwilling.pid]));
    drop(desk);
    drop(session);

    // Going back: it runs on.
    let session = Session::new();
    let unwilling = start(&session, "ENDSESS.EXE /refuse");
    let mut desk = Desk { session: &session, looks: 0 };
    let mut end = EndSession::start(vec![unwilling.clone()], false, false, false, &mut desk);
    assert!(matches!(run(&session, &mut desk, &mut end), Progress::Blocked(_)));
    end.cancel(&mut desk);
    assert_eq!(end.step(&mut desk), Progress::Cancelled);
    for _ in 0..8 {
        session.run_programs();
    }
    assert!(desk.alive(unwilling.pid));
}
