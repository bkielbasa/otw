//! x86 CPU backend backed by Unicorn.
//!
//! The loader maps the PE into flat guest memory and patches every IAT slot
//! with a synthetic thunk (`crate::thunk`: instructions a detour may copy, a
//! system call, `ret`), whose system call a code hook intercepts. The hook
//! reads `stdcall` arguments from the guest stack, invokes the Rust API layer,
//! writes EAX, pops the return address and arguments, and resumes at the
//! original return address.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{cell::RefCell, collections::VecDeque, fmt, rc::Rc};

use unicorn_engine::{
    uc_error,
    unicorn_const::{Arch, HookType, MemType, Mode, SECOND_SCALE},
    RegisterX86 as Reg, Unicorn,
};

use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc, Mutex,
};

pub use super::layout::{SENTINEL_BASE, TIB_BASE};
use super::{
    iat::THUNK_BASE,
    lock::BigLock,
    space::{AddressSpace, Cursor},
    image::{Image, EXCEPTION_DISPATCHER, KERNEL_DLL, THREAD_RETURN},
    memory::{self, GuestMemory, ThreadRun, HEAP_BASE, HEAP_SIZE},
    stack::FirstStack,
    syscall::SystemCalls,
};

// The sibling modules the units name as `super::...`.
use super::{contain, cpu_arm64, eh, iat, layout, levels, lock, recent, pe, sized, space, strand, suspend, syscall, terminate};

mod atomics;
#[cfg(test)]
mod atomics_tests;
mod build;
mod cpuid;
mod debug_trap;
mod diagnostics;
mod emulate;
mod fault;
mod guest_calls;
mod guest_memory;
mod hooks;
mod host_stack;
mod hwbreak;
mod interpret;
mod lockless;
mod process;
mod registers;
mod state;
mod thread_setup;
mod win95;
mod workers;
#[cfg(test)]
mod parallel_tests;
#[cfg(test)]
mod stop_tests;
#[cfg(test)]
mod hold_tests;
#[cfg(test)]
mod end_tests;
#[cfg(test)]
mod call_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod nested_tests;
#[cfg(test)]
mod guarded_call_tests;
#[cfg(test)]
mod arg_count_tests;
#[cfg(test)]
mod leave_tests;
#[cfg(test)]
mod slice_tests;
#[cfg(test)]
mod interpret_tests;
#[cfg(test)]
mod high_stack_tests;
#[cfg(test)]
mod discard_tests;
#[cfg(test)]
mod guard_page_tests;
#[cfg(test)]
mod detour_tests;
#[cfg(test)]
mod fp_tests;
#[cfg(test)]
pub(crate) mod stack_tests;
pub use self::{process::*};
pub(crate) use self::{guest_calls::*, host_stack::*, state::*};
use self::{build::*, diagnostics::*, emulate::*, fault::*, hooks::*, registers::*, thread_setup::*, win95::*, workers::*};
pub(crate) use self::atomics::host_atomics;
pub(crate) use self::workers::parallel_threads;
#[cfg(any(test, feature = "testing"))]
pub use self::workers::parallel_threads_here;
pub(crate) use self::cpuid::emulated_features;
#[cfg(test)]
pub(crate) use self::workers::ParallelCpus;




/// The range of a 64-bit process's memory pool (see `AddressSpace`).
const POOL_START: u64 = memory::POOL_BASE as u64;
const POOL_END: u64 = memory::NTDLL_HANDLE as u64;
pub const TIB_SIZE: u32 = 0x1000;
/// A 64-bit thread's TEB (0x1838 bytes) and its process's PEB after it.
pub const TEB64_SIZE: u32 = 0x3000;

/// Minimal global descriptor table. Selector `0x08` points at the TIB page.
const GDT_BASE: u32 = 0x7FFE_C000;
const GDT_SIZE: u32 = 0x1000;
const CODE_SELECTOR: u32 = 0x08;
const DATA_SELECTOR: u32 = 0x10;
const FS_SELECTOR: u32 = 0x18;
const GS_SELECTOR: u32 = 0x20;

