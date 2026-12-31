//! MSVCRT.DLL's table of descriptors, `__pioinfo`, and `__badioinfo`
//! (#2329): data a program reads itself to learn a descriptor's handle
//! and flags.
//!
//! As Windows answered `cxx2327.c` (testdata/crt2329-windows-x64.txt and
//! -x86, `ioinfo`; ucrtbase.dll exports neither):
//!
//! - `__pioinfo` is an array of pointers to blocks of 32 entries; the
//!   first block is there from the start, the second not until a
//!   descriptor needs it.
//! - An entry is 36 bytes in a 32-bit program and 56 in a 64-bit one:
//!   the handle, then a byte of flags (1 open, 8 a pipe, 0x10 not
//!   inherited, 0x20 appending, 0x40 a device, 0x80 text) and a byte
//!   that is 0x0A; its last 16 bytes end a lock whose spin count is 4000
//!   (at 32, at 48 in a 64-bit program).
//! - A file opened as text has flags 0x81, binary 0x01, appending 0x21,
//!   not inherited 0x11, and a pipe's end 0x09; once closed its handle
//!   is -1 and its flags 0.
//! - `__badioinfo` is one entry: handle -1, flags 0x80.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const TABLE: &str = "msvcrt pioinfo";
const BAD: &str = "msvcrt badioinfo";
/// Pointers in `__pioinfo`, and entries in each block.
const BLOCKS: u32 = 64;
const PER_BLOCK: u32 = 32;
const SPIN_COUNT: u32 = 4000;

fn entry_size(pointer: u32) -> u32 {
    if pointer == 8 { 56 } else { 36 }
}

/// The address of `__pioinfo`, the table kept as descriptors open and
/// close from now on.
pub(crate) fn msvcrt_pioinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let table = static_block(ctx, memory, TABLE, BLOCKS * 8);
    sync(ctx, memory);
    table
}

/// The table is the block the loader left for a program that imports
/// `__pioinfo` by name.
pub(crate) fn adopt_pioinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    state(ctx, |s| s.statics.insert(TABLE.into(), at));
    sync(ctx, memory);
}

/// The address of `__badioinfo` (`at`: the block the loader left for it).
pub(crate) fn msvcrt_badioinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: Option<u32>) -> u32 {
    if let Some(at) = at {
        state(ctx, |s| s.statics.insert(BAD.into(), at));
    }
    let entry = static_block(ctx, memory, BAD, 56);
    let _ = memory.write_ptr(entry, u64::MAX);
    let _ = memory.write_bytes(entry + memory.ptr_size(), &[inherit::FTEXT]);
    entry
}

/// Bring the table up to date with the descriptors, where a program has
/// asked for it.
pub(crate) fn sync(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let Some(table) = state(ctx, |s| s.statics.get(TABLE).copied()) else { return };
    let p = memory.ptr_size();
    let size = entry_size(p);
    let highest = state(ctx, |s| s.fds.keys().copied().max()).unwrap_or(0).max(2) as u32;
    for block in 0..(highest / PER_BLOCK + 1).min(BLOCKS) {
        let key = format!("{TABLE} {block}");
        let fresh = !state(ctx, |s| s.statics.contains_key(&key));
        let entries = static_block(ctx, memory, &key, PER_BLOCK * size);
        if fresh {
            let _ = memory.write_ptr(table + block * p, u64::from(entries));
        }
        for index in 0..PER_BLOCK {
            let entry = entries + index * size;
            let slot = inherit::entry_of(ctx, (block * PER_BLOCK + index) as i32);
            let _ = memory.write_ptr(entry, slot.handle);
            let _ = memory.write_bytes(entry + p, &[slot.flags, b'\n']);
            if slot.flags != 0 {
                let _ = memory.write_u32(entry + size - 4 - (p - 4), SPIN_COUNT);
            }
        }
    }
}
