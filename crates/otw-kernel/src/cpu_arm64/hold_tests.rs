//! Tests of a thread held suspended, as ARM64 code (`cpu::hold_tests` for
//! x86).

use super::*;
use super::emulate::emulate;
use crate::syscall::held::EndedWhileHeld;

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
