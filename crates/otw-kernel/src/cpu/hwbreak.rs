//! Execute breakpoints of the debug registers (#1106) on the Unicorn
//! runner: a code hook at each address a thread's Dr7 arms
//! ([`crate::debugregs`]), raising EXCEPTION_SINGLE_STEP before the
//! instruction there runs, as Windows does (ctx1108.c round 1105, "hw
//! exec ..."): no parameters, the exception's context with Dr6
//! 0xFFFF0FF0 and the breakpoint's bit, Dr7 as the thread reads it, and
//! CONTEXT_DEBUG_REGISTERS in its ContextFlags. Continued with RF set
//! (EFlags bit 16) the instruction runs; without it the breakpoint is hit
//! again at once. (The engine keeps RF until it is written, where a CPU
//! clears it after one instruction: the hook clears it at the thread's
//! own breakpoint. RF left set elsewhere lets that thread's next
//! breakpoint through once.)
//!
//! The hooks follow the table's generation: each engine sets its hooks
//! again when it next starts guest code or returns from a call after any
//! thread's debug registers changed. Data breakpoints and the
//! interpreter (`OTW_X86EMU`) are not done here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::fault::{deliver_fault, Fault, STATUS_SINGLE_STEP};
use super::state::RunState;
use super::workers::HookEntry;
use crate::debugregs;

/// The breakpoint hooks of one engine and the table's generation they
/// were set for.
#[derive(Default)]
pub(super) struct Hooks {
    generation: usize,
    ids: Vec<unicorn_engine::UcHookId>,
}

/// This engine's hooks set again for the debug registers kept now, if
/// they changed since.
pub(super) fn sync(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    let generation = debugregs::generation();
    if state.borrow().breakpoints.generation == generation {
        return;
    }
    let old = std::mem::take(&mut state.borrow_mut().breakpoints.ids);
    for id in old {
        let _ = uc.remove_hook(id);
    }
    let mut ids = Vec::new();
    for address in debugregs::execute_addresses() {
        // SAFETY: only the lifetime changes, as for a thread's host stack
        // (`guest_calls::thread_stack`): the hook keeps the run state
        // alive, and goes with the engine or at the next change.
        let run: Rc<RefCell<RunState<'static>>> = unsafe { std::mem::transmute(state.clone()) };
        let hooked = uc.add_code_hook(address, address, move |uc, pc, _| hit(uc, &run, pc));
        if let Ok(id) = hooked {
            ids.push(id);
        }
        // (Code already translated there calls the new hook.)
        let _ = uc.ctl_remove_cache(address, address + 1);
    }
    let mut run = state.borrow_mut();
    run.breakpoints = Hooks { generation, ids };
}

/// The running thread reached `pc`, where some thread's execute
/// breakpoint is: its own is hit unless RF is set.
fn hit(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, pc: u64) {
    let (thread, x64) = {
        let s = state.borrow();
        (super::emulate::running_thread(&s), s.x64)
    };
    // RF: let through once (the engine keeps RF until written; a CPU
    // clears it after the instruction).
    let eflags = uc.reg_read(Reg::EFLAGS).unwrap_or(0);
    if eflags & debugregs::EFLAGS_RF != 0 {
        if debugregs::execute_hit(thread, pc).is_some() {
            let _ = uc.reg_write(Reg::EFLAGS, eflags & !debugregs::EFLAGS_RF);
        }
        return;
    }
    let Some((bits, registers)) = debugregs::execute_hit(thread, pc) else { return };
    let lock = state.borrow().process.lock.clone();
    let _entry = HookEntry::new(uc, state, &lock);
    state.borrow_mut().fault = Some(Fault { code: STATUS_SINGLE_STEP, pc, params: [0, 0], param_count: 0 });
    if !deliver_fault(uc, state) {
        let _ = uc.emu_stop();
        return;
    }
    // The context the dispatcher was given: its debug registers.
    let loaded = registers.as_loaded(x64);
    let dr6 = loaded.dr6 | bits;
    if x64 {
        let context = uc.reg_read(Reg::RDX).unwrap_or(0);
        let _ = uc.mem_write(context + 0x30, &context_flags(x64).to_le_bytes());
        for (i, value) in [loaded.dr[0], loaded.dr[1], loaded.dr[2], loaded.dr[3], dr6, loaded.dr7].into_iter().enumerate() {
            let _ = uc.mem_write(context + 0x48 + 8 * i as u64, &value.to_le_bytes());
        }
    } else {
        let esp = uc.reg_read(Reg::ESP).unwrap_or(0);
        let mut pointer = [0u8; 4];
        let _ = uc.mem_read(esp + 8, &mut pointer);
        let context = u64::from(u32::from_le_bytes(pointer));
        let _ = uc.mem_write(context, &context_flags(x64).to_le_bytes());
        for (i, value) in [loaded.dr[0], loaded.dr[1], loaded.dr[2], loaded.dr[3], dr6, loaded.dr7].into_iter().enumerate() {
            let _ = uc.mem_write(context + 4 + 4 * i as u64, &(value as u32).to_le_bytes());
        }
    }
}

/// The ContextFlags of a hardware breakpoint's exception context
/// ("flags 0x10005f", x86 "0x1007f"): what the fault's context holds, and
/// CONTEXT_DEBUG_REGISTERS.
pub(super) fn context_flags(x64: bool) -> u32 {
    if x64 { 0x10_005F } else { 0x1_007F }
}