/// KERNEL32's `cs: call far [bffbc004]` VMM gates. Unicorn cannot transfer into
/// a real Windows 95 VxD, so these are emulated as synthetic VxD services.
const VXD_GATES: [u32; 5] = [
    0xbff7_10c3,
    0xbff7_13db,
    0xbff7_13e7,
    0xbff7_13f3,
    0xbff9_931f,
];

const PAGE_SIZE: u32 = 0x1000;
/// Top-level emulation runs until EIP reaches this address; a program that
/// yields jumps here, which ends the run like the sentinel ends callbacks.
const YIELD_ADDRESS: u32 = SENTINEL_BASE + 0x100;
/// A thread given the CPU by another runs until EIP reaches this address:
/// it waits again or has ended.
const THREAD_STOP: u32 = SENTINEL_BASE + 0x200;
/// Synthetic Win95 loader state. Real KERNEL32 receives these pointers in a
/// private initialisation block from the Win95 loader; the PE entry point is
/// not a normal DllMain. Providing the same globals lets genuine KERNEL32 code
/// (called through genuine DLL IATs) run without inventing substitute APIs.
const WIN95_STATE_BASE: u32 = 0x7FFE_7000;
const WIN95_STATE_SIZE: u32 = 0x4000;
/// KERNEL32's private 16-bit thunk allocator keeps its free list at FS:[0x10].
/// Each free block is eight bytes: the first dword links to the next block and
/// both dwords are overwritten while the block is allocated.
const LOCAL_HANDLE_LIST_BASE: u32 = WIN95_STATE_BASE + 0x1000;
const LOCAL_HANDLE_COUNT: usize = 512;
/// Zero means "no limit": an interactive guest stays in its message loop until
/// it calls ExitProcess (or a host event stops emulation).
const MAX_INSTRUCTIONS: usize = 0;
/// Zero means "no timeout" for the same reason.
const TIMEOUT_SECONDS: u64 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunResult {
    pub exit_code: u32,
    pub api_calls: usize,
}

#[derive(Debug)]
pub enum RunError {
    Unicorn(&'static str, uc_error),
    Guest(String),
    NoExit,
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Unicorn(operation, error) => {
                write!(f, "CPU backend failed while {operation}: {error:?}")
            }
            RunError::Guest(message) => write!(f, "guest execution error: {message}"),
            RunError::NoExit => write!(f, "guest stopped without calling ExitProcess"),
        }
    }
}

impl std::error::Error for RunError {}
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

/// The stack pointer an API call is made at: RSP whole in a 64-bit
/// program, whose stack may be above 4 GiB (the MSYS2 runtime's, #2059),
/// ESP in a 32-bit one.
fn api_stack_pointer(register: u64, x64: bool) -> u64 {
    if x64 {
        register
    } else {
        register & 0xFFFF_FFFF
    }
}

/// Where stack argument `index` of an API call made at `sp` is: in a
/// 64-bit program above the return address and the 32-byte home area,
/// whole (#2059); in a 32-bit one above the return address, in the low
/// 4 GiB.
fn stack_arg_address(sp: u64, x64: bool, index: usize) -> u64 {
    if x64 {
        sp.wrapping_add(8 + index as u64 * 8)
    } else {
        u64::from((sp as u32).wrapping_add(4 + index as u32 * 4))
    }
}

/// A stack slot at `va`: a qword in a 64-bit program, a dword in a
/// 32-bit one.
fn read_stack_word(uc: &Unicorn<'_, ()>, va: u64, x64: bool) -> Result<u64, uc_error> {
    if x64 {
        let mut bytes = [0u8; 8];
        uc.mem_read(va, &mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    } else {
        read_guest_u32(uc, va as u32).map(u64::from)
    }
}

fn abort(state: &Rc<RefCell<RunState<'_>>>, uc: &mut Unicorn<'_, ()>, message: String) {
    {
        let state = state.borrow();
        let recent = state.process.recent.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(recent) = recent.as_ref() {
            let thread = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
            eprintln!("[calls] {message}; the last calls:\n{}", recent.report(thread));
        }
    }
    state.borrow_mut().error = Some(message);
    let _ = uc.emu_stop();
}
