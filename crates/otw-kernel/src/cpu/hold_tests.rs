//! Tests of a thread held suspended on a CPU of its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::syscall::held::{count_while_waiting_for_the_lock, EndedWhileHeld, Serves};

/// #2794: a thread in its own code is suspended and its process ended
/// before the thread looked: the one interrupt it sees says both. It took
/// that interrupt as it stopped, was held with nothing left to tell it of
/// the end, and the process never ended.
#[test]
fn a_thread_suspended_and_ended_at_once_is_not_held_for_good() {
    let mut id = 0x2777_0000;
    for x64 in [false, true] {
        for (parallel, worker) in [(true, false), (true, true), (false, false)] {
            id += 4;
            const CODE: u64 = 0x0040_0000;
            let process = ProcessShared::new(parallel);
            let mut uc = thread_cpu(x64).unwrap();
            let state = Rc::new(RefCell::new(RunState::new(process.clone())));
            let calls = Rc::new(EndedWhileHeld::new(id));
            {
                let mut state = state.borrow_mut();
                (state.x64, state.worker, state.running) = (x64, worker, vec![id]);
                state.subsystem = Some(calls.clone());
            }
            let cursor = process.space.attach(&mut uc);
            state.borrow_mut().cursor = Some(cursor);
            let flags = state.borrow().flags.clone();
            process.space.register(cursor, uc.get_handle() as usize, flags.clone());
            map_in(&mut uc, &state, CODE, 0x1000).unwrap();
            // jmp $
            uc.mem_write(CODE, &[0xEB, 0xFE]).unwrap();
            *flags.stall.lock().unwrap() = Some(calls.suspends_and_ends(process.space.clone()));

            assert_eq!(emulate(&mut uc, &state, CODE, CODE as u32 + 2, 0, 0), Ok(()));
            let case = format!("x64 {x64}, parallel {parallel}, worker {worker}");
            assert_eq!(calls.rounds.get(), 1, "{case}: held on after its process ended");
            let code = if worker { *process.exit_request.lock().unwrap() } else { state.borrow().exit_code };
            assert_eq!(code, Some(EndedWhileHeld::CODE), "{case}");
            crate::suspend::forget(id);
            process.space.detach(cursor);
        }
    }
}

/// #1572: a thread held suspended serves other processes' requests
/// (#1528) with the process's lock, and touches the subsystem's `Rc`
/// (shared by all the process's host threads, its count not atomic) only
/// with it. Cloned before the lock was taken, the held thread's count
/// changes raced the other threads' (each call clones it): a lost one
/// freed the subsystem in use, and glibc aborted on the heap in 7-16 of
/// 90 runs of `suspend_vm`.
#[test]
fn a_held_thread_touches_the_shared_subsystem_only_with_the_lock() {
    for x64 in [false, true] {
        let process = ProcessShared::new(true);
        let lock = process.lock.clone();
        let mut uc = thread_cpu(x64).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let serves = Rc::new(Serves::default());
        let calls: Rc<dyn SystemCalls> = serves.clone();
        state.borrow_mut().subsystem = Some(calls.clone());
        // (This test's two, the state's one: no clone of the held thread's.)
        let seen = count_while_waiting_for_the_lock(&lock, &calls, || serve_while_held(&mut uc, &state));
        assert_eq!(seen, 3, "x64 {x64}: the held thread changed the subsystem's count without the lock");
        assert_eq!(serves.served_with_lock.get(), Some(true), "x64 {x64}: served with the lock");
        assert_eq!(Rc::strong_count(&calls), 3, "x64 {x64}: its clone is dropped");
        assert!(!lock.held(), "x64 {x64}: the lock is given back");
    }
}
