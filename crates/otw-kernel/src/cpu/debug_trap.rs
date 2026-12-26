//! The one-byte debug trap instruction F1 (INT1, ICEBP), which the engine
//! does not know (#2347): on a CPU it raises #DB with the program counter
//! after it, and Windows gives the program one EXCEPTION_SINGLE_STEP, no
//! parameters, the exception's address and the context's program counter
//! the instruction after it, the trap flag off; a handler that sets the
//! trap flag gets the next step after one instruction more. The same on
//! Server 2025 and 2022, x86 and x64 (scripts/windows-oracle/hang2300.c,
//! section `raise`, run 51865890983; `hang2300-windows.txt` in the Win32
//! crate's testdata). The bare-metal runner raises it so (the CPU's #DB,
//! `abi32::stop_for` for the interpreter's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// INT1.
const DEBUG_TRAP: u8 = 0xF1;

/// The engine stopped at an instruction it calls invalid: if that is F1,
/// its single step is raised in the program, which goes on in the
/// exception dispatcher (true). False for any other, which ends the run
/// as before.
pub(super) fn raised(uc: &mut Unicorn<'_, ()>, state: &Rc<RefCell<RunState<'_>>>, lock: &Arc<BigLock>) -> bool {
    let at = fault_pc(uc);
    let mut code = [0u8];
    if uc.mem_read(at, &mut code).is_err() || code[0] != DEBUG_TRAP {
        return false;
    }
    let _entry = HookEntry::new(uc, state, lock);
    state.borrow_mut().fault = Some(Fault { code: STATUS_SINGLE_STEP, pc: at.wrapping_add(1), params: [0, 0], param_count: 0 });
    deliver_fault(uc, state)
}

#[cfg(test)]
#[path = "debug_trap_tests.rs"]
mod tests;
