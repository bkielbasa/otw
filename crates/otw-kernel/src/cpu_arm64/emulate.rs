//! Running ARM64 code: the emulation loop with its stops, resumes and left callback levels.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The thread this CPU runs now.
pub(super) fn running_thread(state: &RunState<'_>) -> u32 {
    state.running.last().copied().unwrap_or_else(|| state.process.first_thread())
}

/// SuspendThread on the thread this CPU runs, in its own code on a CPU of
/// its own (#642), as `cpu::hold_if_suspended`: it stops here until it is
/// resumed, its registers left in `suspend`, and goes on from those
/// SetThreadContext gave it. Whether it stopped.
pub(super) fn hold_if_suspended(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    if !super::suspend::any() && !super::suspend::any_parked() {
        return false;
    }
    let (id, process, worker) = {
        let s = state.borrow();
        (running_thread(&s), s.process.clone(), s.worker)
    };
    if !process.parallel {
        return false;
    }
    let ending = || process.ending.load(Ordering::SeqCst) || (!worker && process.exit_request.lock().is_ok_and(|r| r.is_some()));
    if !super::suspend::holds(id, ending()) {
        super::suspend::unpark(id);
        return false;
    }
    super::suspend::park(id, read_full(uc), false);
    while super::suspend::holds(id, ending()) {
        serve_while_held(uc, state);
        memory::idle_wait(std::time::Duration::from_millis(1));
    }
    if let Some(full) = super::suspend::unpark(id) {
        // (X18 stays the thread's TEB.)
        let teb = process.tib_of(id).unwrap_or(uc.reg_read(Reg::X18).unwrap_or(0) as u32);
        let _ = write_full(uc, &full, teb);
    }
    true
}

