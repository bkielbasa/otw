//! GlobalAlloc and LocalAlloc: fixed and moveable blocks, their handles and resizing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const GMEM_MOVEABLE: u32 = 0x2;
pub(super) const GMEM_ZEROINIT: u32 = 0x40;
pub(super) const GMEM_MODIFY: u32 = 0x80;
pub(super) const GMEM_DISCARDABLE: u32 = 0x100;
pub(super) const LMEM_DISCARDABLE: u32 = 0xF00;
pub(super) const GMEM_DDESHARE: u32 = 0x2000;
pub(super) const GMEM_DISCARDED: u32 = 0x4000;

/// The block or handle of OTW's heap that argument `index` names: they
/// are all below 4 GiB, so a 64-bit program's pointer above names none of
/// them (u32::MAX, no block), not the block at its low half (#2028).
pub(super) fn heap_arg(ctx: &ApiContext, args: &[u32], index: usize) -> u32 {
    u32::try_from(crate::win32::x64::whole_arg(ctx, args, index)).unwrap_or(u32::MAX)
}

/// Write a moveable block's handle slot as Windows NT keeps it (Wine's
/// `struct mem_entry`): at the handle the data's address, before it the
/// flags (used, moveable, discardable, discarded) and the lock count, so
/// that a program reading `*(void **)hMem` finds its data (#661).
pub fn write_handle_slot(memory: &mut dyn GuestMemory, handle: u32, m: crate::win32::Moveable) {
    let flags = 0x1 | 0x2 | if m.discardable { 0x4 } else { 0 } | if m.data == 0 { 0x8 } else { 0 };
    let _ = memory.write_u32(handle - 4, flags | u32::from(m.lock) << 16);
    let _ = memory.write_u32(handle, m.data);
}

/// GlobalAlloc and LocalAlloc: a fixed block is its own pointer; a
/// GMEM_MOVEABLE one a handle of its own, its data reached with
/// GlobalLock, and of 0 bytes a discarded block (no data). GlobalAlloc
/// gives a fixed block of 0 bytes 1 (LocalAlloc 0), as Windows does.
pub fn global_alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, global: bool, flags: u32, size: u32) -> u32 {
    let fixed_size = if global && size == 0 { 1 } else { size };
    let wanted = if flags & GMEM_MOVEABLE != 0 { size } else { fixed_size };
    let data = if flags & GMEM_MOVEABLE != 0 && size == 0 {
        0
    } else {
        match crate::win32::vmem::heap_alloc(ctx, memory, wanted) {
            Some(data) => data,
            None => {
                set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
                return 0;
            }
        }
    };
    if data != 0 && flags & GMEM_ZEROINIT != 0 {
        let _ = memory.fill_bytes(data, 0, wanted as usize);
    }
    if flags & GMEM_MOVEABLE == 0 {
        return data;
    }
    let discardable = flags & if global { GMEM_DISCARDABLE } else { LMEM_DISCARDABLE } != 0;
    let heap = ctx.shared.borrow().heap.same();
    let Some(handle) = heap.new_moveable(data, discardable, global && flags & GMEM_DDESHARE != 0) else {
        if data != 0 {
            heap.free(data);
        }
        set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    };
    write_handle_slot(memory, handle, heap.moveable(handle).unwrap_or_default());
    handle
}

/// A heap block's new size: where it is while that fits in what the
/// block takes (the bytes it gains zeroed if asked), else, if it may
/// move, a new block with its bytes (the old one freed). None if it
/// cannot (`address` 0: a new block, as HeapReAlloc has done here).
pub(super) fn resize_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, zero: bool, may_move: bool) -> Option<u32> {
    let heap = ctx.shared.borrow().heap.same();
    let old_size = heap.size_of(address).unwrap_or(0);
    if address != 0 && heap.resize_in_place(address, size) {
        if zero && size > old_size {
            let _ = memory.fill_bytes(address + old_size, 0, (size - old_size) as usize);
        }
        return Some(address);
    }
    if !may_move {
        return None;
    }
    let moved = crate::win32::vmem::heap_alloc(ctx, memory, size)?;
    if zero {
        let _ = memory.fill_bytes(moved, 0, size as usize);
    }
    if address != 0 {
        if let Some(bytes) = memory.read_bytes(address, old_size.min(size) as usize) {
            let _ = memory.write_bytes(moved, &bytes);
        }
        heap.free(address);
    }
    Some(moved)
}

