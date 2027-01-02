//! Calls answered without the process's lock, by a thread on a CPU of
//! its own (#2372).
//!
//! Every call through an import's thunk took the process's lock before
//! the hook knew which call it was. Idle Firefox, a host thread per
//! thread, made some 30,000 calls a second and found the lock held on
//! half of its takes; most of those calls (QueryPerformanceCounter,
//! `__WSAFDIsSet`, timeGetTime, a wake-up nobody waits for) need nothing
//! of the process. The subsystem says which imports are such calls
//! ([`Table::learn`], with the lock, the first time each is called) and
//! answers them ([`crate::lockless::Calls`]); the hook asks [`answered`]
//! before it takes the lock.
//!
//! # Why the program's memory is safe to touch here
//!
//! The call reads and writes memory through this CPU's own engine, as
//! the call made with the lock does (`UnicornGuestMemory`): only this
//! host thread changes that engine's map, and memory another thread
//! unmaps stays alive until this CPU has applied the unmap
//! (`space::Change::Unmap` keeps it). All the while the CPU counts as
//! running the program's code (`CpuFlags::in_guest` stays set, as for an
//! instruction of the program's): an unmap's barrier
//! (`AddressSpace::barrier`) stops this engine and waits until it has
//! applied the unmap, which it does once the hook has returned. So an
//! unmap made meanwhile returns, and its range is given out again, only
//! after the call's copy is over: the copy lands before the unmap, as a
//! store of the program's own would. This is the runner's form of the
//! bare-metal kernel's rule (`frame_readers`).
//!
//! # What else the hook does with the lock
//!
//! A stop asked of the CPU (an unmap's barrier, SuspendThread and
//! TerminateThread through `AddressSpace::interrupt`, the process's end)
//! reaches the engine as it does in the program's code and is taken when
//! the hook returns; a call that finds one asked for already goes the
//! usual way. So does a call made where the hook has more to do than the
//! call: the host's window is due its events, the thread left a
//! callback's level, an exception is being resumed, the thread or the
//! process is ending, a trace names every call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::lockless::{Calls, Memory, NOT_HANDLED, UNKNOWN};
use std::sync::atomic::AtomicU8;

/// The most arguments a call answered here takes.
const ARGS: usize = 8;

/// A process's imports as calls answered without its lock: a code for
/// each thunk (`crate::lockless`), any thread's to read.
#[derive(Default)]
pub(crate) struct Table {
    codes: std::sync::OnceLock<Box<[AtomicU8]>>,
    calls: std::sync::OnceLock<Option<Arc<dyn Calls>>>,
}

impl Table {
    /// The call the import at thunk `index` is, and what answers it.
    fn known(&self, index: usize) -> Option<(u8, &Arc<dyn Calls>)> {
        let code = self.codes.get()?.get(index)?.load(Ordering::Acquire);
        if code == UNKNOWN || code == NOT_HANDLED {
            return None;
        }
        Some((code, self.calls.get()?.as_ref()?))
    }

    /// With the lock, as the import at thunk `index` (of `slots`) is
    /// called the usual way: what the subsystem says it is, kept for
    /// its next calls. (A call a test makes fail in the middle,
    /// OTW_TEST_PANIC and OTW_TEST_NO_MEMORY, always goes the usual way.)
    pub(super) fn learn(&self, index: usize, slots: usize, subsystem: &dyn SystemCalls, entry: &iat::IatEntry) {
        let codes = self.codes.get_or_init(|| (0..slots).map(|_| AtomicU8::new(UNKNOWN)).collect());
        let Some(slot) = codes.get(index) else { return };
        if slot.load(Ordering::Relaxed) != UNKNOWN {
            return;
        }
        let calls = self.calls.get_or_init(|| subsystem.lockless_calls());
        let tested = contain::host::test_panic(&entry.name) || contain::host::test_no_memory(&entry.name);
        let code = match subsystem.lockless_code(&entry.dll, &entry.name) {
            _ if calls.is_none() || tested => NOT_HANDLED,
            UNKNOWN => NOT_HANDLED,
            code => code,
        };
        slot.store(code, Ordering::Release);
    }
}

/// Whether a process's calls may go without its lock at all: its
/// threads on CPUs of their own (taking turns on one CPU they do not
/// wait for the lock, and are not all counted where they wait for a
/// wake-up), no trace on that names every call (`traced`: OTW_TRACE_API,
/// OTW_STACK_AT; OTW_LAST_CALLS), and not switched off (OTW_LOCKLESS=0,
/// to measure what it saves).
pub(super) fn enabled(process: &ProcessShared, traced: bool) -> bool {
    process.parallel
        && !traced
        && process.recent.lock().unwrap_or_else(|p| p.into_inner()).is_none()
        && std::env::var_os("OTW_LOCKLESS").is_none_or(|value| value != "0")
}

