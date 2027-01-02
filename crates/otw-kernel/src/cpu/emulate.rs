//! Running guest code: one run of the engine, and threads and processes ending or held in it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Run one emulation level, raising CPU faults as guest exceptions and
/// continuing in the dispatcher until the level ends.
/// Where the running thread ends now, if TerminateThread was called on
/// it (#582), or ExitThread by it inside a callback (#2655): as a thread,
/// with its process (the first thread alone on the CPU), or first out of
/// the callback it is in.
pub(super) fn terminated_here(state: &RunState<'_>) -> Option<super::terminate::Ends> {
    if !super::terminate::any() {
        return None;
    }
    let id = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
    let code = super::terminate::code_of(id)?;
    Some(super::terminate::ends(code, state.worker, state.running.len().saturating_sub(1), state.levels.len()))
}

/// At a call's thunk: the running thread, if TerminateThread was called on
/// it, ends here (#582), as one whose start routine returned (or its
/// process, as one that called ExitProcess); inside a callback just that
/// level ends, and the thunk of the call that made it comes here next
/// (#2655). Whether it does.
pub(super) fn end_terminated(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    let ends = terminated_here(&state.borrow());
    if ends.is_some() {
        forget_resume(state);
    }
    match ends {
        Some(super::terminate::Ends::Thread(code)) => {
            state.borrow_mut().thread_signal = Some(ThreadSignal::Exit(code));
            let _ = uc.reg_write(Reg::EIP, THREAD_STOP as u64);
            true
        }
        Some(super::terminate::Ends::First(code)) => {
            let code = first_thread_ends(uc, state, code);
            end_process(state, code);
            let _ = uc.emu_stop();
            true
        }
        Some(super::terminate::Ends::Level(_)) => {
            let _ = uc.reg_write(Reg::EIP, SENTINEL_BASE as u64);
            true
        }
        None => false,
    }
}

/// The running thread ends: an exception of its own on the way to a
/// handler goes nowhere. (The state is all threads' that take turns.)
pub(super) fn forget_resume(state: &Rc<RefCell<RunState<'_>>>) {
    let mut state = state.borrow_mut();
    state.resume = None;
    state.resume_full = None;
}

/// The first thread ends as a thread, with `code` (#594): the process
/// goes on while it has other threads (the subsystem runs them, or waits
/// for them, until none is left). With the lock. The process's exit
/// code: the last thread's.
pub(super) fn first_thread_ends(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, code: u32) -> u32 {
    let calls = state.borrow().subsystem.clone();
    let Some(calls) = calls else { return code };
    let mut memory = UnicornGuestMemory { uc, run: Some(state) };
    calls.first_thread_ended(&mut memory, code)
}

/// The running thread returned `code` from its start routine: the
/// subsystem tells the process's DLLs (#2620). Whether the process ended
/// in there. With the lock.
pub(super) fn thread_returned(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, code: u32) -> bool {
    let calls = state.borrow().subsystem.clone();
    let Some(calls) = calls else { return false };
    let mut memory = UnicornGuestMemory { uc, run: Some(state) };
    if let Some(code) = calls.thread_returned(&mut memory, code) {
        end_process(state, code);
    }
    memory.stopping()
}

/// The process ends with `code`, from its first thread (a CPU of its
/// own's: what another thread asked for first stands, ExitProcess on a
/// thread run nested in the first one's wait or on a CPU of its own
/// while the first waited for the last thread, #594).
pub(super) fn end_process(state: &Rc<RefCell<RunState<'_>>>, code: u32) {
    let mut s = state.borrow_mut();
    let request = if s.worker { None } else { *s.process.exit_request.lock().unwrap_or_else(|p| p.into_inner()) };
    let code = s.exit_code.or(request).unwrap_or(code);
    s.exit_code = Some(code);
}

/// The thread this CPU runs now.
pub(super) fn running_thread(state: &RunState<'_>) -> u32 {
    state.running.last().copied().unwrap_or_else(|| state.process.first_thread())
}