/// GlobalReAlloc and LocalReAlloc, as Windows (Wine's kernelbase, which
/// its kernel32 heap tests pin): a fixed block grows where it is, and
/// moves only with GMEM_MOVEABLE (ERROR_NOT_ENOUGH_MEMORY otherwise); a
/// moveable one may move while it is not locked, keeps its handle, is
/// discarded by 0 bytes with GMEM_MOVEABLE and comes back with a size.
/// GMEM_MODIFY changes flags only (GlobalReAlloc's GMEM_MODIFY |
/// GMEM_MOVEABLE makes a fixed block moveable: a handle for its data).
pub fn global_realloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, global: bool, handle: u32, size: u32, flags: u32) -> u32 {
    let heap = ctx.shared.borrow().heap.same();
    let discardable_flag = if global { GMEM_DISCARDABLE } else { LMEM_DISCARDABLE };
    let zero = flags & GMEM_ZEROINIT != 0;
    let Some(mut m) = heap.moveable(handle) else {
        if heap.size_of(handle).is_none() || heap.moveable_of_data(handle).is_some() {
            set_error(ctx, ERROR_INVALID_HANDLE);
            return 0;
        }
        if flags & GMEM_MODIFY != 0 {
            if global && flags & GMEM_MOVEABLE != 0 {
                let Some(moveable) = heap.new_moveable(handle, false, false) else {
                    set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
                    return 0;
                };
                write_handle_slot(memory, moveable, heap.moveable(moveable).unwrap_or_default());
                return moveable;
            }
            return handle;
        }
        if flags & discardable_flag != 0 {
            set_error(ctx, ERROR_INVALID_PARAMETER);
            return 0;
        }
        return match resize_block(ctx, memory, handle, size, zero, flags & GMEM_MOVEABLE != 0) {
            Some(address) => address,
            None => {
                set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
                0
            }
        };
    };
    if flags & GMEM_MODIFY != 0 {
        if flags & discardable_flag != 0 {
            m.discardable = true;
            heap.set_moveable(handle, m);
            write_handle_slot(memory, handle, m);
        }
        return handle;
    }
    // (GlobalReAlloc of a locked block to 0 bytes, or discardable, fails
    // without an error.)
    if global && m.lock != 0 && (size == 0 || flags & GMEM_DISCARDABLE != 0) {
        return 0;
    }
    if flags & discardable_flag != 0 {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    }
    if size == 0 {
        if flags & GMEM_MOVEABLE == 0 || m.lock != 0 {
            set_error(ctx, ERROR_INVALID_PARAMETER);
            return 0;
        }
        if m.data != 0 {
            let data = m.data;
            m.data = 0;
            heap.set_moveable(handle, m);
            heap.free(data);
        }
        write_handle_slot(memory, handle, m);
        return handle;
    }
    let data = if m.data == 0 {
        crate::win32::vmem::heap_alloc(ctx, memory, size).inspect(|&data| {
            if zero {
                let _ = memory.fill_bytes(data, 0, size as usize);
            }
        })
    } else {
        resize_block(ctx, memory, m.data, size, zero, m.lock == 0 || flags & GMEM_MOVEABLE != 0)
    };
    let Some(data) = data else {
        set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    };
    m.data = data;
    heap.set_moveable(handle, m);
    write_handle_slot(memory, handle, m);
    handle
}
