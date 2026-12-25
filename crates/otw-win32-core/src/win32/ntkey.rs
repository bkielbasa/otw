//! NTDLL's key calls on an open key (#1955): NtQueryValueKey,
//! NtEnumerateValueKey, NtQueryKey and NtEnumerateKey, and NtSetValueKey
//! (#1988; and their Zw names), which the MSYS2 runtime (MinGit's `msys-2.0.dll`) reads the
//! registry with. The key is the registry's (`registry::native`); this
//! file lays its answers out as Windows does, measured by
//! `scripts/windows-oracle/ntkey1955.c` (Server 2025 and 2022, 32- and
//! 64-bit alike):
//!
//! - a buffer smaller than the class's fixed part: STATUS_BUFFER_TOO_SMALL,
//!   nothing written;
//! - at least the fixed part but not the whole answer:
//!   STATUS_BUFFER_OVERFLOW, the answer's first `length` bytes written
//!   (the fixed part and as much of the name and data as fit);
//! - either way and on success the whole answer's size in ResultLength
//!   (written first: a NULL buffer of a non-zero length is then
//!   STATUS_ACCESS_VIOLATION); no ResultLength STATUS_ACCESS_VIOLATION;
//! - a missing value STATUS_OBJECT_NAME_NOT_FOUND, an index past the last
//!   STATUS_NO_MORE_ENTRIES, a predefined key (HKEY_CURRENT_USER) or no
//!   key STATUS_INVALID_HANDLE, ResultLength untouched;
//! - values enumerate in the order they were made, subkeys in name order.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry::native::{self, NativeKey, NativeValue};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_PENDING: u32 = 0x103;
const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
const STATUS_BUFFER_OVERFLOW: u32 = 0x8000_0005;
const STATUS_NO_MORE_ENTRIES: u32 = 0x8000_001A;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_NO_MEMORY: u32 = 0xC000_0017;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_CANNOT_DELETE: u32 = 0xC000_0121;
const STATUS_KEY_DELETED: u32 = 0xC000_017C;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtDeleteKey" | "ZwDeleteKey" => 1,
        "NtQueryKey" | "ZwQueryKey" => 5,
        "NtQueryValueKey" | "ZwQueryValueKey" | "NtEnumerateValueKey" | "ZwEnumerateValueKey" | "NtEnumerateKey" | "ZwEnumerateKey"
        | "NtSetValueKey" | "ZwSetValueKey" => 6,
        "NtNotifyChangeKey" | "ZwNotifyChangeKey" => 10,
        "NtNotifyChangeMultipleKeys" | "ZwNotifyChangeMultipleKeys" => 12,
        _ => return None,
    })
}

/// An answer: its bytes, the size of its fixed part and of the name
/// right after it, which a short buffer gets whole characters of (data,
/// and KeyNameInformation's name, are cut at any byte).
struct Answer {
    bytes: Vec<u8>,
    fixed: usize,
    name: usize,
}

