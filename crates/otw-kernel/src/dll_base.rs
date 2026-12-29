//! Where an x64 process has the DLLs linked above 4 GiB (#2739): at the
//! top of the low 4 GiB, under NTDLL's image.
//!
//! OTW knows a module by a 32-bit base, so such a DLL cannot stay where it
//! was linked: it is relocated below 4 GiB. It must not be low there. Code
//! of a 64-bit program may rely on an address in or near one of its DLLs
//! not fitting a signed 32-bit number, as none does on Windows. .NET 11's
//! JIT does: a cell it calls through that both fits one and lies within
//! 2 GiB of coreclr.dll makes it give up on the method and compile it
//! again without optimisation.
//!
//! So from 2 GiB up is not enough: the .NET runtime takes all that is
//! within 2 GiB of coreclr.dll as near, and a process's allocations are
//! from [`POOL_BASE`] up. From [`DLL_WINDOW`] up no DLL is within 2 GiB of
//! memory below the import thunks, and what the runtime then puts right
//! behind coreclr.dll is above 2 GiB too. The whole layout is described in
//! [`super::layout`].
//!
//! [`POOL_BASE`]: super::memory::POOL_BASE

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::iat::THUNK_BASE;
use super::memory::{first_free, NTDLL_HANDLE, SYSTEM_SPAN32};
use super::pe::{PeImage, IMAGE_FILE_MACHINE_AMD64};

/// The start of the DLLs' window, which ends at NTDLL's image: 255 MiB.
pub const DLL_WINDOW: u32 = 0xF000_0000;

/// What the .NET runtime counts as near one of its DLLs.
const REACH: u64 = 0x7FFF_0000;
const _: () = assert!(DLL_WINDOW as u64 - REACH > THUNK_BASE as u64);

/// Where a place is looked for, in turn, each from there up to NTDLL's
/// image. After the window what is right below it, a step at a time, so
/// that the room above 2 GiB stays whole for large reservations; never
/// among the handles of the system DLLs, which are numbers in that range
/// with no memory behind them.
const STARTS: [u32; 4] = [DLL_WINDOW, 0xE000_0000, 0xD000_0000, SYSTEM_SPAN32.end];

/// Whether `image` is a DLL that goes there: an x64 one linked above
/// 4 GiB that can be relocated. One linked below 4 GiB gets the address it
/// asks for, as before, and one without relocations (of resources only)
/// has no code.
pub fn wanted(image: &PeImage) -> bool {
    image.is64
        && image.machine == IMAGE_FILE_MACHINE_AMD64
        && image.preferred_base > u64::from(u32::MAX)
        && image.relocations.is_some()
        && image.is_dll()
}

/// The place for a DLL of `size` bytes in a process whose memory has
/// `taken` ([start, end) ranges). None: no room up there, and the DLL goes
/// where there is some.
pub fn place(size: u32, taken: &[(u64, u64)]) -> Option<u32> {
    STARTS.iter().find_map(|&start| first_free(taken, start.into(), size.into(), NTDLL_HANDLE.into())).map(|base| base as u32)
}

#[cfg(test)]
#[path = "dll_base_tests.rs"]
mod tests;
