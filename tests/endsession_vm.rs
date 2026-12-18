//! The end of the session with programs running: the hand-built
//! ENDSESS.EXE (scripts/build-endsess-pe.py) answers WM_QUERYENDSESSION
//! TRUE, or FALSE when started with "/refuse". The session's messages go
//! to them as the bare-metal desktop sends them (across processes,
//! `xmsg`), and are answered by the programs' own window procedures on
//! the emulated CPU.

#[path = "common/drive.rs"]
mod drive;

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
        let message = xmsg::Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message, wparam, lparam, wide: false, kind: xmsg::Kind::Sent, data: None };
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

// Each program has its own process id, so a willing one and one with
// unsaved work run in the same session.
#[test]
fn programs_are_asked_and_the_one_with_work_holds_it_up() {
    drive::own("endsession");
    let session = Session::new();
    let willing = start(&session, "ENDSESS.EXE");
    let unwilling = start(&session, "ENDSESS.EXE /refuse");
    let both = vec![willing.clone(), unwilling.clone()];

    // The one with unsaved work holds it up, until "Shut down anyway".
    let mut desk = Desk { session: &session, looks: 0 };
    let mut end = EndSession::start(both.clone(), false, false, false, &mut desk);
    assert_eq!(run(&session, &mut desk, &mut end), Progress::Blocked(vec![(unwilling.pid, "ENDSESS.EXE /refuse".into(), Holdup::Refused)]));
    // Answered by their window procedures well before the 5 s timeout.
    assert!(desk.looks < 100, "{} looks", desk.looks);
    end.force(&mut desk);
    assert_eq!(run(&session, &mut desk, &mut end), Progress::Finished(vec![willing.pid, unwilling.pid]));

    // Going back: both run on.
    let mut end = EndSession::start(both, false, false, false, &mut desk);
    assert!(matches!(run(&session, &mut desk, &mut end), Progress::Blocked(_)));
    end.cancel(&mut desk);
    assert_eq!(end.step(&mut desk), Progress::Cancelled);
    for _ in 0..8 {
        session.run_programs();
    }
    assert!(desk.alive(willing.pid));
    assert!(desk.alive(unwilling.pid));
}

// A session of one program that agrees: the session ends.
#[test]
fn a_program_that_agrees_lets_the_session_end() {
    drive::own("endsession");
    let session = Session::new();
    let willing = start(&session, "ENDSESS.EXE");
    let mut desk = Desk { session: &session, looks: 0 };
    let mut end = EndSession::start(vec![willing.clone()], false, false, false, &mut desk);
    assert_eq!(run(&session, &mut desk, &mut end), Progress::Finished(vec![willing.pid]));
    assert!(desk.looks < 100, "{} looks", desk.looks);
}

#[test]
fn programs_started_in_one_session_have_their_own_process_ids() {
    drive::own("endsession");
    let session = Session::new();
    let first = start(&session, "ENDSESS.EXE");
    let second = start(&session, "ENDSESS.EXE /refuse");
    assert_ne!(first.pid, second.pid);
    // The id the session knows a program by is the one it reports and is
    // addressed by.
    for (spawned, program) in [(&first, "first"), (&second, "second")] {
        let running = session.program(spawned.pid).unwrap_or_else(|| panic!("{program} is running"));
        assert_eq!(running.shared.borrow().pid, spawned.pid);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
