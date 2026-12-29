//! Tests of a process that ends while its threads run their own code on
//! CPUs of their own (#2893). The programs' loops are finite: a stop that
//! is lost fails the test, it does not hang it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::syscall::held::LetGoAndEnds;

const CODE: u64 = 0x0040_0000;
/// mov ecx, 1000; dec: sub ecx, 1; jnz dec
const LOOP: [u8; 10] = [0xB9, 0xE8, 0x03, 0x00, 0x00, 0x83, 0xE9, 0x01, 0x75, 0xFB];
/// ECX before the loop: as it stays if none of it runs.
const UNTOUCHED: u64 = 0x2893;

/// Thread `id` of a process with a CPU per thread, on one of its own with
/// `code` at [`CODE`].
fn worker<'a>(id: u32, x64: bool, code: &[u8]) -> (Arc<ProcessShared>, Unicorn<'a, ()>, Rc<RefCell<RunState<'a>>>) {
    let process = ProcessShared::new(true);
    let mut uc = thread_cpu(x64).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    let flags = {
        let mut state = state.borrow_mut();
        (state.x64, state.worker, state.running) = (x64, true, vec![id]);
        state.cursor = Some(cursor);
        state.flags.clone()
    };
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    uc.mem_write(CODE, code).unwrap();
    uc.reg_write(Reg::ECX, UNTOUCHED).unwrap();
    (process, uc, state)
}

/// A crash suspends the other threads for its dump, lets them go and ends
/// the process. The process ended after the held thread had looked for
/// that and before it ran on: the engine forgot the stop as it started,
/// and the thread spun for good, the process waiting for it.
#[test]
fn a_thread_let_go_as_its_process_ends_does_not_run_on() {
    for (id, x64) in [(0x2893_0004, false), (0x2893_0008, true)] {
        let (process, mut uc, state) = worker(id, x64, &LOOP);
        let ended = process.clone();
        state.borrow_mut().subsystem = Some(Rc::new(LetGoAndEnds { thread: id, ends: Box::new(move || ended.end()) }));
        crate::suspend::suspend(id);
        state.borrow().flags.look_first();

        assert_eq!(emulate(&mut uc, &state, CODE, CODE as u32 + LOOP.len() as u32, 0, 0), Ok(()));
        assert!(!crate::suspend::asked(id), "x64 {x64}: it was held and let go");
        assert_eq!(uc.reg_read(Reg::ECX).unwrap(), UNTOUCHED, "x64 {x64}: it ran on after its process ended");
        crate::suspend::forget(id);
    }
}

/// The process ends while the thread is in a callback of one of its calls:
/// the callback stops, and so does the code that made the call.
#[test]
fn a_thread_in_a_callback_as_its_process_ends_leaves_every_level() {
    for (id, x64) in [(0x2893_000C, false), (0x2893_0010, true)] {
        // nop (the call), then the loop, which is the callback as well.
        let code: Vec<u8> = [0x90].into_iter().chain(LOOP).collect();
        let until = CODE as u32 + code.len() as u32;
        let (process, mut uc, state) = worker(id, x64, &code);
        let (hook_state, lock) = (state.clone(), process.lock.clone());
        let called = Rc::new(std::cell::Cell::new(false));
        let hook_called = called.clone();
        uc.add_code_hook(CODE, CODE, move |uc, _, _| {
            let _entry = HookEntry::new(uc, &hook_state, &lock);
            let ended = process.clone();
            let flags = hook_state.borrow().flags.clone();
            *flags.stall.lock().unwrap() = Some(Box::new(move || {
                ended.ending.store(true, Ordering::SeqCst);
                ended.space.interrupt();
            }));
            assert_eq!(emulate(uc, &hook_state, CODE + 1, until, 0, 0), Ok(()));
            hook_called.set(true);
            // (The call's registers are its caller's again.)
            uc.reg_write(Reg::ECX, UNTOUCHED).unwrap();
        })
        .unwrap();

        assert_eq!(emulate(&mut uc, &state, CODE, until, 0, 0), Ok(()));
        assert!(called.get(), "x64 {x64}: the callback ran");
        assert_eq!(uc.reg_read(Reg::ECX).unwrap(), UNTOUCHED, "x64 {x64}: the caller ran on after its process ended");
    }
}
