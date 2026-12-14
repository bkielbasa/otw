//! The OTW kernel.
//!
//! Everything needed to run a program that is independent of any API it
//! calls: PE images and their loading ([`pe`], [`loader`], [`iat`]), the CPU
//! and processes ([`cpu`]), scheduling ([`scheduler`]), the guest address
//! space ([`memory`]), and structured exception dispatch ([`eh`]).
//! The kernel does not know Win32: imports that are not bound to genuine DLL
//! code reach the environment subsystem through the system call interface.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod contain;
pub mod context64;
pub mod context_arm64;
#[cfg(feature = "emulator")]
pub mod cpu;
#[cfg(feature = "emulator")]
pub mod cpu_arm64;
pub mod eh;
pub mod heap;
pub mod iat;
pub mod layout;
pub mod image;
pub mod loader;
pub mod lock;
pub mod memory;
pub mod pe;
pub mod recent;
pub mod resources;
// Memory sized by a program (#348): `otw-platform`'s, here where it was.
pub use crate::platform::sized;
#[cfg(feature = "emulator")]
pub mod scheduler;
#[cfg(feature = "emulator")]
pub mod space;
pub mod symbols;
pub mod syscall;
pub mod unwind_arm64;

/// `OTW_STUB_MISSING` (set, and not `0`): a function a built-in system DLL
/// lacks returns 0 (and is named in the log) instead of ending the
/// program, to see what comes next.
pub fn stub_missing() -> bool {
    std::env::var("OTW_STUB_MISSING").is_ok_and(|value| value != "0")
}
