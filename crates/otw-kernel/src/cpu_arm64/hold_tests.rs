//! Tests of a thread held suspended, as ARM64 code (`cpu::hold_tests` for
//! x86).

use super::*;
use super::emulate::emulate;
use crate::syscall::held::{EndedWhileHeld, LetGoAndEnds};

/// #2893: a thread let go from its suspension as its process ends does
/// not run on (`cpu::end_tests`). The loop is finite: a stop that is lost
/// fails the test, it does not hang it.
#[test]
fn a_thread_let_go_as_its_process_ends_does_not_run_on() {
    const CODE: u64 = 0x0040_0000;
    const UNTOUCHED: u64 = 0x2893;
    // mov x0, #1000; dec: subs x0, x0, #1; b.ne dec
    const LOOP: [u32; 3] = [0xD280_7D00, 0xF100_0400, 0x54FF_FFE1];
    let id = 0x2893_8004;
    let process = ProcessShared::new(true);
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    let ended = process.clone();
    let flags = {
        let mut state = state.borrow_mut();
        (state.worker, state.running, state.cursor) = (true, vec![id], Some(cursor));
        state.subsystem = Some(Rc::new(LetGoAndEnds { thread: id, ends: Box::new(move || ended.end()) }));
        state.flags.clone()
    };
    process.space.register(cursor, uc.get_handle() as usize, flags.clone());
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    for (index, word) in LOOP.iter().enumerate() {
        uc.mem_write(CODE + 4 * index as u64, &word.to_le_bytes()).unwrap();
    }
    uc.reg_write(Reg::X0, UNTOUCHED).unwrap();
    crate::suspend::suspend(id);
    flags.look_first();

    assert_eq!(emulate(&mut uc, &state, CODE, CODE as u32 + 12, 0, 0), Ok(()));
    assert!(!crate::suspend::asked(id), "it was held and let go");
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), UNTOUCHED, "it ran on after its process ended");
    crate::suspend::forget(id);
}

/// #2794: a thread in its own code is suspended and its process ended
/// before the thread looked: one interrupt says both, and the thread held
/// still sees the end.
#[test]
fn a_thread_suspended_and_ended_at_once_is_not_held_for_good() {
    const CODE: u64 = 0x0040_0000;
    let mut id = 0x2777_8000;
    for (parallel, worker) in [(true, false), (true, true), (false, false)] {
        id += 4;
        let process = ProcessShared::new(parallel);
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let calls = Rc::new(EndedWhileHeld::new(id));
        {
            let mut state = state.borrow_mut();
            (state.worker, state.running) = (worker, vec![id]);
            state.subsystem = Some(calls.clone());
        }
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags.clone());
        map_in(&mut uc, &state, CODE, 0x1000).unwrap();
        // b .
        uc.mem_write(CODE, &0x1400_0000u32.to_le_bytes()).unwrap();
        *flags.stall.lock().unwrap() = Some(calls.suspends_and_ends(process.space.clone()));

        assert_eq!(emulate(&mut uc, &state, CODE, CODE as u32 + 4, 0, 0), Ok(()));
        let case = format!("parallel {parallel}, worker {worker}");
        assert_eq!(calls.rounds.get(), 1, "{case}: held on after its process ended");
        let code = if worker { *process.exit_request.lock().unwrap() } else { state.borrow().exit_code };
        assert_eq!(code, Some(EndedWhileHeld::CODE), "{case}");
        crate::suspend::forget(id);
        process.space.detach(cursor);
    }
}