/// SuspendThread on the thread this CPU runs, which is in its own code
/// (stopped there, or about to go back to it as a call returns), on a CPU
/// of its own (#642): it stops here until it is resumed, its registers
/// left in `suspend` for GetThreadContext and the crash dump, and goes on
/// from those SetThreadContext gave it, if it did. Its process ending or
/// TerminateThread on it end the stop too (the caller looks at those
/// next). Threads taking turns on one CPU are not held here: they are
/// not run while suspended (the subsystem's scheduler) and stop in their
/// waits. Whether it stopped.
pub(super) fn hold_if_suspended(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    if !super::suspend::any() && !super::suspend::any_parked() {
        return false;
    }
    let (id, x64, process, worker) = {
        let s = state.borrow();
        (running_thread(&s), s.x64, s.process.clone(), s.worker)
    };
    if !process.parallel {
        return false;
    }
    let ending = || process.ending.load(Ordering::SeqCst) || (!worker && (state.borrow().exit_code.is_some() || process.exit_request.lock().is_ok_and(|r| r.is_some())));
    if !super::suspend::holds(id, ending()) {
        // (Registers it left in a wait of a call that has returned.)
        super::suspend::unpark(id);
        return false;
    }
    let full = if x64 { read_full(uc) } else { read_full32(uc) };
    super::suspend::park(id, full, false);
    while super::suspend::holds(id, ending()) {
        serve_while_held(uc, state);
        ended_while_held(uc, state);
        // (Without the lock, if this thread has it: at a call's return.)
        memory::idle_wait(std::time::Duration::from_millis(1));
    }
    if let Some(full) = super::suspend::unpark(id) {
        let _ = if x64 { write_full(uc, &full) } else { write_full32(uc, &full) };
    }
    super::hwbreak::sync(uc, state);
    true
}

/// As [`hold_if_suspended`], for the first thread of a process whose
/// threads take turns on one CPU, stopped in its own code: it runs the
/// others, so nothing else keeps it from running on (#1545). Another
/// process that suspended it (a debugger, a crash handler) found its code
/// still running, and a loop with no calls in it never answered what that
/// process then asked. The others have their turns meanwhile, its
/// registers its own where they look for them (not in `suspend`).
pub(super) fn hold_first_if_suspended(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    if !super::suspend::any() {
        return;
    }
    let (id, x64) = {
        let s = state.borrow();
        if s.process.parallel || s.running.len() > 1 {
            return;
        }
        (running_thread(&s), s.x64)
    };
    let ending = || {
        let s = state.borrow();
        s.exit_code.is_some() || s.error.is_some() || s.resume.is_some() || s.process.exit_request.lock().is_ok_and(|r| r.is_some())
    };
    while super::suspend::holds(id, ending()) {
        let full = if x64 { read_full(uc) } else { read_full32(uc) };
        super::suspend::park(id, full, false);
        serve_while_held(uc, state);
        ended_while_held(uc, state);
        if let Some(full) = super::suspend::unpark(id) {
            let _ = if x64 { write_full(uc, &full) } else { write_full32(uc, &full) };
        }
        if ending() {
            break;
        }
        let lock = state.borrow().process.lock.clone();
        {
            let _hold = super::lock::Hold::new(&lock);
            have_others_run(uc, state);
        }
        memory::idle_wait(std::time::Duration::from_millis(1));
    }
    super::hwbreak::sync(uc, state);
}

/// The running thread, stopped in its own code, lets the others of its
/// process that can go on have their turns. With the lock.
fn have_others_run(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    let Some(calls) = state.borrow().subsystem.clone() else { return };
    state.borrow_mut().own_code = true;
    calls.slice_ended(&mut UnicornGuestMemory { uc, run: Some(state) });
    state.borrow_mut().own_code = false;
    refresh_shared_clock(state);
}

/// Another process may end this one while its thread is held suspended
/// (TerminateProcess: a debugger that gives up its target): the CPU was
/// asked to look (`interrupt`), and it is this thread that runs it. It
/// slept on, and the process never ended (#1545).
pub(super) fn ended_while_held(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    let (flags, process, worker) = {
        let s = state.borrow();
        (s.flags.clone(), s.process.clone(), s.worker)
    };
    if !flags.interrupt.swap(false, Ordering::SeqCst) {
        return;
    }
    let _hold = super::lock::Hold::new(&process.lock);
    let Some(calls) = state.borrow().subsystem.clone() else { return };
    let Some(code) = calls.interrupted(&mut UnicornGuestMemory { uc, run: Some(state) }) else { return };
    if worker {
        process.exit_request.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(code);
        process.ending.store(true, Ordering::SeqCst);
    } else {
        state.borrow_mut().exit_code.get_or_insert(code);
    }
    // (Held as a call returned, it does not go back to its code either.)
    process.space.interrupt();
}

/// A thread held suspended (in its own code on a CPU of its own, or
/// created suspended) serves what other processes asked of its process's
/// memory, with the process's lock (taken again if it has it: at a call's
/// return), so that a process whose threads are all suspended answers, as
/// on Windows (#1528).
///
/// The subsystem is one `Rc` shared by all of the process's host threads
/// (`SendBox`): its count is not atomic, so it is cloned and dropped only
/// with the lock. Cloned before the lock was taken (and dropped after it
/// was given up), a held thread's count changes raced the other threads'
/// clones and drops (every call clones it): a lost one freed the
/// subsystem while in use, and glibc aborted on its heap (#1572). The
/// thread's own `uc` and `state` are its alone.
pub(super) fn serve_while_held(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    let lock = state.borrow().process.lock.clone();
    let _hold = super::lock::Hold::new(&lock);
    // (Dropped before `_hold` gives the lock up.)
    let Some(calls) = state.borrow().subsystem.clone() else { return };
    refresh_shared_clock(state);
    let mut memory = UnicornGuestMemory { uc, run: Some(state) };
    calls.serve_requests(&mut memory);
}

