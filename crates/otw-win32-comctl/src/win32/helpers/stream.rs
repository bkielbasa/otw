//! DPA_SaveStream and DPA_LoadStream: an array of pointers through the
//! program's IStream, the program writing and reading each item.
//!
//! The stream starts with 12 bytes (cc2263.c "stream"): how long it is with
//! them, the version 1 and how many items follow. An item the program's
//! function answers with any success but S_OK is left out; a failure ends
//! the array there, and the call still succeeds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{dpa::{ask, Array}, memory::{block, release}, result};
use crate::win32::{clipboard::com_call_wide, imagelist_stream, ApiContext, GuestMemory, GuestMemoryAt};

const S_FALSE: i32 = 1;
const E_FAIL: i32 = 0x8000_4005_u32 as i32;
const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;

const HEADER: u64 = 12;
const VERSION: u32 = 1;

const IS_SEEK: u32 = 5;
const STREAM_SEEK_SET: u64 = 0;
const STREAM_SEEK_CUR: u64 = 1;

/// IStream::Seek(move, origin, &position): the new position. The move is
/// 64 bits by value, two of a 32-bit call's arguments.
fn seek(memory: &mut dyn GuestMemory, stream: u64, by: u64, origin: u64, scratch: u64) -> Option<u64> {
    let _ = memory.write_u64_at(scratch, 0);
    let status = if memory.ptr_size() == 8 {
        com_call_wide(memory, stream, IS_SEEK, &[by, origin, scratch])
    } else {
        com_call_wide(memory, stream, IS_SEEK, &[by & u64::from(u32::MAX), by >> 32, origin, scratch])
    };
    status.filter(|&status| status as i32 >= 0).and_then(|_| memory.read_u64_at(scratch))
}

fn header(size: u64, count: u32) -> Vec<u8> {
    [size as u32, VERSION, count].iter().flat_map(|field| field.to_le_bytes()).collect()
}

/// The program's function called for the item at `position`: a DPASTREAMINFO
/// (iPos, pvItem) in OTW's block `info`.
fn item(memory: &mut dyn GuestMemory, (function, stream, data): (u64, u64, u64), info: u64, position: u32, value: u64) -> i32 {
    let _ = memory.write_u32_at(info, position);
    let value_at = info + u64::from(memory.ptr_size());
    let _ = memory.write_ptr_at(value_at, value);
    ask(memory, function, &[info, stream, data])
}

fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, array: Array, how: (u64, u64, u64), scratch: u64) -> i32 {
    let stream = how.1;
    let Some(start) = seek(memory, stream, 0, STREAM_SEEK_CUR, scratch) else { return E_FAIL };
    if !imagelist_stream::write_to(ctx, memory, stream, &header(0, 0)) {
        return E_FAIL;
    }
    let (mut index, mut written) = (0, 0);
    while let Some(value) = array.get(memory, index) {
        match item(memory, how, scratch, written, value) {
            0 => written += 1,
            failed if failed < 0 => break,
            _ => {}
        }
        index += 1;
    }
    let Some(end) = seek(memory, stream, 0, STREAM_SEEK_CUR, scratch) else { return E_FAIL };
    let whole = header(end.saturating_sub(start), written);
    let done = seek(memory, stream, start, STREAM_SEEK_SET, scratch).is_some()
        && imagelist_stream::write_to(ctx, memory, stream, &whole)
        && seek(memory, stream, end, STREAM_SEEK_SET, scratch).is_some();
    if done { 0 } else { E_FAIL }
}

fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, how: (u64, u64, u64), scratch: u64) -> i32 {
    let stream = how.1;
    let _ = memory.write_ptr_at(out, 0);
    let Some(start) = seek(memory, stream, 0, STREAM_SEEK_CUR, scratch) else { return E_FAIL };
    let bytes = imagelist_stream::read_from(ctx, memory, stream, HEADER as usize).unwrap_or_default();
    let field = |n: usize| bytes.get(4 * n..4 * n + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(size), Some(VERSION), Some(count)) = (field(0), field(1), field(2)) else {
        seek(memory, stream, start, STREAM_SEEK_SET, scratch);
        return E_FAIL;
    };
    let Some(array) = Array::create(ctx, memory, 0) else { return E_FAIL };
    let mut status = 0;
    let mut position = 0;
    while position < count {
        match item(memory, how, scratch, position, 0) {
            0 => {
                let value_at = scratch + u64::from(memory.ptr_size());
                let value = memory.read_ptr_at(value_at).unwrap_or(0);
                if array.insert(ctx, memory, position as i32, value) < 0 {
                    status = E_FAIL;
                    break;
                }
                position += 1;
            }
            failed if failed < 0 => {
                // What was read before stays; the stream goes on after the
                // array.
                seek(memory, stream, start + u64::from(size), STREAM_SEEK_SET, scratch);
                status = S_FALSE;
                break;
            }
            // (Asked again for the same place, as Windows does.)
            _ => {}
        }
    }
    let _ = memory.write_ptr_at(out, array.address());
    status
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let run: fn(&ApiContext, &mut dyn GuestMemory, &[u64], u64) -> i32 = match name {
        // (array, function, stream, data) and (&array, ...).
        "DPA_SaveStream" => |ctx, memory, a, scratch| Array::at(a[0]).map_or(E_INVALIDARG, |array| save(ctx, memory, array, (a[1], a[2], a[3]), scratch)),
        "DPA_LoadStream" => |ctx, memory, a, scratch| load(ctx, memory, a[0], (a[1], a[2], a[3]), scratch),
        _ => return None,
    };
    if a[..3].contains(&0) {
        return Some(result(E_INVALIDARG));
    }
    let scratch = block(ctx, memory, 16);
    let status = if scratch == 0 { E_FAIL } else { run(ctx, memory, a, scratch) };
    release(ctx, scratch);
    Some(result(status))
}
