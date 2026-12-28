//! Copy-on-write views of files at an address above 4 GiB (#2525).
//!
//! Firefox maps the entries of its archives into JavaScript buffers so: it
//! reserves room at a random address (above 4 GiB in a 64-bit process),
//! frees it, and asks MapViewOfFileEx for a FILE_MAP_COPY view there. When
//! that fails it takes the room for lost to another thread and tries again
//! somewhere else, without end. OTW refused every view above 4 GiB, so
//! Firefox's main thread went round for good, a thousand reservations a
//! few seconds, and took no more messages.
//!
//! A copy-on-write view is the process's own memory: here a reservation of
//! its own (`reserve_high`) with the file's bytes read in. What is written
//! to the file later does not reach it (Windows shows it in the pages the
//! process has not written). A view whose writes reach the file, or that
//! only reads it, must share its pages with the file's other views, which
//! are below 4 GiB: it is still refused there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{release_high, reserve_high, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE};
use crate::win32::{ApiContext, GuestMemory};

/// PAGE_WRITECOPY.
const WRITECOPY: u32 = 0x08;

/// MapViewOfFileEx of `length` bytes from `offset` of the file's mapping
/// `mapping`, with page protection `protect`, at `wanted`, on 64 KiB and
/// above 4 GiB: its address, or the error (ERROR_INVALID_ADDRESS where
/// something is there, or for a view that is not a copy-on-write one).
pub fn map(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32, protect: u32, offset: u64, length: u32, wanted: u64) -> Result<u64, u32> {
    let image = ctx.shared.borrow().image_mappings.contains(&mapping);
    let section = crate::win32::mapped_file::file_of(ctx, mapping).filter(|_| protect & 0xFF == WRITECOPY && !image).ok_or(487u32)?;
    let room = u64::from(length.max(1)).next_multiple_of(u64::from(PAGE));
    let base = match reserve_high(ctx, memory, wanted, room, MEM_RESERVE | MEM_COMMIT, WRITECOPY) {
        Ok(base) => base,
        Err(code) => {
            // (Reserved, but no memory for its pages.)
            if code != 487 {
                let _ = release_high(ctx, memory, wanted);
            }
            return Err(code);
        }
    };
    if !section.read(offset, length, &mut |at, bytes| memory.write_bytes_at(base + at as u64, bytes).is_some()) {
        let _ = release_high(ctx, memory, base);
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    ctx.shared.borrow_mut().vmem.high_views.insert(base);
    Ok(base)
}

/// UnmapViewOfFile of the view `address` is in (any address in it, as for
/// one below 4 GiB). False: no such view.
pub fn unmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> bool {
    let Some(base) = base_of(ctx, address) else { return false };
    ctx.shared.borrow_mut().vmem.high_views.remove(&base);
    release_high(ctx, memory, base).is_ok()
}

/// Where the view `address` is in begins. None: in no such view.
pub fn base_of(ctx: &ApiContext, address: u64) -> Option<u64> {
    let shared = ctx.shared.borrow();
    super::find_high(&shared.vmem, address).filter(|base| shared.vmem.high_views.contains(base))
}

/// Whether VirtualFree(`address`, .., `kind`) is of such a view, which it
/// neither decommits nor releases (ERROR_INVALID_PARAMETER, as for one
/// below 4 GiB).
pub fn refuses_free(ctx: &ApiContext, address: u64, kind: u32) -> bool {
    kind & (MEM_RELEASE | super::MEM_DECOMMIT) != 0 && base_of(ctx, address).is_some()
}
