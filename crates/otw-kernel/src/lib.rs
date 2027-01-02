//! The OTW kernel.
//!
//! Everything needed to run a program that is independent of any API it
//! calls: PE images and their loading ([`pe`], [`loader`], [`iat`]), the CPU
//! and processes ([`cpu`]), scheduling ([`scheduler`]), the guest address
//! space ([`memory`]), and structured exception dispatch ([`eh`]).
//! The kernel does not know Win32: imports that are not bound to genuine DLL
//! code reach the environment subsystem through the system call interface.
//!
//! A crate of its own (#404): it uses nothing of OTW but `otw-platform`.
//! `otw-vm` re-exports it where it was (`otw_vm::kernel`), so the code
//! above it names it `crate::kernel` as before.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;
// `format!`, `vec!`, ... and without std `eprintln!` and the like: the
// macros `otw-platform` exports at its root.
#[allow(unused_imports)]
#[macro_use]
extern crate otw_platform as otw_platform_macros;

/// What OTW needs from the system it runs on; every module names it `std`.
pub use ::otw_platform as platform;

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The x86 interpreter the aarch64 kernel runs x86 and x64 programs with
/// (#1323, #1338), and the hosted runner's interpreter mode (`OTW_X86EMU`).
pub use ::otw_x86emu as x86emu;

pub mod abi32;
/// Each import's argument count, asked once (#2860).
pub mod arg_counts;
/// Each import's stages that said no, kept (#2888).
pub mod routes;
pub mod abi64;
pub mod contain;
pub mod crash;
pub mod context32;
pub mod context64;
pub mod context_arm64;
pub mod context_ex;
pub mod debugregs;
pub mod demand_zero;
pub mod dll_base;
#[cfg(feature = "emulator")]
pub mod cpu;
#[cfg(feature = "emulator")]
pub mod cpu_arm64;
pub mod eh;
pub mod frame_readers;
pub mod heap;
pub mod heap_check;
pub mod iat;
pub mod layout;
pub mod lazy_pages;
pub mod levels;
pub mod image;
pub mod image_file;
pub mod image_memory;
pub mod link_base;
pub mod loader;
pub mod lock;
pub mod lockless;
pub mod memory;
pub mod nesting;
pub mod page_rights;
pub mod pe;
pub mod processor;
pub mod shared_clock;
pub mod x64_features;
#[cfg(test)]
mod x64_features_tests;
pub mod cpu_speed;
#[cfg(test)]
mod cpu_speed_tests;
pub mod clrimage;
pub mod recent;
pub mod resources;
// Memory sized by a program (#348): `otw-platform`'s, here where it was.
pub use crate::platform::sized;
#[cfg(feature = "emulator")]
pub mod scheduler;
#[cfg(feature = "emulator")]
pub mod space;
pub mod stack;
#[cfg(feature = "emulator")]
pub mod strand;
pub mod sxs;
pub mod symbols;
pub mod syscall;
pub mod suspend;
pub mod terminate;
pub mod thunk;
pub mod tls_templates;
pub mod traps;
pub mod unwind_arm64;
pub mod x86guest;
#[cfg(test)]
mod x86guest_tests;

/// `OTW_STUB_MISSING` (set, and not `0`): a function a built-in system DLL
/// lacks returns 0 (and is named in the log) instead of ending the
/// program, to see what comes next.
pub fn stub_missing() -> bool {
    std::env::var("OTW_STUB_MISSING").is_ok_and(|value| value != "0")
}

/// The tests run on a heap that, like the bare-metal kernel's, refuses a
/// block too large to give, and counts a thread's allocations (#348).
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: otw_platform::sized::TestHeap = otw_platform::sized::TestHeap;