pub(super) fn emulate(
    uc: &mut Unicorn<'_, ()>,
    state: &Rc<RefCell<RunState<'_>>>,
    begin: u64,
    until: u32,
    timeout: u64,
    count: usize,
) -> Result<(), uc_error> {
    // Guest code runs without the subsystem lock (other threads of the
    // process may be in the system meanwhile).
    let lock = state.borrow().process.lock.clone();
    let flags = state.borrow().flags.clone();
    sync_space(uc, state);
    refresh_shared_clock(state);
    // (Execute breakpoints set meanwhile, #1106.)
    super::hwbreak::sync(uc, state);
    let run = |uc: &mut Unicorn<'_, ()>, from: u64| {
        let mut depth = lock.release_all();
        let mut pc = from;
        // The page last let run, and the rights' generation after: denied
        // there again with nothing changed since, it is not DEP's doing.
        let mut last_grant: Option<(u64, u64)> = None;
        let result = loop {
            flags.in_guest.store(true, Ordering::SeqCst);
            // Changes made before this CPU counted as running guest code.
            sync_space(uc, state);
            if let Some(slot) = state.borrow().denied_fetch.as_ref() {
                slot.store(super::space::NO_FETCH, Ordering::SeqCst);
            }
            let interpreter = state.borrow().interpreter.clone().filter(|_| timeout == 0 && count == 0);
            let ran = match interpreter {
                Some(interpreter) => super::interpret::run_guest(uc, state, &interpreter, pc, until as u64),
                None => flags.run_guest(uc, pc, until as u64, timeout, count),
            };
            let result = ran.unwrap_or_else(|| {
                let reg = if state.borrow().x64 { Reg::RIP } else { Reg::EIP };
                let _ = uc.reg_write(reg, pc);
                Ok(())
            });
            flags.in_guest.store(false, Ordering::SeqCst);
            // DEP stopped code: run it if it is code, else an access
            // violation (execute).
            // DEP: the TLB would not let a block be fetched (nothing of it
            // ran). Let code run there if it is code and start the block
            // again, else an access violation (execute).
            let denied_page = state.borrow().denied_fetch.as_ref().map(|slot| slot.swap(super::space::NO_FETCH, Ordering::SeqCst)).filter(|&page| page != super::space::NO_FETCH);
            // The block that could not be fetched starts at the restored
            // instruction pointer; the page denied is its first or, for a
            // block that runs on into the next page (wherever in its page
            // it starts), that next one. Anything else is not DEP's (a
            // denied fetch may have been a mere probe).
            let target = (result == Err(uc_error::EXCEPTION)).then(|| {
                let x64 = state.borrow().x64;
                let rip = uc.reg_read(if x64 { Reg::RIP } else { Reg::EIP }).unwrap_or(0);
                denied_target(rip, denied_page?).map(|target| (rip, target))
            }).flatten();
            if std::env::var_os("OTW_TRACE_DEP").is_some() && result.is_err() {
                let rip = program_counter(uc, state.borrow().x64);
                eprintln!("[dep] stopped: {result:?}, denied {denied_page:x?}, rip {rip:#x}, eip {:#x}, target {target:x?}", uc.reg_read(Reg::EIP).unwrap_or(0));
            }
            if let Some((rip, target)) = target {
                lock.reacquire(depth);
                let again = last_grant == Some((target, space_generation(state)));
                // (The shared subsystem's `Rc` is cloned and dropped only
                // with the lock: not left to drop after `release_all`,
                // #1572.)
                let syscalls = if again { None } else { state.borrow().subsystem.clone() };
                let allowed = syscalls.is_some_and(|calls| allow_code(uc, state, &*calls, target));
                depth = lock.release_all();
                if allowed {
                    last_grant = Some((target, space_generation(state)));
                    pc = rip;
                    continue;
                }
                if std::env::var_os("OTW_TRACE_FAULTS").is_some() || std::env::var_os("OTW_TRACE_DEP").is_some() {
                    eprintln!("[dep] code was to run in data at {target:#x}");
                }
                state.borrow_mut().fault = Some(Fault {
                    code: crate::eh::STATUS_ACCESS_VIOLATION,
                    pc: rip,
                    address: rip,
                    params: [8, target],
                    param_count: 2,
                });
            }
            last_grant = None;
            // Stopped to apply another CPU's unmap or service an external event: go on if not ended.
            let (stopped, interrupted) = flags.take_stops(uc);
            // Or stopped because its time slice ran out (#1107).
            let sliced = flags.take_slice(uc) | state.borrow().interpreter.as_ref().is_some_and(|i| i.take_slice());
            if (stopped || interrupted || sliced) && result.is_ok() {
                let (worker, process, x64) = {
                    let s = state.borrow();
                    (s.worker, s.process.clone(), s.x64)
                };
                if worker && process.ending.load(Ordering::SeqCst) {
                    // (Left for the level this one was called from: it
                    // stops as the call returns to it, #2893.)
                    flags.stop.store(true, Ordering::SeqCst);
                    break result;
                }
                if !worker {
                    if let Some(code) = *process.exit_request.lock().unwrap_or_else(|p| p.into_inner()) {
                        lock.reacquire(depth);
                        state.borrow_mut().exit_code = Some(code);
                        depth = lock.release_all();
                        break result;
                    }
                }
                // SuspendThread on a thread running its own code on a CPU
                // of its own (#642): it stops where it was stopped.
                // (The interrupt that stopped it may say that the process
                // was ended as well: left for `ended_while_held` to see.
                // Taken here, the thread was held for good, #2794.)
                flags.interrupt.fetch_or(interrupted, Ordering::SeqCst);
                hold_if_suspended(uc, state);
                hold_first_if_suspended(uc, state);
                let interrupted = flags.interrupt.swap(false, Ordering::SeqCst);
                // TerminateThread on a thread running its own code on a CPU
                // of its own (#582): it ends where it was stopped.
                let ends = terminated_here(&state.borrow());
                // (Inside a callback just that level ends here, #2655.)
                let leaves = matches!(ends, Some(super::terminate::Ends::Level(_)));
                match ends {
                    Some(super::terminate::Ends::Thread(code)) => state.borrow_mut().thread_signal = Some(ThreadSignal::Exit(code)),
                    Some(super::terminate::Ends::First(code)) => {
                        // (The process goes on while it has other
                        // threads, #594: with the lock.)
                        lock.reacquire(depth);
                        let code = first_thread_ends(uc, state, code);
                        end_process(state, code);
                        depth = lock.release_all();
                    }
                    Some(super::terminate::Ends::Level(_)) | None => {}
                }
                let rip = program_counter(uc, x64);
                let done = {
                    let s = state.borrow();
                    leaves
                        || rip == until as u64
                        || s.exit_code.is_some()
                        || s.error.is_some()
                        || s.thread_signal.is_some()
                        || s.fault.is_some()
                        || s.resume.is_some()
                };
                if done {
                    if interrupted && state.borrow().exit_code.is_none() {
                        flags.interrupt.store(true, Ordering::SeqCst);
                        flags.stop.store(true, Ordering::SeqCst);
                    }
                    break result;
                }
                if interrupted {
                    lock.reacquire(depth);
                    let syscalls = state.borrow().subsystem.clone();
                    if let Some(calls) = syscalls {
                        let mut memory = UnicornGuestMemory { uc, run: Some(state) };
                        if let Some(code) = calls.interrupted(&mut memory) {
                            if worker {
                                process.exit_request.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(code);
                                process.ending.store(true, Ordering::SeqCst);
                                process.space.interrupt();
                                depth = lock.release_all();
                                break result;
                            } else if state.borrow().exit_code.is_none() {
                                state.borrow_mut().exit_code = Some(code);
                            }
                        }
                    }
                    let stop_now = {
                        let s = state.borrow();
                        s.exit_code.is_some() || s.error.is_some() || (worker && process.ending.load(Ordering::SeqCst))
                    };
                    depth = lock.release_all();
                    if stop_now {
                        break result;
                    }
                }
                if sliced {
                    // The other threads have their turns (#1107): this
                    // one goes on from here afterwards, unless the
                    // process ended or the thread was ended meanwhile.
                    lock.reacquire(depth);
                    have_others_run(uc, state);
                    let stop_now = {
                        let s = state.borrow();
                        s.exit_code.is_some() || s.error.is_some() || s.thread_signal.is_some() || s.resume.is_some()
                    };
                    depth = lock.release_all();
                    if stop_now {
                        break result;
                    }
                }
                pc = program_counter(uc, x64);
                continue;
            }
            break result;
        };
        lock.reacquire(depth);
        result
    };
    let mut result = run(uc, begin);
    while result.is_err() && deliver_fault(uc, state) {
        let pc = program_counter(uc, state.borrow().x64);
        result = run(uc, pc);
    }
    if result.is_err() {
        let mut run = state.borrow_mut();
        if let Some(fault) = run.fault.take() {
            if run.error.is_none() && run.exit_code.is_none() {
                run.error = Some(format!("invalid memory access: {}", fault.describe()));
            }
        }
    }
    result
}
