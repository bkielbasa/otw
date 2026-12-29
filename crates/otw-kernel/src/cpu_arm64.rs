//! ARM64 (`0xAA64`) CPU backend backed by Unicorn `Arch::ARM64`.
//!
//! Maps ARM64 PE32+ executables and companion DLLs into [`AddressSpace`],
//! installs `svc #0` IAT thunks at `THUNK_BASE` and `svc #1` callback/yield
//! sentinels at `SENTINEL_BASE`, sets `X18` to the thread's 64-bit TEB, and
//! routes system calls, DEP/memory faults, and multi-CPU worker threads
//! through [`SystemCalls`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use unicorn_engine::{
    uc_error,
    unicorn_const::{Arch, HookType, MemType, Mode, SECOND_SCALE},
    RegisterARM64 as Reg, Unicorn,
};

use super::{
    context_arm64,
    cpu::{insn_slice, start_slice, EngineLevels, HostStack, RunError, RunResult, StrandLink, TEB64_SIZE},
    iat::THUNK_BASE,
    image::{Image, EXCEPTION_DISPATCHER, KERNEL_DLL, THREAD_RETURN},
    layout::{SENTINEL_BASE, TIB_BASE},
    lock::BigLock,
    memory::{self, GuestMemory, ThreadRun, HEAP_BASE, HEAP_SIZE},
    pe::IMAGE_FILE_MACHINE_ARM64,
    space::{AddressSpace, Cursor},
    stack::FirstStack,
    syscall::SystemCalls,
};

// The sibling modules the units name as `super::...`.
use super::{contain, iat, levels, lock, pe, space, strand, suspend, syscall, terminate};

mod build;
mod emulate;
mod fault;
mod guest_calls;
mod guest_memory;
mod hooks;
mod process;
mod registers;
mod state;
mod thread_setup;
mod workers;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod high_stack_tests;
#[cfg(test)]
mod detour_tests;
#[cfg(test)]
mod stack_tests;
#[cfg(test)]
mod raise_tests;
#[cfg(test)]
mod hold_tests;
#[cfg(test)]
mod leave_tests;
#[cfg(test)]
mod float_tests;
pub use self::process::*;
use self::{build::*, emulate::*, fault::*, guest_calls::*, hooks::*, registers::*, state::*, thread_setup::*, workers::*};

const POOL_START: u64 = memory::POOL_BASE as u64;
const POOL_END: u64 = memory::NTDLL_HANDLE as u64;
const PAGE_SIZE: u32 = 0x1000;
const YIELD_ADDRESS: u32 = SENTINEL_BASE + 0x100;
const THREAD_STOP: u32 = SENTINEL_BASE + 0x200;
const MAX_INSTRUCTIONS: usize = 0;
const TIMEOUT_SECONDS: u64 = 0;
const MAX_CALLBACK_DEPTH: usize = 48;

/// AArch64 `svc #0` and `svc #1` encodings (little-endian u32).
const INSN_SVC_0: u32 = 0xD400_0001;
const INSN_SVC_1: u32 = 0xD400_0021;
/// AArch64 `CPACR_EL1.FPEN = 0b11` (bits 21:20).
const CPACR_FPEN_ALL: u64 = 3 << 20;
/// Windows `STATUS_STACK_BUFFER_OVERRUN` (`__fastfail` / `brk #0xf003`).
use crate::eh::STATUS_STACK_BUFFER_OVERRUN;
/// Windows `STATUS_ILLEGAL_INSTRUCTION`.
const STATUS_ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;

fn align_down(value: u32, alignment: u32) -> u32 {
    value & !(alignment - 1)
}

fn align_up(value: u32, alignment: u32) -> u32 {
    align_down(value.wrapping_add(alignment - 1), alignment)
}

fn read_guest_u32(uc: &Unicorn<'_, ()>, va: u32) -> Result<u32, uc_error> {
    let mut bytes = [0u8; 4];
    uc.mem_read(va as u64, &mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn abort(state: &Rc<RefCell<RunState<'_>>>, uc: &mut Unicorn<'_, ()>, message: String) {
    state.borrow_mut().error = Some(message);
    let _ = uc.emu_stop();
}
