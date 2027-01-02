//! The instructions a program traps with and the trap flag, on the Unicorn
//! runner (#2301): the interrupts the engine reports, raised as
//! [`crate::traps`] says.
//!
//! The one-byte debug trap instruction F1 (INT1, ICEBP) the engine does
//! not know (#2347): on a CPU it raises #DB with the program counter
//! after it, and Windows gives the program one EXCEPTION_SINGLE_STEP, no
//! parameters, the exception's address and the context's program counter
//! the instruction after it, the trap flag off; a handler that sets the
//! trap flag gets the next step after one instruction more. The same on
//! Server 2025 and 2022, x86 and x64 (scripts/windows-oracle/hang2300.c,
//! section `raise`, run 51865890983; `hang2300-windows.txt` in the Win32
//! crate's testdata). The bare-metal runner raises it so (the CPU's #DB,
//! `abi32::stop_for` for the interpreter's).
//!
//! The undefined instructions no CPU runs (`ud2` `0F 0B`, `ud1` `0F B9`,
//! `ud0` `0F FF`, #2617), reported through the same hook: raised at the
//! instruction as STATUS_ILLEGAL_INSTRUCTION without parameters, as on
//! Windows (`trap2301.c`, `popf ud2` and `armed far, ud2`, run
//! 52408664081) and the bare-metal kernels. Instructions a real CPU runs
//! and the engine lacks still end the run as OTW's gap.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::traps::Trap;

/// INT1.
const DEBUG_TRAP: u8 = 0xF1;
/// STATUS_ILLEGAL_INSTRUCTION (`#UD`).
const STATUS_ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
/// The longest instruction a CPU runs.
const LONGEST: usize = 15;

/// Whether `code` starts with an undefined instruction no CPU runs
/// (`ud2` `0F 0B`, `ud1` `0F B9`, `ud0` `0F FF`), after any legacy or REX
/// prefixes.
fn undefined_opcode(code: &[u8], x64: bool) -> bool {
    let is_prefix = |byte: &u8| {
        matches!(byte, 0x26 | 0x2E | 0x36 | 0x3E | 0x64..=0x67 | 0xF0 | 0xF2 | 0xF3)
            || (x64 && matches!(byte, 0x40..=0x4F))
    };
    let prefixes = code.iter().take_while(|byte| is_prefix(byte)).count();
    matches!(code.get(prefixes..prefixes + 2), Some([0x0F, 0x0B | 0xB9 | 0xFF]))
}

/// The engine stopped at an instruction it calls invalid: F1's single step
/// after it (#2347) and the undefined instructions' illegal instruction at
/// them (#2617) are raised in the program, which goes on in the exception
/// dispatcher (true). False for any other (an instruction a CPU runs and
/// the engine lacks), which ends the run as before.
pub(super) fn raised(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, lock: &Arc<BigLock>) -> bool {
    let at = fault_pc(uc);
    let left = (0x1000 - (at & 0xFFF)) as usize;
    let Ok(code) = uc.mem_read_as_vec(at, LONGEST).or_else(|_| uc.mem_read_as_vec(at, left.min(LONGEST))) else {
        return false;
    };
    let x64 = state.borrow().x64;
    let fault = if code.first() == Some(&DEBUG_TRAP) {
        Fault::plain(STATUS_SINGLE_STEP, at.wrapping_add(1))
    } else if undefined_opcode(&code, x64) {
        Fault::plain(STATUS_ILLEGAL_INSTRUCTION, at)
    } else {
        return false;
    };
    let _entry = HookEntry::new(uc, state, lock);
    state.borrow_mut().fault = Some(fault);
    deliver_fault(uc, state)
}

/// Dr6's BS bit: the engine sets it with the trap flag's step, not for
/// `int 1`, which it reports as the same interrupt (#2437).
const DR6_BS: u64 = 0x4000;

