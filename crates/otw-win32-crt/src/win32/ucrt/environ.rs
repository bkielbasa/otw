//! The C runtime's own environment (#2329): the list `_environ` points
//! at is what `getenv` reads and `_putenv` changes.
//!
//! As Windows answered `cxx2327.c` (testdata/crt2329-windows-x64.txt and
//! -x86, `environment`), msvcrt.dll and ucrtbase.dll alike:
//!
//! - A program with a narrow `main` has `_environ` from the start and
//!   `_wenviron` NULL until its first wide call (`_wgetenv`,
//!   `_wputenv`), which makes the wide list; what `_putenv` set before
//!   is in it.
//! - `_putenv("name=value")` adds a string to the list (a new list one
//!   longer: `__initenv` stays the old one), or puts a new string in the
//!   variable's place; `getenv` gives a pointer into the list's string,
//!   and finds a name whatever its case. The system's environment gets
//!   the variable too.
//! - SetEnvironmentVariable changes nothing `getenv` sees: neither a
//!   variable's new value nor a new variable.
//! - `_putenv("name=")` takes the variable out (the list keeps its
//!   length's place: one fewer string) and is 0 again when it is gone.
//!   `_putenv` of "=", "=dog", "name" without '=', "" and NULL is -1.
//! - `_putenv_s(name, value)`: no name, an empty one, "=" or no value is
//!   EINVAL (22, in errno too); an empty value takes the variable out;
//!   "otw=cat" as the name is taken (0).
//! - `getenv_s(&length, buffer, size, name)`: the length with its NUL
//!   and the value; a buffer too small gives ERANGE (34), the length,
//!   an empty string and leaves errno; no buffer of size 0 gives 0 and
//!   the length; a variable not there 0, length 0 and an empty string;
//!   no `length` EINVAL (errno too); no name 0 and length 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn key(wide: bool) -> &'static str {
    if wide { "wenviron" } else { "environ" }
}

/// A string of the list as UTF-16.
fn text_at(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if wide {
        wstr(memory, u64::from(va))
    } else {
        unicode::cp_to_wide(unicode::ACP, &cstr(memory, u64::from(va)))
    }
}

/// A string for the list, of the heap's.
fn text_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u16], wide: bool) -> u32 {
    if wide {
        let va = alloc(ctx, text.len() as u64 * 2 + 2);
        put_w(memory, va, text);
        va
    } else {
        let bytes = unicode::wide_to_cp(unicode::ACP, text);
        let va = alloc(ctx, bytes.len() as u64 + 1);
        put_c(memory, va, &bytes);
        va
    }
}

/// The list's strings, in order.
fn strings(memory: &mut dyn GuestMemory, table: u32) -> Vec<u32> {
    let size = memory.ptr_size();
    let mut found = Vec::new();
    while found.len() < 0x10000 {
        match memory.read_ptr(table + found.len() as u32 * size) {
            Some(va) if va != 0 => found.push(va as u32),
            _ => break,
        }
    }
    found
}

/// A new list of `strings`, which the variables that hold the old one
/// now hold: `__p__environ`'s and the one the program imports.
fn publish(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, strings: &[u32]) -> u32 {
    let size = memory.ptr_size();
    let table = alloc(ctx, (strings.len() as u64 + 1) * u64::from(size));
    for (index, text) in strings.iter().enumerate() {
        let _ = memory.write_ptr(table + index as u32 * size, u64::from(*text));
    }
    let _ = memory.write_ptr(table + strings.len() as u32 * size, 0);
    let function = if wide { "__p__wenviron" } else { "__p__environ" };
    let slot = state(ctx, |s| {
        s.statics.insert(key(wide).into(), table);
        s.statics.get(function).copied()
    });
    let imported = ctx.builtin.get(if wide { "__variable__wenviron" } else { "__variable__environ" }).copied();
    for variable in slot.into_iter().chain(imported) {
        let _ = memory.write_ptr(variable, u64::from(table));
    }
    table
}

/// The list there is, if any.
pub(super) fn made(ctx: &ApiContext, wide: bool) -> Option<u32> {
    state(ctx, |s| s.statics.get(key(wide)).copied())
}

/// The environment as the C library hands it to `main` (`_environ`,
/// `__wgetmainargs`): `NAME=value` strings, then NULL. Made at its first
/// use, of the process's variables then (MinGW programs, Git, take
/// their whole environment from it).
pub(super) fn list(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> u32 {
    if let Some(table) = made(ctx, wide) {
        return table;
    }
    // (Not the drives' `=X:` ones, as the C runtime leaves them out,
    // #1586. The wide list too is of the process's variables, whole: not
    // of the narrow list's strings, which the code page has cut, #783.)
    let texts: Vec<Vec<u16>> =
        crate::win32::env::block(ctx).into_iter().filter(|v| !v.starts_with('=')).map(|v| v.encode_utf16().collect()).collect();
    let strings: Vec<u32> = texts.iter().map(|text| text_in(ctx, memory, text, wide)).collect();
    publish(ctx, memory, wide, &strings)
}

fn same_name(entry: &[u16], name: &[u16]) -> bool {
    let fold = |unit: u16| char::from_u32(u32::from(unit)).map_or(u32::from(unit), |c| c.to_uppercase().next().unwrap_or(c) as u32);
    entry.len() > name.len() && entry[name.len()] == u16::from(b'=') && entry.iter().zip(name).all(|(a, b)| fold(*a) == fold(*b))
}

/// Where `name`'s value is in the list (made if need be), and the value.
pub(super) fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &[u16], wide: bool) -> Option<(u32, Vec<u16>)> {
    if name.is_empty() {
        return None;
    }
    let table = list(ctx, memory, wide);
    let unit = if wide { 2 } else { 1 };
    for va in strings(memory, table) {
        let text = text_at(memory, va, wide);
        if same_name(&text, name) {
            // (In the string itself: past the name as it is stored.)
            let before = if wide { name.len() + 1 } else { cstr(memory, u64::from(va)).iter().position(|&b| b == b'=').map_or(0, |at| at + 1) };
            return Some((va + (before * unit) as u32, text[name.len() + 1..].to_vec()));
        }
    }
    None
}

