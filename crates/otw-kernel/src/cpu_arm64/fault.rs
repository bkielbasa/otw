//! Faults of ARM64 code: describing one, delivering it to the program and ending a terminated thread or the process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Fault {
    pub(super) code: u32,
    pub(super) pc: u64,
    pub(super) params: [u64; 2],
    pub(super) param_count: u32,
}

impl Fault {
    pub(super) fn describe(&self) -> String {
        match self.code {
            crate::eh::STATUS_ACCESS_VIOLATION => format!(
                "access violation {} {:#010x} at {:#010x}",
                match self.params[0] {
                    1 => "writing",
                    8 => "executing",
                    _ => "reading",
                },
                self.params[1],
                self.pc
            ),
            code => format!("exception {code:#010x} at {:#010x}", self.pc),
        }
    }
}

/// Where a fault's frame goes below the faulting SP (whole: the stack may
/// be above 4 GiB, #2059): its base, the EXCEPTION_RECORD and the CONTEXT.
pub(super) fn fault_frame_arm64(sp: u64) -> (u64, u64, u64) {
    let size = u64::from(0x200 + context_arm64::RECORD_SIZE + context_arm64::CONTEXT_SIZE);
    let base = sp.wrapping_sub(size) & !0xF;
    let record = base + 0x30;
    let context = (record + u64::from(context_arm64::RECORD_SIZE) + 15) & !15;
    (base, record, context)
}

/// A read or write that faulted on a guard page (#2073), taken as the
/// subsystem says Windows takes it (`SystemCalls::guard_page`): None when
/// the stack grew (PC back at the access, to make it again), else the
/// fault to raise (a guard page's own code).
fn guard_page(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, fault: Fault) -> Option<Fault> {
    let access = fault.code == crate::eh::STATUS_ACCESS_VIOLATION && fault.param_count == 2 && fault.params[0] != 8;
    let syscalls = if access { state.borrow().subsystem.clone() } else { None };
    let Some(calls) = syscalls else { return Some(fault) };
    let answer = {
        let mut memory = Arm64GuestMemory { uc, run: Some(state) };
        calls.guard_page(&mut memory, fault.params[1])
    };
    match answer {
        None => Some(fault),
        Some(0) => {
            let _ = uc.reg_write(Reg::PC, fault.pc);
            None
        }
        Some(code) => Some(Fault { code, ..fault }),
    }
}

pub(super) fn deliver_fault(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) -> bool {
    let (fault, dispatcher) = {
        let mut run = state.borrow_mut();
        if run.error.is_some() || run.exit_code.is_some() {
            return false;
        }
        match run.fault.take() {
            Some(fault) => (fault, run.dispatcher),
            None => return false,
        }
    };
    let Some(fault) = guard_page(uc, state, fault) else {
        // The stack grew: the access again.
        return true;
    };
    {
        let sp = uc.reg_read(Reg::SP).unwrap_or(0);
        let lr = uc.reg_read(Reg::X30).unwrap_or(0);
        let thread = {
            let s = state.borrow();
            s.running.last().copied().unwrap_or_else(|| s.process.first_thread())
        };
        eprintln!(
            "[eh] {} ({}, thread {thread}, sp {sp:#x}, lr {lr:#x})",
            fault.describe(),
            std::thread::current().name().unwrap_or("main"),
        );
    }
    let mut full = read_full(uc);
    full.arm64_pc = fault.pc;
    let (base, record, context) = fault_frame_arm64(full.arm64_sp);
    let params: Vec<u64> = fault.params.iter().take(fault.param_count as usize).copied().collect();
    let delivered = uc
        .mem_write(record, &context_arm64::record(fault.code, 0, fault.pc, &params))
        .and_then(|()| uc.mem_write(context, &context_arm64::encode(&full)))
        .and_then(|()| uc.reg_write(Reg::SP, base))
        .and_then(|()| uc.reg_write(Reg::X0, record))
        .and_then(|()| uc.reg_write(Reg::X1, context))
        .and_then(|()| uc.reg_write(Reg::X30, fault.pc))
        .and_then(|()| uc.reg_write(Reg::PC, dispatcher as u64));
    if dispatcher == 0 || delivered.is_err() {
        state.borrow_mut().error = Some(format!("{} (cannot raise it)", fault.describe()));
        return false;
    }
    true
}

pub(super) fn denied_target(pc: u64, denied_page: u64) -> Option<u64> {
    let page = pc & !0xFFF;
    if denied_page == page {
        Some(pc)
    } else if denied_page == page + 0x1000 {
        Some(denied_page)
    } else {
        None
    }
}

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
            let _ = uc.reg_write(Reg::PC, THREAD_STOP as u64);
            true
        }
        Some(super::terminate::Ends::First(code)) => {
            let code = first_thread_ends(uc, state, code);
            end_process(state, code);
            let _ = uc.emu_stop();
            true
        }
        Some(super::terminate::Ends::Level(_)) => {
            let _ = uc.reg_write(Reg::PC, SENTINEL_BASE as u64);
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
    let mut memory = Arm64GuestMemory { uc, run: Some(state) };
    calls.first_thread_ended(&mut memory, code)
}

/// The running thread returned `code` from its start routine: the
/// subsystem tells the process's DLLs (#2620). Whether the process ended
/// in there. With the lock.
pub(super) fn thread_returned(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, code: u32) -> bool {
    let calls = state.borrow().subsystem.clone();
    let Some(calls) = calls else { return false };
    let mut memory = Arm64GuestMemory { uc, run: Some(state) };
    if let Some(code) = calls.thread_returned(&mut memory, code) {
        end_process(state, code);
    }
    memory.stopping()
}

/// The process ends with `code`, from its first thread (a CPU of its
/// own's: what another thread asked for first stands, #594).
pub(super) fn end_process(state: &Rc<RefCell<RunState<'_>>>, code: u32) {
    let mut s = state.borrow_mut();
    let request = if s.worker { None } else { *s.process.exit_request.lock().unwrap_or_else(|p| p.into_inner()) };
    let code = s.exit_code.or(request).unwrap_or(code);
    s.exit_code = Some(code);
}