/// The engine stopped for the trap flag's step (and forgets it did).
fn stepped(uc: &mut Unicorn<'_, ()>) -> bool {
    let dr6 = uc.reg_read(Reg::DR6).unwrap_or(0);
    if dr6 & DR6_BS == 0 {
        return false;
    }
    let _ = uc.reg_write(Reg::DR6, dr6 & !DR6_BS);
    true
}

/// The engine's interrupt `intno`, the program counter after the
/// instruction for a software one: raised in the program as Windows does
/// (`traps::software_interrupt`; #DE, and #DB for the trap flag a context
/// or popf set, #1562), which goes on in the exception dispatcher (true).
/// False for `int 29h`, for an exception of the engine's that OTW does
/// not raise, and where it could not be raised (the run's error says so).
pub(super) fn interrupted(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, intno: u32) -> bool {
    use crate::abi32::{vector, FAST_FAIL};
    let pc = fault_pc(uc);
    let x64 = state.borrow().x64;
    let fault = match u8::try_from(intno) {
        Ok(vector::DIVIDE) => Fault::plain(crate::eh::STATUS_INTEGER_DIVIDE_BY_ZERO, pc),
        Ok(vector::DEBUG) if stepped(uc) => {
            let mut run = state.borrow_mut();
            if run.service_at == (pc, run.api_calls) {
                // A `syscall` under the trap flag, on its way through its
                // thunk: the step is where the call returns.
                run.stepping = true;
                return true;
            }
            Fault::plain(STATUS_SINGLE_STEP, pc)
        }
        Ok(FAST_FAIL) | Err(_) => return false,
        Ok(n) => {
            let mut bytes = [0u8; 2];
            let int_n = uc.mem_read(pc.wrapping_sub(2), &mut bytes).is_ok() && bytes == [0xCD, n];
            let ax = uc.reg_read(if x64 { Reg::RAX } else { Reg::EAX }).unwrap_or(0);
            let trap = if n == vector::PROTECTION && !int_n {
                // The CPU's own fault, at the instruction (`cli`, a bad
                // selector, #2348).
                match crate::traps::cpu_exception(n, 0, 0, pc, ax, x64) {
                    Trap::Raise(raised) => Trap::Raise(crate::traps::as_privileged(raised, n, 0, x64, |at, len| uc.mem_read_as_vec(at, len).ok())),
                    go_on => go_on,
                }
            } else if int_n || matches!(n, vector::BREAKPOINT | vector::OVERFLOW) {
                // (CC and CE have no byte for their number.)
                crate::traps::software_interrupt(n, pc, ax, x64)
            } else {
                return false;
            };
            match trap {
                Trap::GoOn(at) => return uc.reg_write(if x64 { Reg::RIP } else { Reg::EIP }, at).is_ok(),
                Trap::Raise(raised) => {
                    let mut params = [0; 2];
                    params[..raised.params.len()].copy_from_slice(&raised.params);
                    Fault { code: raised.code, pc: raised.pc, address: raised.address, params, param_count: raised.params.len() as u32 }
                }
            }
        }
    };
    state.borrow_mut().fault = Some(fault);
    deliver_fault(uc, state)
}

/// A call through a thunk returned to the program, made while the trap
/// flag may have been on: the hook goes back to the return address itself,
/// where a CPU single-stepping a system DLL's code reports the DLL's `ret`
/// (`trap2301.c`, "call GetCurrentProcessId"): that step.
pub(super) fn call_done(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>) {
    if uc.reg_read(Reg::EFLAGS).unwrap_or(0) & u64::from(memory::EFLAGS_TF) == 0 {
        return;
    }
    let pc = fault_pc(uc);
    state.borrow_mut().fault = Some(Fault::plain(STATUS_SINGLE_STEP, pc));
    if !deliver_fault(uc, state) {
        let _ = uc.emu_stop();
    }
}

#[cfg(test)]
#[path = "debug_trap_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "trap_step_tests.rs"]
mod step_tests;