/// A thread held suspended serves what other processes asked of its
/// process's memory, as `cpu::serve_while_held` (#1528), touching the
/// shared subsystem's `Rc` only with the lock (#1572).
pub(super) fn serve_while_held(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    let lock = state.borrow().process.lock.clone();
    let _hold = super::lock::Hold::new(&lock);
    // (Dropped before `_hold` gives the lock up.)
    let Some(calls) = state.borrow().subsystem.clone() else { return };
    let mut memory = Arm64GuestMemory { uc, run: Some(state) };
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
    let lock = state.borrow().process.lock.clone();
    let flags = state.borrow().flags.clone();
    sync_space(uc, state);
    let run = |uc: &mut Unicorn<'_, ()>, from: u64| {
        let mut depth = lock.release_all();
        let mut pc = from;
        let mut last_grant: Option<(u64, u64)> = None;
        let result = loop {
            flags.in_guest.store(true, Ordering::SeqCst);
            sync_space(uc, state);
            if let Some(slot) = state.borrow().denied_fetch.as_ref() {
                slot.store(super::space::NO_FETCH, Ordering::SeqCst);
            }
            let result = flags.run_guest(uc, pc, until as u64, timeout, count).unwrap_or_else(|| {
                let _ = uc.reg_write(Reg::PC, pc);
                Ok(())
            });
            flags.in_guest.store(false, Ordering::SeqCst);

            let denied_page = state
                .borrow()
                .denied_fetch
                .as_ref()
                .map(|slot| slot.swap(super::space::NO_FETCH, Ordering::SeqCst))
                .filter(|&page| page != super::space::NO_FETCH);
            let target = (result == Err(uc_error::EXCEPTION))
                .then(|| {
                    let cur_pc = uc.reg_read(Reg::PC).unwrap_or(0);
                    denied_target(cur_pc, denied_page?).map(|target| (cur_pc, target))
                })
                .flatten();
            if let Some((cur_pc, target)) = target {
                lock.reacquire(depth);
                let again = last_grant == Some((target, space_generation(state)));
                // (Cloned and dropped with the lock, #1572.)
                let syscalls = if again { None } else { state.borrow().subsystem.clone() };
                let allowed = syscalls.is_some_and(|calls| allow_code(uc, state, &*calls, target));
                depth = lock.release_all();
                if allowed {
                    last_grant = Some((target, space_generation(state)));
                    pc = cur_pc;
                    continue;
                }
                state.borrow_mut().fault = Some(Fault {
                    code: crate::eh::STATUS_ACCESS_VIOLATION,
                    pc: cur_pc,
                    params: [8, target],
                    param_count: 2,
                });
            }
            last_grant = None;
            let (stopped, interrupted) = flags.take_stops(uc);
            // Or stopped because its time slice ran out (#1107).
            let sliced = flags.take_slice(uc);
            if (stopped || interrupted || sliced) && result.is_ok() {
                let (worker, process) = {
                    let s = state.borrow();
                    (s.worker, s.process.clone())
                };
                if worker && process.ending.load(Ordering::SeqCst) {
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
                hold_if_suspended(uc, state);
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
                let cur_pc = uc.reg_read(Reg::PC).unwrap_or(until as u64);
                let done = {
                    let s = state.borrow();
                    leaves
                        || cur_pc == until as u64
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
                        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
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
                    let syscalls = state.borrow().subsystem.clone();
                    if let Some(calls) = syscalls {
                        state.borrow_mut().own_code = true;
                        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
                        calls.slice_ended(&mut memory);
                        state.borrow_mut().own_code = false;
                    }
                    let stop_now = {
                        let s = state.borrow();
                        s.exit_code.is_some() || s.error.is_some() || s.thread_signal.is_some() || s.resume.is_some()
                    };
                    depth = lock.release_all();
                    if stop_now {
                        break result;
                    }
                }
                pc = uc.reg_read(Reg::PC).unwrap_or(until as u64);
                continue;
            }
            break result;
        };
        lock.reacquire(depth);
        result
    };
    let mut result = run(uc, begin);
    while result.is_err() && deliver_fault(uc, state) {
        let next_pc = uc.reg_read(Reg::PC).unwrap_or(0);
        result = run(uc, next_pc);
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

pub(super) fn apply_resume_full(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, resume: &memory::Resume) -> Result<(), uc_error> {
    let (full, teb) = {
        let mut s = state.borrow_mut();
        (s.resume_full.take(), current_tib(&s))
    };
    match full {
        Some(full) => write_full(uc, &full, teb),
        None => {
            if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
                for (register, value) in [
                    (Reg::X0, eax),
                    (Reg::X19, ebx),
                    (Reg::X1, ecx),
                    (Reg::X2, edx),
                    (Reg::X20, esi),
                    (Reg::X21, edi),
                ] {
                    uc.reg_write(register, value as u64)?;
                }
            }
            uc.reg_write(Reg::X18, teb as u64)?;
            uc.reg_write(Reg::SP, resume.esp as u64)?;
            uc.reg_write(Reg::X29, resume.ebp as u64)?;
            uc.reg_write(Reg::PC, resume.eip as u64)
        }
    }
}

/// As the x86 runner's `leave_left_levels` (#459): a system call at
/// `thunk` from a thread whose stack pointer `sp` is at or above its innermost
/// callback level's boundary, on its own stack, has left that level
/// without returning (CoreCLR going on after a catch). The level ends, and
/// every level it left; the call is made again, with these registers, in
/// the level the thread is in. True when the level ends.
pub(super) fn leave_left_levels(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, thunk: u64, sp: u64) -> bool {
    let (boundary, teb) = {
        let s = state.borrow();
        let Some(&boundary) = s.levels.last() else { return false };
        if s.resume.is_some() || sp < boundary {
            return false;
        }
        (boundary, current_tib(&s))
    };
    let read = |at: u32| {
        let mut bytes = [0u8; 8];
        uc.mem_read(u64::from(at), &mut bytes).ok().map(|_| u64::from_le_bytes(bytes))
    };
    // NT_TIB's StackBase and StackLimit.
    let (Some(base), Some(limit)) = (read(teb + 8), read(teb + 0x10)) else {
        return false;
    };
    if !super::levels::left_level(Some(boundary), sp, limit, base) {
        return false;
    }
    let mut full = read_full(uc);
    full.arm64_pc = thunk;
    let mut s = state.borrow_mut();
    if std::env::var_os("OTW_TRACE_THREADS").is_some() || std::env::var_os("OTW_TRACE_EH").is_some() {
        let thread = s.running.last().copied().unwrap_or_else(|| s.process.first_thread());
        eprintln!("[thread] {thread} left its callback levels {:x?} at sp {sp:#x} (#459): they end, the call at {thunk:#x} is made again", s.levels);
    }
    s.resume = Some(memory::Resume { eip: thunk as u32, esp: sp as u32, ebp: full.arm64_x[29] as u32, regs: None, eflags: None });
    s.resume_full = Some(full);
    drop(s);
    // Finish just this level, as for a resume that belongs further out.
    let _ = uc.reg_write(Reg::PC, u64::from(SENTINEL_BASE));
    true
}

pub(super) fn resume_belongs_here(state: &RunState<'_>, resume: &memory::Resume) -> bool {
    match state.levels.last() {
        Some(boundary) => resume_sp(state, resume) < *boundary,
        None => true,
    }
}

/// A pending resume's stack pointer, whole: from the registers it puts
/// back (`Resume::esp` is SP's low half; the stack may be above 4 GiB,
/// #2059).
pub(super) fn resume_sp(state: &RunState<'_>, resume: &memory::Resume) -> u64 {
    state.resume_full.as_ref().map_or(u64::from(resume.esp), |full| full.arm64_sp)
}

pub(super) fn parallel_threads() -> bool {
    static ENABLE: std::sync::Once = std::sync::Once::new();
    let on = std::env::var_os("OTW_PARALLEL_THREADS").is_some_and(|v| v != "0");
    if on {
        ENABLE.call_once(|| {
            unsafe extern "C" {
                fn otw_set_parallel_cpus(parallel: i32);
            }
            unsafe { otw_set_parallel_cpus(1) };
        });
    }
    on
}