/// Set `name` to `value`, or take it out (None), in each list there is
/// and in the system's environment.
pub(super) fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &[u16], value: Option<&[u16]>) {
    for wide in [false, true] {
        // (The narrow list is the runtime's from the start.)
        let Some(table) = made(ctx, wide).or_else(|| (!wide).then(|| list(ctx, memory, false))) else { continue };
        let mut all = strings(memory, table);
        let at = all.iter().position(|&va| same_name(&text_at(memory, va, wide), name));
        let entry = value.map(|value| {
            let text: Vec<u16> = name.iter().copied().chain([u16::from(b'=')]).chain(value.iter().copied()).collect();
            text_in(ctx, memory, &text, wide)
        });
        let size = memory.ptr_size();
        match (at, entry) {
            (Some(at), Some(entry)) => {
                let _ = memory.write_ptr(table + at as u32 * size, u64::from(entry));
            }
            (Some(at), None) => {
                all.remove(at);
                for (index, va) in all.iter().copied().chain([0]).enumerate() {
                    let _ = memory.write_ptr(table + index as u32 * size, u64::from(va));
                }
            }
            (None, Some(entry)) => {
                all.push(entry);
                publish(ctx, memory, wide, &all);
            }
            (None, None) => {}
        }
    }
    let name = String::from_utf16_lossy(name);
    let value = value.map(String::from_utf16_lossy);
    crate::win32::env::set(ctx, &name, value.as_deref());
}

/// A name or value given to a narrow or wide function, as UTF-16; None
/// for NULL.
fn given(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<Vec<u16>> {
    (va != 0).then(|| if wide { wstr(memory, va) } else { unicode::cp_to_wide(unicode::ACP, &cstr(memory, va)) })
}

/// `_putenv(text)` and `_wputenv`: 0, or -1.
pub(super) fn putenv(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: u64, wide: bool) -> u64 {
    const FAILED: u64 = u32::MAX as u64;
    let Some(text) = given(memory, text, wide) else {
        set_errno(ctx, memory, EINVAL);
        return FAILED;
    };
    if wide {
        list(ctx, memory, true);
    }
    match text.iter().position(|&unit| unit == u16::from(b'=')) {
        None | Some(0) => FAILED,
        Some(at) => {
            let value = &text[at + 1..];
            set(ctx, memory, &text[..at], (!value.is_empty()).then_some(value));
            0
        }
    }
}

/// `_putenv_s(name, value)` and `_wputenv_s`: 0, or EINVAL.
pub(super) fn putenv_s(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: u64, value: u64, wide: bool) -> u64 {
    let (name, value) = match (given(memory, name, wide), given(memory, value, wide)) {
        (Some(name), Some(value)) if !name.is_empty() && name[0] != u16::from(b'=') => (name, value),
        _ => {
            set_errno(ctx, memory, EINVAL);
            return u64::from(EINVAL);
        }
    };
    if wide {
        list(ctx, memory, true);
    }
    // (A name with '=' in it: what follows is the value's start.)
    let (name, value) = match name.iter().position(|&unit| unit == u16::from(b'=')) {
        Some(at) => (name[..at].to_vec(), name[at + 1..].iter().copied().chain([u16::from(b'=')]).chain(value).collect()),
        None => (name, value),
    };
    set(ctx, memory, &name, (!value.is_empty()).then_some(&value[..]));
    0
}

/// `getenv_s(&length, buffer, size, name)` and `_wgetenv_s`.
pub(super) fn getenv_s(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: [u64; 4], wide: bool) -> u64 {
    let [length, buffer, size, name] = a;
    if length == 0 {
        set_errno(ctx, memory, EINVAL);
        return u64::from(EINVAL);
    }
    let unit = if wide { 2 } else { 1 };
    let empty = |memory: &mut dyn GuestMemory| {
        if buffer != 0 && size > 0 {
            let _ = memory.write_bytes_at(buffer, &vec![0; unit]);
        }
    };
    let found = given(memory, name, wide).and_then(|name| find(ctx, memory, &name, wide));
    let Some((_, value)) = found else {
        let _ = memory.write_ptr_at(length, 0);
        empty(memory);
        return 0;
    };
    let bytes: Vec<u8> = if wide {
        value.iter().chain(&[0]).flat_map(|unit| unit.to_le_bytes()).collect()
    } else {
        unicode::wide_to_cp(unicode::ACP, &value).into_iter().chain([0]).collect()
    };
    let required = (bytes.len() / unit) as u64;
    let _ = memory.write_ptr_at(length, required);
    if buffer == 0 && size == 0 {
        return 0;
    }
    if required > size {
        empty(memory);
        return u64::from(ERANGE);
    }
    let _ = memory.write_bytes_at(buffer, &bytes);
    0
}
