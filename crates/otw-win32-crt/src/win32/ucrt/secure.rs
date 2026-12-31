//! Secure forms GIMP 3 calls (#2146): `_dupenv_s` (OTW's stub answered 0,
//! success, without writing the pointer), `_wdupenv_s`, `fopen_s` and
//! `_wfopen_s`. As measured on Windows (`crt2146.c`,
//! `testdata/crt2146-windows.txt`):
//!
//! - `_dupenv_s(&buffer, &length, name)`: a variable that is set (its
//!   name in any case) gets a copy the caller frees and its length with
//!   the terminator, in characters; one that is not set (an empty one is
//!   not) NULL and 0, and 0 comes back. The length may be NULL. No
//!   buffer pointer: EINVAL (22, also errno); no name: EINVAL with NULL
//!   and 0 written.
//! - `_wfopen_s(&file, name, mode)`: 0 and the stream; a file that is not
//!   there ENOENT, a NULL name or a mode that is none EINVAL, the stream
//!   written NULL; no stream pointer EINVAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_dupenv_s" | "_wdupenv_s" | "fopen_s" | "_wfopen_s" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_dupenv_s" | "_wdupenv_s" => dupenv(ctx, memory, arg(0), arg(1), arg(2), name == "_wdupenv_s"),
        "fopen_s" | "_wfopen_s" => fopen_s(ctx, memory, arg(0), arg(1), arg(2), name == "_wfopen_s"),
        _ => return None,
    };
    Some(ApiOutcome::wide(u64::from(value), count))
}

fn invalid(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    set_errno(ctx, memory, EINVAL);
    EINVAL
}

/// `_dupenv_s`: 0 or EINVAL.
fn dupenv(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, length: u64, name: u64, wide: bool) -> u32 {
    if out == 0 {
        return invalid(ctx, memory);
    }
    let _ = memory.write_ptr_at(out, 0);
    if length != 0 {
        let _ = memory.write_ptr_at(length, 0);
    }
    if name == 0 {
        return invalid(ctx, memory);
    }
    let key = String::from_utf8_lossy(&path_arg(ctx, memory, name, wide)).into_owned();
    let Some(value) = crate::win32::env::get_for_crt(ctx, &key).filter(|v| !v.is_empty()) else { return 0 };
    // (The value and its terminator; a narrow one in the code page.)
    let (bytes, characters) = if wide {
        let units: Vec<u16> = value.encode_utf16().chain([0]).collect();
        (units_bytes(&units), units.len())
    } else {
        let mut bytes = crt::path_out(ctx, memory, value.as_bytes());
        bytes.push(0);
        let characters = bytes.len();
        (bytes, characters)
    };
    let copy = alloc_grow(ctx, memory, bytes.len() as u64);
    if copy == 0 {
        set_errno(ctx, memory, 12); // ENOMEM
        return 12;
    }
    let _ = memory.write_bytes_at(u64::from(copy), &bytes);
    let _ = memory.write_ptr_at(out, u64::from(copy));
    if length != 0 {
        let _ = memory.write_ptr_at(length, characters as u64);
    }
    0
}

/// `fopen_s`: 0, or the errno the open failed with.
fn fopen_s(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, name: u64, mode: u64, wide: bool) -> u32 {
    if out == 0 {
        return invalid(ctx, memory);
    }
    let _ = memory.write_ptr_at(out, 0);
    if name == 0 || mode == 0 {
        return invalid(ctx, memory);
    }
    let opened = super::call(ctx, memory, if wide { "_wfopen" } else { "fopen" }, &[name, mode]);
    let file = opened.map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)));
    if file == 0 {
        let block = errno_block(ctx, memory);
        return memory.read_u32(block).filter(|&e| e != 0).unwrap_or(EINVAL);
    }
    let _ = memory.write_ptr_at(out, file);
    0
}
