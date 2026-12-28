//! COMCTL32's memory functions (ordinals 71 to 74: Alloc, ReAlloc, Free,
//! GetSize) and Str_GetPtr and Str_SetPtr (233 to 236).
//!
//! As measured (cc2263.c "alloc" and "str"): the blocks are LocalAlloc's,
//! of the size asked for (0 too) and zeroed, also what ReAlloc adds; ReAlloc
//! of no block makes one; Free of NULL is TRUE, GetSize of it 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{api, int, result, version_6};
use crate::win32::{read_cstr_at, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP_ZERO_MEMORY: u32 = 0x8;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;

/// A zeroed block of `size` bytes of the process's heap; 0 when there is
/// no room.
pub(super) fn block(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> u64 {
    let at = u32::try_from(size).ok().filter(|&size| size <= i32::MAX as u32).map_or(0, |size| api(ctx, memory, "KERNEL32.dll", "HeapAlloc", &[1, HEAP_ZERO_MEMORY, size]));
    if at == 0 {
        ctx.shared.borrow_mut().last_error = ERROR_NOT_ENOUGH_MEMORY;
    }
    at.into()
}

/// Block `at` (0: none yet) with `size` bytes, what is added zeroed; 0, the
/// block left as it was, when there is no room.
pub(super) fn resize(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, size: u64) -> u64 {
    if at == 0 {
        return block(ctx, memory, size);
    }
    let (Ok(at), Ok(size)) = (u32::try_from(at), u32::try_from(size)) else { return 0 };
    if size > i32::MAX as u32 || size_of(ctx, at.into()).is_none() {
        return 0;
    }
    api(ctx, memory, "KERNEL32.dll", "HeapReAlloc", &[1, HEAP_ZERO_MEMORY, at, size]).into()
}

/// Block `at` given back. (A block above 4 GiB is none of the heap's.)
pub(super) fn release(ctx: &ApiContext, at: u64) -> bool {
    u32::try_from(at).is_ok_and(|at| ctx.shared.borrow().heap.free(at))
}

fn size_of(ctx: &ApiContext, at: u64) -> Option<u32> {
    u32::try_from(at).ok().and_then(|at| ctx.shared.borrow().heap.size_of(at))
}

/// A text's characters as the bytes an A or a W function has them in, with
/// their terminator.
fn text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Vec<u8> {
    if wide {
        unicode::read_wstr_at(memory, at).into_iter().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
    } else {
        let mut bytes = read_cstr_at(memory, at);
        bytes.push(0);
        bytes
    }
}

/// Str_GetPtr(text, buffer, characters): the text cut to the buffer, and
/// how many characters were copied, the NUL with them; without a buffer or
/// with one of no characters, how many there are. Version 5 empties the
/// buffer first whatever its size says (cc2263.c "str").
fn get_ptr(ctx: &ApiContext, memory: &mut dyn GuestMemory, (source, buffer, room): (u64, u64, i32), wide: bool) -> i32 {
    let unit = if wide { 2 } else { 1 };
    if buffer != 0 && (room > 0 || !version_6(ctx)) {
        let _ = memory.write_bytes_at(buffer, &[0, 0][..unit]);
    }
    if source == 0 || room < 0 {
        return 0;
    }
    let mut bytes = text(memory, source, wide);
    let length = bytes.len() / unit;
    if buffer == 0 || room == 0 {
        return length as i32;
    }
    let copied = length.min(room as usize);
    bytes.truncate((copied - 1) * unit);
    bytes.resize(copied * unit, 0);
    let _ = memory.write_bytes_at(buffer, &bytes);
    copied as i32
}

/// Str_SetPtr(&pointer, text): a copy of the text put in the pointer and
/// the one there before freed; NULL for no text.
fn set_ptr(ctx: &ApiContext, memory: &mut dyn GuestMemory, slot: u64, source: u64, wide: bool) -> bool {
    if slot == 0 {
        return false;
    }
    let mut copy = 0;
    if source != 0 {
        let bytes = text(memory, source, wide);
        copy = block(ctx, memory, bytes.len() as u64);
        if copy == 0 {
            return false;
        }
        let _ = memory.write_bytes_at(copy, &bytes);
    }
    let before = memory.read_ptr_at(slot).unwrap_or(0);
    let _ = memory.write_ptr_at(slot, copy);
    release(ctx, before);
    true
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "Alloc" => block(ctx, memory, a[0] & u64::from(u32::MAX)),
        "ReAlloc" => resize(ctx, memory, a[0], a[1] & u64::from(u32::MAX)),
        "Free" => u64::from(a[0] == 0 || release(ctx, a[0])),
        "GetSize" if a[0] == 0 => 0,
        "GetSize" => size_of(ctx, a[0]).map_or(u64::MAX, u64::from),
        "Str_GetPtrA" => result(get_ptr(ctx, memory, (a[0], a[1], int(a[2])), false)),
        "Str_GetPtrW" => result(get_ptr(ctx, memory, (a[0], a[1], int(a[2])), true)),
        "Str_SetPtrA" => u64::from(set_ptr(ctx, memory, a[0], a[1], false)),
        "Str_SetPtrW" => u64::from(set_ptr(ctx, memory, a[0], a[1], true)),
        _ => return None,
    })
}
