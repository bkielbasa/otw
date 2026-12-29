//! `RegGetValueW` and `RegGetValueA` (`ea2694.c reg` and `rgv2742.c`, #2694,
//! #2742):
//!
//! - `pvData` without `pcbData`, flags naming no type (`(flags & RRF_RT_ANY) == 0`)
//!   or both WOW64 subkey flags at once: `ERROR_INVALID_PARAMETER` (87),
//!   `pdwType` and `pcbData` untouched. Unknown flag bits change nothing, nor
//!   does one WOW64 subkey flag without a subkey (NULL or empty): the key's
//!   own view is read.
//! - Subkey open failure leaves `pdwType` and `pcbData` untouched; a failure
//!   once the target key is queried writes `*pdwType = 0` (`missing-value`).
//! - `REG_EXPAND_SZ` without `RRF_NOEXPAND` expands `%NAME%` from the process
//!   environment (keeping any stored terminator and adding the expansion's
//!   terminator) and reports `REG_SZ` (1); type restrictions apply to the
//!   resulting type (`RRF_RT_REG_SZ` succeeds, `RRF_RT_REG_EXPAND_SZ` alone
//!   is `ERROR_UNSUPPORTED_TYPE`, 1630). With `RRF_NOEXPAND`, it stays
//!   `REG_EXPAND_SZ` (2) unexpanded.
//! - Strings stored without a terminator receive one (`REG_MULTI_SZ` two).
//!   When `pvData` is `NULL` or `room` is smaller than the raw value on an
//!   unexpanded string, `*pcbData` adds terminator room (one character for
//!   `REG_SZ` / `REG_EXPAND_SZ`, two for `REG_MULTI_SZ`).
//! - Type checks run after reading/expanding: a disallowed type writes
//!   `*pdwType`, `*pcbData` and `pvData` and returns `ERROR_UNSUPPORTED_TYPE`
//!   (1630), with no `pvData` and with one too small for it too (never
//!   `ERROR_MORE_DATA`). `RRF_RT_DWORD` / `RRF_RT_QWORD` alone also reject
//!   `REG_BINARY` values longer than 4 / 8 bytes, with
//!   `ERROR_DATATYPE_MISMATCH` (1629); shorter ones they take.
//! - `RRF_ZEROONFAILURE` zeroes the caller's input `*pcbData` bytes at
//!   `pvData` on any non-zero return when `pvData` and `pcbData` are non-null.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const DATATYPE_MISMATCH: u32 = 1629;
const UNSUPPORTED_TYPE: u32 = 1630;

const RRF_RT_REG_NONE: u32 = 0x0000_0001;
const RRF_RT_REG_SZ: u32 = 0x0000_0002;
const RRF_RT_REG_EXPAND_SZ: u32 = 0x0000_0004;
const RRF_RT_REG_BINARY: u32 = 0x0000_0008;
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
const RRF_RT_REG_MULTI_SZ: u32 = 0x0000_0020;
const RRF_RT_REG_QWORD: u32 = 0x0000_0040;
const RRF_RT_DWORD: u32 = RRF_RT_REG_BINARY | RRF_RT_REG_DWORD;
const RRF_RT_QWORD: u32 = RRF_RT_REG_BINARY | RRF_RT_REG_QWORD;
const RRF_RT_ANY: u32 = 0x0000_FFFF;

const RRF_WOW64_MASK: u32 = 0x0003_0000;
const RRF_NOEXPAND: u32 = 0x1000_0000;
const RRF_ZEROONFAILURE: u32 = 0x2000_0000;

