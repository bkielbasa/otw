//! Program arguments and the environment: the command line split, `argv`,
//! `environ` and `getenv_s`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Program arguments ────────────────────────────────────────────────────

/// Split a command line as the C library does
/// ([`c_arguments`](crate::kernel::image::c_arguments)).
pub fn split_command_line(line: &[u16]) -> Vec<Vec<u16>> {
    crate::kernel::image::c_arguments(line)
}

/// The command line whole; the narrow `argv` is its code-page form (#726).
pub(super) fn command_line(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    crate::win32::command_line_wide(ctx, memory)
}

/// argv (and argc) in guest memory, wide or narrow.
pub(super) fn argv(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> (u32, u32) {
    let key = if wide { "wargv" } else { "argv" };
    if let Some(va) = state(ctx, |s| s.statics.get(key).copied()) {
        let count = state(ctx, |s| s.statics.get("argc").copied()).unwrap_or(0);
        return (va, count);
    }
    let line = command_line(ctx, memory);
    let args = split_command_line(&line);
    let size = memory.ptr_size();
    let table = alloc(ctx, (args.len() as u64 + 1) * size as u64);
    for (index, arg) in args.iter().enumerate() {
        let text = if wide {
            let va = alloc(ctx, arg.len() as u64 * 2 + 2);
            put_w(memory, va, arg);
            va
        } else {
            // (In the code page, best fits as GetCommandLineA's, #777.)
            let bytes = unicode::wide_to_cp(unicode::ACP, arg);
            let va = alloc(ctx, bytes.len() as u64 + 1);
            put_c(memory, va, &bytes);
            va
        };
        let _ = memory.write_ptr(table + index as u32 * size, text as u64);
    }
    let _ = memory.write_ptr(table + args.len() as u32 * size, 0);
    state(ctx, |s| {
        s.statics.insert(key.into(), table);
        s.statics.insert("argc".into(), args.len() as u32);
    });
    (table, args.len() as u32)
}

/// The environment as the C library hands it to `main` (`_environ`,
/// `__wgetmainargs`): `NAME=value` strings of the process's variables at
/// start-up, then NULL. MinGW programs (Git) take their whole environment
/// from it.
pub(super) fn environment(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> u32 {
    let key = if wide { "wenviron" } else { "environ" };
    if let Some(table) = state(ctx, |s| s.statics.get(key).copied()) {
        return table;
    }
    let size = memory.ptr_size();
    // (Not the drives' `=X:` ones, as the C runtime leaves them out,
    // #1586.)
    let variables: Vec<String> = crate::win32::env::block(ctx).into_iter().filter(|v| !v.starts_with('=')).collect();
    let table = alloc(ctx, (variables.len() as u64 + 1) * size as u64);
    for (index, variable) in variables.iter().enumerate() {
        let units: Vec<u16> = variable.encode_utf16().collect();
        let text = if wide { static_wstr(ctx, memory, &units) } else { static_cstr(ctx, memory, &unicode::wide_to_cp(unicode::ACP, &units)) };
        let _ = memory.write_ptr(table + index as u32 * size, text as u64);
    }
    let _ = memory.write_ptr(table + variables.len() as u32 * size, 0);
    state(ctx, |s| s.statics.insert(key.into(), table));
    table
}

/// What getenv_s and _wgetenv_s answer for a variable's `value` and a
/// buffer of `size` characters: the size needed (with the zero; 0 when the
/// variable is not set) and what goes into the buffer (empty: too small,
/// nothing written but an empty string).
pub fn getenv_s_result(value: Option<&str>, size: usize, wide: bool) -> (usize, Vec<u8>) {
    let unit = if wide { 2 } else { 1 };
    let Some(value) = value else {
        return (0, vec![0; unit.min(size * unit)]);
    };
    // (Narrow: in the code page with best fits, #783.)
    let mut bytes: Vec<u8> = if wide { value.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { unicode::string_to_cp(value) };
    let required = bytes.len() / unit + 1;
    if required > size {
        return (required, Vec::new());
    }
    bytes.extend(std::iter::repeat_n(0, unit));
    (required, bytes)
}