/// This CPU's memory for a call made without the lock (see the module).
struct Engine<'u, 'uc, 's, 'a> {
    uc: &'u mut Unicorn<'uc, ()>,
    state: &'s RefCell<RunState<'a>>,
}

impl Memory for Engine<'_, '_, '_, '_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        keep_up(self.uc, self.state);
        read_guest(self.uc, va, len)
    }

    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        keep_up(self.uc, self.state);
        self.uc.mem_write(va, bytes).ok()
    }
}

/// Whether nothing waits for the thread at this call but the call (see
/// the module): else it goes the usual way, where the hook looks.
fn undisturbed(state: &RunState<'_>, sp: u64, pump_due: impl FnOnce() -> bool) -> bool {
    let process = &state.process;
    state.resume.is_none()
        && !state.yielding
        && !state.stepping
        && state.thread_signal.is_none()
        && !state.flags.stop.load(Ordering::SeqCst)
        && !state.flags.interrupt.load(Ordering::SeqCst)
        && !process.ending.load(Ordering::SeqCst)
        && !process.dump_due.load(Ordering::Relaxed)
        // (A level the thread left without returning from it, #459.)
        && state.levels.last().is_none_or(|&boundary| sp < boundary)
        && terminated_here(state).is_none()
        // (The first thread: an exit another thread asked for, and the
        // host's window, which it serves every few frames.)
        && (state.worker || process.exit_request.lock().is_ok_and(|request| request.is_none()))
        && (state.pump.is_none() || !pump_due())
}

/// The call through the thunk at `index`, answered without the
/// process's lock if it is one of those (`Table::learn`) and nothing
/// else waits for the thread here (`pump_due`: the host's window is due
/// its events): the answer in the program's registers, back at the
/// call's return address. False: nothing was done, the call goes the
/// usual way.
pub(super) fn answered(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, index: usize, pump_due: impl FnOnce() -> bool) -> bool {
    let written = {
        let s = state.borrow();
        let Some((code, calls)) = s.process.lockless.known(index) else { return false };
        let x64 = s.x64;
        let Some(count) = calls.arg_count(code, x64).filter(|&count| count <= ARGS) else { return false };
        let Ok(register) = uc.reg_read(if x64 { Reg::RSP } else { Reg::ESP }) else { return false };
        let sp = api_stack_pointer(register, x64);
        if !undisturbed(&s, sp, pump_due) {
            return false;
        }
        keep_up(uc, state);
        let Ok(return_address) = read_stack_word(uc, sp, x64) else { return false };
        let mut args = [0u64; ARGS];
        for (index, slot) in args[..count].iter_mut().enumerate() {
            let value = if x64 && index < 4 {
                uc.reg_read([Reg::RCX, Reg::RDX, Reg::R8, Reg::R9][index])
            } else {
                read_stack_word(uc, stack_arg_address(sp, x64, index), x64)
            };
            let Ok(value) = value else { return false };
            *slot = value;
        }
        let started = api_stats::begin();
        s.process.shared_clock.tick_from_host();
        let Some(answer) = calls.answer(code, x64, &args[..count], &mut Engine { uc: &mut *uc, state }) else {
            // (Counted when it is made the long way.)
            api_stats::forget(started);
            return false;
        };
        if let Some(started) = started {
            api_stats::record(&format!("(no lock) {}", calls.name(code).unwrap_or("?")), started, None);
        }
        // As the hook returns from a call: x64, the caller pops; stdcall
        // pops the arguments, a 64-bit result in EDX:EAX.
        if x64 {
            uc.reg_write(Reg::RAX, answer.value)
                .and_then(|()| uc.reg_write(Reg::RSP, sp.wrapping_add(8)))
                .and_then(|()| uc.reg_write(Reg::RIP, return_address))
        } else {
            let high = if answer.wide { uc.reg_write(Reg::EDX, answer.value >> 32) } else { Ok(()) };
            high.and_then(|()| uc.reg_write(Reg::EAX, answer.value & 0xFFFF_FFFF))
                .and_then(|()| uc.reg_write(Reg::ESP, u64::from((sp as u32).wrapping_add(4 + count as u32 * 4))))
                .and_then(|()| uc.reg_write(Reg::EIP, return_address))
        }
    };
    if let Err(error) = written {
        abort(state, uc, format!("could not restore guest registers: {error:?}"));
        return true;
    }
    // (Counted by OTW_TRACE_BLOCKS at this line: the calls that took no lock.)
    std::blocks::note();
    state.borrow_mut().api_calls += 1;
    true
}

#[cfg(test)]
#[path = "lockless_tests.rs"]
mod tests;