/// `RegGetValueW` (`wide = true`) and `RegGetValueA` (`wide = false`), with
/// all 7 arguments whole (`a[0..7]`).
pub fn get_value(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (hkey, subkey, value, flags) = (arg(0) as u32, arg(1), arg(2), arg(3) as u32);
    let (kind_out, data_out, size_out) = (arg(4), arg(5), arg(6));
    if data_out != 0 && size_out == 0 {
        return INVALID_PARAMETER;
    }
    let room = if data_out != 0 { memory.read_u32_at(size_out).unwrap_or(0) } else { 0 };
    let has_subkey = subkey != 0 && {
        let first = memory.read_bytes_at(subkey, if wide { 2 } else { 1 }).unwrap_or_default();
        first.iter().any(|&b| b != 0)
    };
    let bad_flags = flags & RRF_RT_ANY == 0 || flags & RRF_WOW64_MASK == RRF_WOW64_MASK;
    if bad_flags {
        return finish(memory, flags, data_out, room, INVALID_PARAMETER);
    }

    A_UTF8.with(|u| u.set(!wide && crt::paths_utf8(ctx, memory)));
    let token = crate::win32::security::handles::effective(ctx);
    set_current_user(&token.hkcu());
    let windows_95 = {
        let shared = ctx.shared.borrow();
        !shared.x64 && !shared.needs_nt
    };
    WINDOWS_95.with(|w| w.set(windows_95));
    let x86 = memory.ptr_size() == 4 && !windows_95;

    let readable = if has_subkey {
        match open_subkey_paths(ctx, memory, &token, hkey, subkey, flags, wide, windows_95, x86) {
            Ok(paths) => paths,
            Err(status) => return finish(memory, flags, data_out, room, status),
        }
    } else {
        if let Some(status) = super::deleted::answer("RegQueryValueEx", &[hkey], value, || false) {
            write_opt_u32(memory, kind_out, 0);
            return finish(memory, flags, data_out, room, status);
        }
        let eff = if granted(hkey).is_some() { unconfined(&token) } else { token };
        match in_key_transaction(hkey, || {
            let base = with(|r| r.path(hkey)).ok_or(BAD_HANDLE)?;
            if !may_read(&eff, &base) {
                return Err(ACCESS_DENIED);
            }
            Ok(view_read_paths(&eff, &base, x86))
        }) {
            Ok(paths) => paths,
            Err(status) => {
                write_opt_u32(memory, kind_out, 0);
                return finish(memory, flags, data_out, room, status);
            }
        }
    };

    let value_name = read_name(memory, value, wide);
    let found = in_key_transaction(hkey, || {
        with(|r| {
            readable
                .iter()
                .filter_map(|p| r.root.find(p))
                .find_map(|k| k.value(&value_name))
                .map(|v| (v.kind, v.data.clone()))
        })
        .ok_or(NOT_FOUND)
    });
    let (raw_kind, raw_data) = match found {
        Ok(pair) => pair,
        Err(status) => {
            write_opt_u32(memory, kind_out, 0);
            return finish(memory, flags, data_out, room, status);
        }
    };

    let status = deliver(ctx, memory, wide, flags, (raw_kind, &raw_data), (kind_out, data_out, size_out, room));
    finish(memory, flags, data_out, room, status)
}

/// Resolve `subkey` under `hkey` for reading (with WOW64 subkey flags,
/// Windows 95 hiding, deleted-handle semantics, transactions and sandbox
/// broker fallback), without modifying `kind_out` or `size_out` on failure.
#[allow(clippy::too_many_arguments)]
fn open_subkey_paths(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    token: &Token,
    hkey: u32,
    subkey: u64,
    flags: u32,
    wide: bool,
    windows_95: bool,
    x86: bool,
) -> Result<Vec<Vec<String>>, u32> {
    let sub_text = read_name(memory, subkey, wide);
    if windows_95 {
        if let Some(mut path) = with(|r| r.path(hkey)) {
            path.extend(split(&sub_text));
            if hidden_from_95(&path) {
                return Err(NOT_FOUND);
            }
        }
    }
    if let Some(status) = super::deleted::answer("RegOpenKeyEx", &[hkey], subkey, || true) {
        return Err(status);
    }
    let access = 0x2_0019 | ((flags & RRF_WOW64_MASK) >> 8);
    in_key_transaction(hkey, || {
        let base = with(|r| r.path(hkey)).ok_or(BAD_HANDLE)?;
        let mut raw_path = base;
        raw_path.extend(split(&sub_text.replace('/', "\\")));
        let path = in_view(raw_path.clone(), access, x86);
        let eff = if may_read(token, &path) {
            token.clone()
        } else if let Some(native) = native_key_name(&raw_path) {
            let Some((handle, _)) = crate::win32::ntfile::brokered_key(ctx, memory, &native, access, None) else {
                return Err(ACCESS_DENIED);
            };
            close_key(handle);
            unconfined(token)
        } else {
            return Err(ACCESS_DENIED);
        };
        let readable = view_read_paths(&eff, &path, x86);
        if !with(|r| readable.iter().any(|p| r.root.find(p).is_some())) {
            return Err(NOT_FOUND);
        }
        Ok(readable)
    })
}