fn units(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn put(bytes: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// KEY_VALUE_*_INFORMATION `class` of `value`: Basic (0), Full (1),
/// Partial (2), FullAlign64 (3), PartialAlign64 (4; only NtQueryValueKey
/// takes the Align64 ones). None for another class.
fn value_answer(value: &NativeValue, class: u32) -> Option<Answer> {
    let name = units(&value.name);
    let data = &value.data;
    let mut bytes = Vec::new();
    let fixed = match class {
        0 => {
            put(&mut bytes, &[0, value.kind, name.len() as u32]);
            bytes.extend_from_slice(&name);
            12
        }
        1 | 3 => {
            // The data after the name, at a multiple of 8; none: no
            // offset (-1) and no padding.
            let offset = if data.is_empty() { u32::MAX } else { (20 + name.len() as u32).next_multiple_of(8) };
            put(&mut bytes, &[0, value.kind, offset, data.len() as u32, name.len() as u32]);
            bytes.extend_from_slice(&name);
            if !data.is_empty() {
                bytes.resize(offset as usize, 0);
                bytes.extend_from_slice(data);
            }
            20
        }
        2 => {
            put(&mut bytes, &[0, value.kind, data.len() as u32]);
            bytes.extend_from_slice(data);
            12
        }
        4 => {
            put(&mut bytes, &[value.kind, data.len() as u32]);
            bytes.extend_from_slice(data);
            8
        }
        _ => return None,
    };
    let name = if matches!(class, 0 | 1 | 3) { name.len() } else { 0 };
    Some(Answer { bytes, fixed, name })
}

/// The longest of `lengths` (0 for none).
fn longest(lengths: impl Iterator<Item = usize>) -> u32 {
    lengths.max().unwrap_or(0) as u32
}

/// KEY_*_INFORMATION `class` of `key` (named `leaf`, with `key`'s
/// subkeys and values: a subkey being enumerated has its own):
/// Basic (0), Node (1), Full (2), Name (3), Cached (4), Flags (5),
/// Virtualization (6), HandleTags (7, `x86`: a 32-bit process's handle).
/// A key has no class: its offset -1, its length 0.
fn key_answer(key: &NativeKey, leaf: &str, class: u32, x86: bool) -> Option<Answer> {
    let name = units(leaf);
    let time = key.written.to_le_bytes();
    let subkeys = key.subkeys.len() as u32;
    let longest_subkey = longest(key.subkeys.iter().map(|k| k.encode_utf16().count() * 2));
    let values = key.values.len() as u32;
    let longest_name = longest(key.values.iter().map(|v| v.name.encode_utf16().count() * 2));
    let longest_data = longest(key.values.iter().map(|v| v.data.len()));
    let mut bytes = Vec::new();
    let fixed = match class {
        0 => {
            bytes.extend_from_slice(&time);
            put(&mut bytes, &[0, name.len() as u32]);
            bytes.extend_from_slice(&name);
            16
        }
        1 => {
            bytes.extend_from_slice(&time);
            put(&mut bytes, &[0, u32::MAX, 0, name.len() as u32]);
            bytes.extend_from_slice(&name);
            24
        }
        2 => {
            bytes.extend_from_slice(&time);
            put(&mut bytes, &[0, u32::MAX, 0, subkeys, longest_subkey, 0, values, longest_name, longest_data]);
            44
        }
        3 => {
            let full = units(&key.name);
            put(&mut bytes, &[full.len() as u32]);
            bytes.extend_from_slice(&full);
            4
        }
        4 => {
            bytes.extend_from_slice(&time);
            put(&mut bytes, &[0, subkeys, longest_subkey, values, longest_name, longest_data, name.len() as u32, 0]);
            40
        }
        5 => {
            put(&mut bytes, &[0, 0, 0]);
            12
        }
        6 => {
            put(&mut bytes, &[0]);
            4
        }
        7 => {
            put(&mut bytes, &[if x86 { 0x400 } else { 0 }]);
            4
        }
        _ => return None,
    };
    let name = if matches!(class, 0 | 1) { name.len() } else { 0 };
    Some(Answer { bytes, fixed, name })
}

/// `answer` to the program's `buffer` of `length` bytes, its size to
/// `result`: the status.
fn give(memory: &mut dyn GuestMemory, answer: &Answer, buffer: u64, length: u64, result: u64) -> u32 {
    let total = answer.bytes.len();
    if result == 0 || memory.write_u32_at(result, total as u32).is_none() {
        return STATUS_ACCESS_VIOLATION;
    }
    let length = length.min(u64::from(u32::MAX)) as usize;
    if length < answer.fixed {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let shown = length.min(total);
    let mut bytes = answer.bytes[..shown].to_vec();
    // A name is cut between its characters: of one cut in half, a 0.
    let into_name = shown - answer.fixed;
    if shown < total && into_name <= answer.name && into_name % 2 == 1 {
        bytes[shown - 1] = 0;
    }
    if buffer == 0 || memory.write_bytes_at(buffer, &bytes).is_none() {
        return STATUS_ACCESS_VIOLATION;
    }
    if shown < total { STATUS_BUFFER_OVERFLOW } else { STATUS_SUCCESS }
}

/// A UNICODE_STRING at `at` (its whole address): its text; None when it
/// cannot be read.
fn unicode_string(memory: &mut dyn GuestMemory, at: u64) -> Option<String> {
    if at == 0 {
        return None;
    }
    let ptr = u64::from(memory.ptr_size());
    let length = memory.read_u16_at(at)? as usize;
    let buffer = memory.read_ptr_at(at + ptr)?;
    if length == 0 {
        return Some(String::new());
    }
    let bytes = memory.read_bytes_at(buffer, length & !1)?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&units))
}

/// NtSetValueKey(key, &name, title index, type, data, size) (#1988), as
/// measured (`netapi1988.c`, Server 2025, x86 and x64 alike): the value
/// is set as RegSetValueExW sets it, the title index ignored, any type
/// taken; no name or data that cannot be read (a NULL one of a non-zero
/// size) STATUS_ACCESS_VIOLATION; a name of an odd length
/// STATUS_INVALID_PARAMETER; no key, or a predefined one (HKEY_CURRENT_USER),
/// STATUS_INVALID_HANDLE. (Windows keeps a string's bytes as given; OTW
/// keeps strings with their terminator, so one set without it reads back
/// with it.)
fn set_value(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let name_at = arg(1);
    if name_at == 0 {
        return STATUS_ACCESS_VIOLATION;
    }
    let Some(length) = memory.read_u16_at(name_at) else { return STATUS_ACCESS_VIOLATION };
    if length % 2 == 1 {
        return STATUS_INVALID_PARAMETER;
    }
    let Some(value_name) = unicode_string(memory, name_at) else { return STATUS_ACCESS_VIOLATION };
    let (data, size) = (arg(4), arg(5) as u32);
    if size != 0 && (data == 0 || memory.read_bytes_at(data, size as usize).is_none()) {
        return STATUS_ACCESS_VIOLATION;
    }
    let handle = arg(0) as u32;
    if let Err(status) = native::open_key(ctx, handle, memory.ptr_size() == 4) {
        return status;
    }
    // RegSetValueExW(key, name, 0, type, data, size): its arguments where
    // NtSetValueKey has them, the name terminated in a block of its own.
    let text: Vec<u8> = value_name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(text.len() as u32) else { return STATUS_NO_MEMORY };
    let _ = memory.write_bytes(block, &text);
    let args = [handle, block, 0, arg(3) as u32, data as u32, size];
    let whole = [u64::from(handle), u64::from(block), 0, u64::from(arg(3) as u32), data, u64::from(size)];
    let set = || crate::win32::registry::dispatch(ctx, memory, "RegSetValueExW", &args).map_or(1, |o| o.value);
    let code = crate::win32::x64::with_whole(ctx, &whole, set);
    ctx.shared.borrow_mut().heap.free(block);
    match code {
        0 => STATUS_SUCCESS,
        5 => STATUS_ACCESS_DENIED,
        6 => STATUS_INVALID_HANDLE,
        _ => STATUS_INVALID_PARAMETER,
    }
}

/// NtNotifyChangeKey (key, event, apc, context, iosb, filter, tree,
/// buffer, size, asynchronous) and NtNotifyChangeMultipleKeys (key,
/// count, subordinates, event, apc, context, iosb, filter, tree, buffer,
/// size, asynchronous), #2083: GIO's g_win32_registry_key_watch looks the
/// latter up in NTDLL and, when it is missing, leaves its g_once in
/// progress (g_once_init_leave_pointer refuses the NULL) and the next
/// watch waits for ever (GIMP 3, Inkscape). An asynchronous watch of a
/// key is STATUS_PENDING, as Microsoft documents for an event that has
/// not occurred yet; OTW reports no registry changes (as
/// RegNotifyChangeKeyValue's event is never set), so it stays pending:
/// the event, the APC and the IO_STATUS_BLOCK are left alone. A
/// synchronous one would wait for a change OTW never reports:
/// STATUS_NOT_IMPLEMENTED rather than a thread blocked for good.
fn notify(ctx: &ApiContext, multiple: bool, a: &[u64], x86: bool) -> u32 {
    let asynchronous = a.get(if multiple { 11 } else { 9 }).copied().unwrap_or(0) as u8 != 0;
    if let Err(status) = native::open_key(ctx, a.first().copied().unwrap_or(0) as u32, x86) {
        return status;
    }
    if asynchronous {
        STATUS_PENDING
    } else {
        STATUS_NOT_IMPLEMENTED
    }
}

/// NtDeleteKey(key) (#2197: VS Code's Code.exe imports it), as measured
/// (`vsc2197.c ntdel`, Server 2025 and 2022, x86 and x64 alike): a key
/// without subkeys goes, its values with it, and its handles (this one
/// and any other) answer ERROR_KEY_DELETED from then on; one with
/// subkeys is STATUS_CANNOT_DELETE; a key deleted already, again
/// STATUS_SUCCESS; no key or a predefined one (HKEY_CURRENT_USER)
/// STATUS_INVALID_HANDLE; a handle of another kind (an event)
/// STATUS_OBJECT_TYPE_MISMATCH. (Windows refuses a handle opened without
/// DELETE access, STATUS_ACCESS_DENIED; OTW keeps no key handle's
/// rights.)
fn delete_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> u32 {
    match native::open_key(ctx, handle, memory.ptr_size() == 4) {
        Ok(key) if !key.subkeys.is_empty() => STATUS_CANNOT_DELETE,
        // RegDeleteKeyW(key, NULL): the key itself, its arguments whole.
        Ok(_) => match crate::win32::x64::as_call(ctx, &[u64::from(handle), 0], || {
            crate::win32::registry::dispatch(ctx, memory, "RegDeleteKeyW", &[handle, 0]).map_or(1, |o| o.value)
        }) {
            0 | 2 => STATUS_SUCCESS,
            5 => STATUS_ACCESS_DENIED,
            _ => STATUS_CANNOT_DELETE,
        },
        Err(STATUS_KEY_DELETED) => STATUS_SUCCESS,
        Err(_) if ctx.shared.borrow().sync.has(handle) => STATUS_OBJECT_TYPE_MISMATCH,
        Err(status) => status,
    }
}

/// The status of key call `name` (`a`: its arguments, whole).
fn status(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let x86 = memory.ptr_size() == 4;
    let base = name.trim_start_matches("Nt").trim_start_matches("Zw");
    if base == "SetValueKey" {
        return set_value(ctx, memory, a);
    }
    if base == "DeleteKey" {
        return delete_key(ctx, memory, arg(0) as u32);
    }
    if base.starts_with("NotifyChange") {
        return notify(ctx, base == "NotifyChangeMultipleKeys", a, x86);
    }
    // (key, name | index, class, buffer, length, &result); NtQueryKey
    // (key, class, buffer, length, &result).
    let (class, buffer, length, result) = match base {
        "QueryKey" => (arg(1) as u32, arg(2), arg(3) as u32, arg(4)),
        _ => (arg(2) as u32, arg(3), arg(4) as u32, arg(5)),
    };
    let class_known = match base {
        "QueryValueKey" => class <= 4,
        "EnumerateValueKey" => class <= 2,
        "QueryKey" => class <= 7,
        _ => class <= 2,
    };
    if !class_known {
        return STATUS_INVALID_PARAMETER;
    }
    let key = match native::open_key(ctx, arg(0) as u32, x86) {
        Ok(key) => key,
        // KeyHandleTagsInformation is the handle's: a deleted key's
        // (STATUS_KEY_DELETED) answers it (#2209, `key2209.c`).
        Err(0xC000_017C) if base == "QueryKey" && class == 7 => NativeKey { name: String::new(), values: Vec::new(), subkeys: Vec::new(), written: 0 },
        Err(status) => return status,
    };
    let answer = match base {
        "QueryValueKey" => {
            let Some(value_name) = unicode_string(memory, arg(1)) else {
                return STATUS_ACCESS_VIOLATION;
            };
            let Some(value) = key.value(&value_name) else {
                return STATUS_OBJECT_NAME_NOT_FOUND;
            };
            value_answer(value, class)
        }
        "EnumerateValueKey" => {
            let Some(value) = key.values.get(arg(1) as u32 as usize) else {
                return STATUS_NO_MORE_ENTRIES;
            };
            value_answer(value, class)
        }
        "QueryKey" => key_answer(&key, key.leaf(), class, x86),
        _ => {
            // Subkeys in name order, as Windows enumerates them.
            let mut names = key.subkeys.clone();
            names.sort_by_key(|n| n.to_uppercase());
            let Some(leaf) = names.get(arg(1) as u32 as usize) else {
                return STATUS_NO_MORE_ENTRIES;
            };
            let child = match native::open_subkey(ctx, arg(0) as u32, leaf, x86) {
                Ok(child) => child,
                Err(status) => return status,
            };
            key_answer(&child, leaf, class, x86)
        }
    };
    match answer {
        Some(answer) => give(memory, &answer, buffer, u64::from(length), result),
        None => STATUS_INVALID_PARAMETER,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let status = status(ctx, memory, name, a);
    if std::env::var_os("OTW_TRACE_REGISTRY").is_some() {
        eprintln!("[reg] {name} {:#x} -> {status:#x}", a.first().copied().unwrap_or(0));
    }
    Some(ApiOutcome::wide(u64::from(status), count))
}

#[cfg(test)]
#[path = "ntkey_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ntkey_set_tests.rs"]
mod set_tests;

#[cfg(test)]
#[path = "ntkey_notify_tests.rs"]
mod notify_tests;

#[cfg(test)]
#[path = "ntkey_delete_tests.rs"]
mod delete_tests;
