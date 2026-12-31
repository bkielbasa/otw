//! `__unDName` and the `__std_type_info_` functions (#2327), MSVCRT's
//! and the UCRT's, as Windows answered `cxx2327.c`
//! (testdata/cxx2327-windows.txt, the `undname` and `stdtypeinfo` lines):
//!
//! - `__unDName(buffer, name, size, malloc, free, flags)` reads a
//!   decorated name as DBGHELP's UnDecorateSymbolName does
//!   (`dbghelp::undname`; MSVCRT's with its older reader, #2391); with
//!   UNDNAME_TYPE_ONLY (0x2000) the name is a type's alone (`?AVfoo@@`
//!   is `class foo`). Into `buffer`, cut to
//!   `size - 1` characters, or with no buffer into a block from the
//!   caller's `malloc` (NULL without one). `__unDNameEx` takes one more
//!   argument before the flags.
//! - `__std_type_info_name(data, list)`: the readable name of the type
//!   whose data is { name once asked, decorated name }: as `__unDName`
//!   with 0x2800 reads the decorated name after its dot, without the
//!   spaces at its end. It is kept in the data and in a node pushed on
//!   `list` (the string follows the node's link: 4 bytes into it, 16 in
//!   a 64-bit program); `__std_type_info_destroy_list` frees the nodes.
//! - `__std_type_info_compare`: 0 for the same data, else how the
//!   decorated names after their first character compare (-1, 0, 1).
//! - `__std_type_info_hash`: FNV-1a over the decorated name after its
//!   first character; 64-bit, folded with its high half, in a 64-bit
//!   program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::read_cstr_at;
use crate::win32::dbghelp::undname::{self, Dialect};
use crate::win32::GuestMemoryAt;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__std_type_info_destroy_list" | "__std_type_info_hash" => 1,
        "__std_type_info_name" | "__std_type_info_compare" => 2,
        "__unDName" => 6,
        "__unDNameEx" => 7,
        _ => return None,
    })
}

/// A type's readable name from its decorated one (`.?AVfoo@@`), as
/// `type_info::name` and `__std_type_info_name` give it.
pub(super) fn readable(decorated: &[u8], dialect: Dialect) -> String {
    let text = String::from_utf8_lossy(decorated.get(1..).unwrap_or(&[])).into_owned();
    let name = undname::undecorate_type(&text, undname::TYPE_ONLY | undname::DECODE_32_BIT, dialect);
    String::from(name.trim_end_matches(' '))
}

/// What `__unDName` reads `name` as with `flags`.
fn undecorated(name: &str, flags: u32, dialect: Dialect) -> String {
    if flags & undname::TYPE_ONLY != 0 {
        return undname::undecorate_type(name, flags, dialect);
    }
    undname::undecorate_as(name, flags, dialect).unwrap_or_default()
}

/// `__std_type_info_hash`'s value for a decorated name.
pub(super) fn hash(decorated: &[u8], wide: bool) -> u64 {
    let bytes = decorated.get(1..).unwrap_or(&[]);
    if wide {
        let value = bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3));
        value ^ (value >> 32)
    } else {
        u64::from(bytes.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193)))
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = u64::from(memory.ptr_size());
    let value = match name {
        "__unDName" | "__unDNameEx" => {
            let flags = arg(count - 1) as u32 & 0xFFFF;
            let dialect = if invalid::is_msvcrt(ctx, memory) { Dialect::Old } else { Dialect::New };
            let text = undecorated(&String::from_utf8_lossy(&read_cstr_at(memory, arg(1))), flags, dialect);
            let mut bytes = text.into_bytes();
            let buffer = if arg(0) != 0 {
                bytes.truncate((arg(2) as u32 as usize).saturating_sub(1));
                if arg(2) as u32 == 0 {
                    return Some(ApiOutcome::wide(arg(0), count));
                }
                arg(0)
            } else if arg(3) == 0 {
                0
            } else {
                memory.call_guest_at(arg(3), &[bytes.len() as u64 + 1]).unwrap_or(0)
            };
            if buffer != 0 {
                bytes.push(0);
                let _ = memory.write_bytes_at(buffer, &bytes);
            }
            buffer
        }
        "__std_type_info_name" => {
            let kept = memory.read_ptr_at(arg(0)).unwrap_or(0);
            if kept != 0 {
                return Some(ApiOutcome::wide(kept, count));
            }
            let text = readable(&read_cstr_at(memory, arg(0) + p), Dialect::New);
            // The node: its link (16 bytes, on a 16-byte boundary, in a
            // 64-bit program: the block's own address in its second
            // half), then the string.
            let link = if p == 8 { 16 } else { 4 };
            let block = u64::from(alloc(ctx, link + 16 + text.len() as u64 + 1));
            if block == 0 {
                return Some(ApiOutcome::wide(0, count));
            }
            let node = if p == 8 { (block + 15) & !15 } else { block };
            let string = node + link;
            let _ = memory.write_bytes_at(string, &[text.as_bytes(), &[0]].concat());
            let head = arg(1);
            if p == 8 {
                // { depth:16, sequence:48 } { the first node }
                let counts = memory.read_u64_at(head).unwrap_or(0);
                let first = memory.read_u64_at(head + 8).unwrap_or(0);
                let _ = memory.write_u64_at(node, first & !15);
                let _ = memory.write_u64_at(node + 8, block);
                let _ = memory.write_u64_at(head, (counts & !0xFFFF | (counts + 1) & 0xFFFF).wrapping_add(0x1_0000));
                let _ = memory.write_u64_at(head + 8, node);
            } else {
                // { the first node, depth:16, sequence:16 }
                let first = memory.read_u32_at(head).unwrap_or(0);
                let counts = memory.read_u32_at(head + 4).unwrap_or(0);
                let _ = memory.write_u32_at(node, first);
                let _ = memory.write_u32_at(head, node as u32);
                let _ = memory.write_u32_at(head + 4, (counts & 0xFFFF_0000 | (counts + 1) & 0xFFFF).wrapping_add(0x1_0000));
            }
            let _ = memory.write_ptr_at(arg(0), string);
            string
        }
        "__std_type_info_destroy_list" => {
            let head = arg(0);
            let mut node = if p == 8 { memory.read_u64_at(head + 8).unwrap_or(0) & !15 } else { u64::from(memory.read_u32_at(head).unwrap_or(0)) };
            let _ = memory.write_bytes_at(head, &vec![0; if p == 8 { 16 } else { 8 }]);
            let mut freed = 0;
            while node != 0 && freed < 0x10_0000 {
                let next = memory.read_ptr_at(node).unwrap_or(0) & if p == 8 { !15 } else { u64::MAX };
                let block = if p == 8 { memory.read_u64_at(node + 8).unwrap_or(0) } else { node };
                let _ = super::call(ctx, memory, "free", &[block]);
                node = next;
                freed += 1;
            }
            0
        }
        "__std_type_info_compare" => {
            if arg(0) == arg(1) {
                0
            } else {
                let (left, right) = (read_cstr_at(memory, arg(0) + p + 1), read_cstr_at(memory, arg(1) + p + 1));
                match left.cmp(&right) {
                    core::cmp::Ordering::Less => u64::MAX,
                    core::cmp::Ordering::Equal => 0,
                    core::cmp::Ordering::Greater => 1,
                }
            }
        }
        "__std_type_info_hash" => hash(&read_cstr_at(memory, arg(0) + p), p == 8),
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}