/// Format, terminate/expand, copy and type-check a found value.
fn deliver(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    wide: bool,
    flags: u32,
    (raw_kind, raw_data): (u32, &[u8]),
    (kind_out, data_out, size_out, room): (u64, u64, u64, u32),
) -> u32 {
    let char_bytes: u32 = if wide { 2 } else { 1 };
    if raw_kind == REG_EXPAND_SZ && flags & RRF_NOEXPAND == 0 {
        let out_kind = REG_SZ;
        let source = String::from_utf8_lossy(raw_data);
        let mut expanded = crate::win32::env::expand(ctx, &source);
        expanded.push('\0');
        let bytes = encode_text(&expanded, wide);
        let needed = bytes.len() as u32;
        write_opt_u32(memory, kind_out, out_kind);
        write_opt_u32(memory, size_out, needed);
        if data_out == 0 {
            return check_type(flags, out_kind, needed);
        }
        if (room as usize) < bytes.len() {
            return too_small(flags, out_kind, needed);
        }
        let _ = memory.write_bytes_at(data_out, &bytes);
        return check_type(flags, out_kind, needed);
    }

    if matches!(raw_kind, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
        let raw = visible(raw_kind, raw_data, wide);
        let extra = if raw_kind == REG_MULTI_SZ { 2 * char_bytes } else { char_bytes };
        if data_out == 0 {
            let needed = raw.len() as u32 + extra;
            write_opt_u32(memory, kind_out, raw_kind);
            write_opt_u32(memory, size_out, needed);
            return check_type(flags, raw_kind, needed);
        }
        if (room as usize) < raw.len() {
            write_opt_u32(memory, kind_out, raw_kind);
            write_opt_u32(memory, size_out, raw.len() as u32 + extra);
            return too_small(flags, raw_kind, raw.len() as u32);
        }
        let terminated = terminate_string(raw, raw_kind == REG_MULTI_SZ, wide);
        let needed = terminated.len() as u32;
        write_opt_u32(memory, kind_out, raw_kind);
        write_opt_u32(memory, size_out, needed);
        if (room as usize) < terminated.len() {
            return too_small(flags, raw_kind, needed);
        }
        let _ = memory.write_bytes_at(data_out, &terminated);
        return check_type(flags, raw_kind, needed);
    }

    let needed = raw_data.len() as u32;
    write_opt_u32(memory, kind_out, raw_kind);
    write_opt_u32(memory, size_out, needed);
    if data_out == 0 {
        return check_type(flags, raw_kind, needed);
    }
    if (room as usize) < raw_data.len() {
        return too_small(flags, raw_kind, needed);
    }
    let _ = memory.write_bytes_at(data_out, raw_data);
    check_type(flags, raw_kind, needed)
}

fn encode_text(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        narrow_bytes(text)
    }
}

fn terminate_string(mut bytes: Vec<u8>, multi: bool, wide: bool) -> Vec<u8> {
    if wide {
        if bytes.len() % 2 != 0 {
            bytes.push(0);
        }
        if multi {
            while !bytes.ends_with(&[0, 0, 0, 0]) {
                bytes.extend_from_slice(&[0, 0]);
            }
        } else if !bytes.ends_with(&[0, 0]) {
            bytes.extend_from_slice(&[0, 0]);
        }
    } else if multi {
        while !bytes.ends_with(&[0, 0]) {
            bytes.push(0);
        }
    } else if bytes.last() != Some(&0) {
        bytes.push(0);
    }
    bytes
}

/// The answer for a buffer the value does not fit in: a type `flags` does
/// not take is told first.
fn too_small(flags: u32, kind: u32, size: u32) -> u32 {
    match check_type(flags, kind, size) {
        SUCCESS => MORE_DATA,
        refused => refused,
    }
}

fn check_type(flags: u32, kind: u32, size: u32) -> u32 {
    let rt = flags & RRF_RT_ANY;
    if rt == RRF_RT_ANY {
        return SUCCESS;
    }
    if kind == 3 && ((rt == RRF_RT_DWORD && size > 4) || (rt == RRF_RT_QWORD && size > 8)) {
        return DATATYPE_MISMATCH;
    }
    let bit = match kind {
        0 => RRF_RT_REG_NONE,
        1 => RRF_RT_REG_SZ,
        2 => RRF_RT_REG_EXPAND_SZ,
        3 => RRF_RT_REG_BINARY,
        4 => RRF_RT_REG_DWORD,
        7 => RRF_RT_REG_MULTI_SZ,
        11 => RRF_RT_REG_QWORD,
        _ => 0,
    };
    if rt & bit != 0 { SUCCESS } else { UNSUPPORTED_TYPE }
}

fn write_opt_u32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    if va != 0 {
        let _ = memory.write_u32_at(va, value);
    }
}

fn finish(memory: &mut dyn GuestMemory, flags: u32, data_out: u64, room: u32, status: u32) -> u32 {
    if status != SUCCESS && flags & RRF_ZEROONFAILURE != 0 && data_out != 0 && room != 0 {
        const CHUNK: [u8; 4096] = [0; 4096];
        let mut offset = 0usize;
        let total = room as usize;
        while offset < total {
            let n = (total - offset).min(CHUNK.len());
            if memory.write_bytes_at(data_out + offset as u64, &CHUNK[..n]).is_none() {
                break;
            }
            offset += n;
        }
    }
    status
}
