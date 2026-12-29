//! Where a program linked without relocations goes (#2652): exactly where
//! it was linked, or nowhere.
//!
//! OTW keeps nothing above 4 GiB when a process starts, so every address
//! there is free for the program. Such a program is mapped a second time
//! below 4 GiB ([`low_view`]), since the subsystem knows a module by a
//! 32-bit base. The two views' low halves need not be the same: a program
//! linked at 0x1_0000_0000 (Free Pascal's default) has a low half of 0,
//! where no view can be. Between the views goes
//! `win32::vmem::images::internal_address` and its opposite,
//! `public_address`.
//!
//! Below 4 GiB OTW does keep places of its own ([`taken`]); a program that
//! can only run on one of them ends as one on Windows' own memory there
//! does (`scripts/windows-oracle/notes/base2652.md`): CreateProcess starts
//! it, and its exit code is STATUS_CONFLICTING_ADDRESSES.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::iat::THUNK_BASE;
use super::layout::SENTINEL_BASE;
use super::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, LARGE_ADDRESS_START, NTDLL_HANDLE, POOL_BASE, SEPARATE_BASE};
use super::pe::{PeError, PeImage, IMAGE_FILE_MACHINE_AMD64};

/// What a process ends with whose program cannot have its place.
pub const STATUS_CONFLICTING_ADDRESSES: u32 = 0xC000_0018;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
/// Reservations, and so images, start on these.
const GRANULARITY: u64 = 0x1_0000;
/// The end of a 64-bit program's part of the address space (its last
/// 64 KiB are never given).
const USER_END64: u64 = 0x7FFF_FFFF_0000;
/// Room kept after a program's low view, for what OTW lays out behind its
/// image (its command line and the variables it imports, `Image::load`).
const BEHIND: u64 = 0x10_0000;

fn whole(size: u32) -> u64 {
    (u64::from(size) + GRANULARITY - 1) & !(GRANULARITY - 1)
}

/// Where below 4 GiB a 64-bit program linked without relocations at
/// `preferred` (above 4 GiB) is mapped too. At that base cut to 32 bits
/// where the 64-bit layout has room there (#129), else at the start of
/// the window of separate views (`SEPARATE_BASE`), which runs up to the
/// pool. Worked out from the header alone, so whoever sees the header
/// knows both views. None for DLLs and other machines, a base Windows
/// would not map either, and an image too large for the window (511 MiB).
pub fn low_view(machine: u16, is_dll: bool, preferred: u64, size_of_image: u32) -> Option<u32> {
    let size = whole(size_of_image);
    if machine != IMAGE_FILE_MACHINE_AMD64
        || is_dll
        || preferred <= u64::from(u32::MAX)
        || preferred % GRANULARITY != 0
        || size == 0
        || preferred.checked_add(size)? > USER_END64
    {
        return None;
    }
    let cut = preferred as u32;
    let (low, end) = (u64::from(cut), u64::from(cut) + size);
    let heap = (u64::from(HEAP64_EXTRA_BASE), u64::from(HEAP64_EXTRA_BASE) + u64::from(HEAP64_EXTRA_SIZE));
    if cut >= SEPARATE_BASE && end <= u64::from(SENTINEL_BASE) && (end <= heap.0 || low >= heap.1) {
        return Some(cut);
    }
    (u64::from(SEPARATE_BASE) + size + BEHIND <= u64::from(POOL_BASE)).then_some(SEPARATE_BASE)
}

/// The bases [`low_view`] can give for a program at `preferred`.
pub fn low_views(preferred: u64) -> [u32; 2] {
    [preferred as u32, SEPARATE_BASE]
}

/// The places below 4 GiB no program can have, [start, end): the first
/// 64 KiB, what OTW puts at fixed addresses in every process, and for a
/// 32-bit program everything from 2 GiB up unless it is marked large
/// address aware.
fn taken(is64: bool, large_address_aware: bool) -> &'static [(u64, u64)] {
    const LOWEST: (u64, u64) = (0, GRANULARITY);
    // The sentinel, the import thunks, KUSER_SHARED_DATA and the first
    // thread's block, up to 2 GiB and a little.
    const FIXED: (u64, u64) = (SENTINEL_BASE as u64, LARGE_ADDRESS_START + GRANULARITY);
    const _: () = assert!(THUNK_BASE as u64 >= FIXED.0 && (THUNK_BASE as u64) < FIXED.1);
    if is64 {
        const HEAP: (u64, u64) = (HEAP64_EXTRA_BASE as u64, HEAP64_EXTRA_BASE as u64 + HEAP64_EXTRA_SIZE as u64);
        &[LOWEST, HEAP, FIXED, (NTDLL_HANDLE as u64, 1 << 32)]
    } else if large_address_aware {
        &[LOWEST, FIXED]
    } else {
        &[LOWEST, (FIXED.0, 1 << 32)]
    }
}

/// Whether `image` can only run where it was linked and that is a place
/// it cannot have. Windows starts the process of such a program, which
/// ends at once with [`STATUS_CONFLICTING_ADDRESSES`].
pub fn conflicts(image: &PeImage) -> bool {
    if image.relocations.is_some() || image.entry_rva == 0 {
        return false;
    }
    let base = image.preferred_base;
    if base > u64::from(u32::MAX) {
        // (One that has no low view was refused as it was parsed.)
        return image.high_base().is_none();
    }
    let end = base + whole(image.size_of_image);
    let taken = taken(image.is64, image.large_address_aware());
    base % GRANULARITY != 0 || taken.iter().any(|&(start, stop)| base < stop && start < end)
}

/// The error CreateProcess fails with for the program parsed as `image`:
/// linked without relocations at an address that is not on a 64 KiB
/// boundary, it is no program at all.
pub fn refused(image: &Result<PeImage, PeError>) -> Option<u32> {
    let base = match image {
        Ok(image) if conflicts(image) => image.preferred_base,
        Err(PeError::NoPlaceAtBase(base)) => *base,
        _ => return None,
    };
    (base % GRANULARITY != 0).then_some(ERROR_BAD_EXE_FORMAT)
}

#[cfg(test)]
#[path = "link_base_tests.rs"]
mod tests;
