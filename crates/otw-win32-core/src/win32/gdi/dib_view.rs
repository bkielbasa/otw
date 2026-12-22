//! DIB sections on a file mapping (CreateDIBSection's hSection and
//! dwOffset, #1367): their bits are in a view of the mapping, made and
//! unmapped through KERNEL32's MapViewOfFile and UnmapViewOfFile, so the
//! pixels are the mapping's for every view of it, in any process.
//!
//! What Windows does (`scripts/windows-oracle/dib1367.c`, Server 2022 and
//! 2025, x86 and x64): the view starts at dwOffset rounded down to 64 KiB
//! and the bits are dwOffset's remainder into it; dshSection and dsOffset
//! are the handle and dwOffset. An offset that is no multiple of 4 gives
//! NULL with the last error left as it was; a handle that is no mapping, a
//! read-only or copy-on-write mapping, a handle without both
//! SECTION_MAP_READ and SECTION_MAP_WRITE (#1368), or bits that do not fit
//! in the mapping give NULL with ERROR_INVALID_PARAMETER. A section deleted while
//! selected keeps its view until it is deselected; the mapping handle
//! stays usable after.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The allocation granularity views start on.
const GRANULARITY: u32 = 0x1_0000;

/// Why a view for a section's bits was not made: the last error to set
/// (None: left as it was).
pub(super) type NoView = Option<u32>;

/// Map the `size` bytes of mapping `section` at `offset` for a DIB
/// section's bits: (the view's base, the bits).
pub(super) fn map(ctx: &ApiContext, memory: &mut dyn GuestMemory, section: u32, offset: u32, size: u32) -> Result<(u32, u32), NoView> {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    if offset % 4 != 0 {
        return Err(None);
    }
    let Some((mapping_size, protect)) = crate::win32::ipc::mapping_of(ctx, section) else {
        return Err(Some(ERROR_INVALID_PARAMETER));
    };
    // PAGE_READWRITE or PAGE_EXECUTE_READWRITE: a read-only or
    // copy-on-write mapping is refused.
    if protect & (0x04 | 0x40) == 0 {
        return Err(Some(ERROR_INVALID_PARAMETER));
    }
    // And a handle granted SECTION_MAP_READ and SECTION_MAP_WRITE: one
    // with only either is refused too (#1368: `sync::access`).
    use crate::win32::sync::access;
    let both = access::SECTION_MAP_READ | access::SECTION_MAP_WRITE;
    if access::of_kind(ctx, access::Kind::Section, section) & both != both {
        return Err(Some(ERROR_INVALID_PARAMETER));
    }
    if u64::from(offset) + u64::from(size) > mapping_size {
        return Err(Some(ERROR_INVALID_PARAMETER));
    }
    let start = offset & !(GRANULARITY - 1);
    let into = offset - start;
    // FILE_MAP_READ | FILE_MAP_WRITE.
    let view = kernel32(ctx, memory, "MapViewOfFile", &[section, 6, 0, start, into + size]);
    if view == 0 {
        return Err(Some(ERROR_INVALID_PARAMETER));
    }
    Ok((view, view + into))
}

/// Unmap the views of the deleted sections no DC holds any more (a
/// section deleted while selected lives on until it is deselected or its
/// DC deleted).
pub(super) fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let gone: Vec<u32> = {
        let mut shared = ctx.shared.borrow_mut();
        let gdi = &mut shared.gdi;
        let held = |handle: u32| gdi.dcs.values().any(|dc| dc.attrs.bitmap == handle);
        let gone: Vec<u32> = gdi.dib_views.iter().filter(|(&handle, view)| view.deleted && !held(handle)).map(|(&handle, _)| handle).collect();
        gone.iter().filter_map(|handle| gdi.dib_views.remove(handle)).map(|view| view.view).collect()
    };
    for view in gone {
        kernel32(ctx, memory, "UnmapViewOfFile", &[view]);
    }
}

/// MapViewOfFile or UnmapViewOfFile as the program's own call goes: to
/// the sections shared between processes (`ipc`) first, then to a file's
/// mapping (`xp`). (GDI's own calls skip the routing the program's take.)
fn kernel32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    let outcome = crate::win32::ipc::call(ctx, memory, name, &wide).or_else(|| crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0));
    outcome.map_or(0, |o| o.wide.map_or(o.value, |wide| wide as u32))
}
