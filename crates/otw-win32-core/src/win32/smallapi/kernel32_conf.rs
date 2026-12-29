//! KERNEL32 functions a run of the conformance tests found missing
//! (#2260), as Windows Server 2025 answered `conf2255 k32`
//! (testdata/conf2255-windows-x64.txt and -x86.txt):
//!
//! - `_hread(file, buffer, count)` is `_lread` with a LONG count.
//! - EnumTimeFormatsA/W(callback, locale, flags): the locale's time
//!   formats one by one until the callback answers FALSE; TIME_NOSECONDS
//!   (2) gives the short ones to the W function only. Other flags:
//!   ERROR_INVALID_FLAGS. No callback or a locale that is none:
//!   ERROR_INVALID_PARAMETER.
//! - EnumDateFormatsA(callback, locale, flags): DATE_SHORTDATE (1, or 0),
//!   DATE_LONGDATE (2) or DATE_YEARMONTH (8), one of them.
//!   EnumDateFormatsExEx(callback, locale name, flags, lParam) gives each
//!   format's calendar and the lParam too (the long formats' calendars
//!   were not measured: the first is given).
//! - QueryIdleProcessorCycleTime(&bytes, buffer): 8 bytes a processor;
//!   with too few the bytes needed and, unless there was no buffer and no
//!   bytes, ERROR_INSUFFICIENT_BUFFER. The Ex function takes a processor
//!   group first: one that is none is ERROR_INVALID_PARAMETER. OTW counts
//!   no idle cycles: each processor's are the time since boot, a cycle a
//!   nanosecond.
//! - GetThreadSelectorEntry: a 64-bit program gets ERROR_NOT_SUPPORTED;
//!   a 32-bit one its flat code segment for selector 0x23 and
//!   ERROR_GEN_FAILURE for a selector that is none.
//! - GetDefaultCommConfigA: ERROR_INVALID_PARAMETER (no serial ports).
//!   WaitCommEvent fails as the other Comm functions (`comm`).
//!   ReadFileScatter and WriteFileGather: ERROR_INVALID_HANDLE for no
//!   handle, ERROR_INVALID_PARAMETER for a file not opened unbuffered and
//!   overlapped (OTW opens none so).
//! - ReplaceFileA is ReplaceFileW.
//! - SetLocaleInfoA/W: no data is ERROR_INVALID_PARAMETER, a type that
//!   cannot be set ERROR_INVALID_FLAGS. OTW keeps no user overrides: a
//!   type that can be set is accepted and stays as it was.
//! - SetUserGeoID: a nation that is not the user's own is
//!   ERROR_INVALID_PARAMETER (OTW knows one).
//! - FindActCtxSectionGuid: ERROR_SXS_KEY_NOT_FOUND, without a GUID
//!   ERROR_INVALID_PARAMETER. ZombifyActCtx: no context is
//!   ERROR_INVALID_PARAMETER.
//! - CloseConsoleHandle and DuplicateConsoleHandle are CloseHandle and
//!   DuplicateHandle within the process.
//! - DeleteVolumeMountPointA: ERROR_FILE_NOT_FOUND for no such folder,
//!   ERROR_NOT_A_REPARSE_POINT for a folder (OTW mounts no volumes).
//! - ADVAPI32's ImpersonateNamedPipeClient: ERROR_INVALID_HANDLE for no
//!   handle, ERROR_INVALID_FUNCTION for one that is no pipe.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};
use crate::win32::GuestMemoryAt;

use super::{api, api_whole, forward_all, read_text_at, release, scratch, scratch_wide, set_error, whole, whole_all, write_text};

const K32: &str = "KERNEL32.dll";
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_GEN_FAILURE: u32 = 31;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_FLAGS: u32 = 1004;
const ERROR_NOT_A_REPARSE_POINT: u32 = 4390;
const ERROR_SXS_KEY_NOT_FOUND: u32 = 14007;

/// The LOCALE_* types SetLocaleInfo sets (Microsoft's documentation of it).
const SETTABLE: &[u32] = &[
    0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x14, 0x16, 0x17, 0x18, 0x19, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x20, 0x23, 0x28, 0x29, 0x50, 0x51, 0x1003, 0x1006,
    0x1009, 0x100A, 0x100C, 0x100D, 0x1010,
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetUserGeoID" | "ZombifyActCtx" | "CloseConsoleHandle" | "DeleteVolumeMountPointA" | "DeleteVolumeMountPointW" | "ImpersonateNamedPipeClient" => 1,
        "QueryIdleProcessorCycleTime" => 2,
        "_hread" | "EnumTimeFormatsA" | "EnumTimeFormatsW" | "EnumDateFormatsA" | "QueryIdleProcessorCycleTimeEx" | "GetThreadSelectorEntry"
        | "GetDefaultCommConfigA" | "WaitCommEvent" | "SetLocaleInfoA" | "SetLocaleInfoW" => 3,
        "EnumDateFormatsExEx" | "DuplicateConsoleHandle" => 4,
        "ReadFileScatter" | "WriteFileGather" | "FindActCtxSectionGuid" => 5,
        "ReplaceFileA" => 6,
        _ => return None,
    })
}

/// The locales whose formats were measured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Locale {
    English,
    Polish,
}

/// The locale of an identifier: the default ones and English are OTW's
/// own; Polish was measured beside it.
pub fn locale_of(lcid: u32) -> Option<Locale> {
    match lcid {
        0 | 0x400 | 0x800 | 0x409 => Some(Locale::English),
        0x415 => Some(Locale::Polish),
        _ => None,
    }
}

/// EnumTimeFormats' formats, or the error.
pub fn time_formats(locale: Locale, flags: u32, wide: bool) -> Result<&'static [&'static str], u32> {
    match (flags, locale) {
        (0, Locale::English) => Ok(&["h:mm:ss tt", "hh:mm:ss tt", "H:mm:ss", "HH:mm:ss"]),
        (0, Locale::Polish) => Ok(&["HH:mm:ss"]),
        (2, Locale::English) if wide => Ok(&["h:mm tt", "hh:mm tt", "H:mm", "HH:mm"]),
        _ => Err(ERROR_INVALID_FLAGS),
    }
}

/// EnumDateFormats' formats with their calendars, or the error.
pub fn date_formats(locale: Locale, flags: u32) -> Result<&'static [(&'static str, u32)], u32> {
    match (flags, locale) {
        (0 | 1, Locale::English) => Ok(&[
            ("M/d/yyyy", 1), ("M/d/yy", 1), ("MM/dd/yy", 1), ("MM/dd/yyyy", 1), ("yy/MM/dd", 1), ("yyyy-MM-dd", 1), ("dd-MMM-yy", 1),
            ("M/d/yyyy", 2), ("M/d/yy", 2), ("MM/dd/yy", 2), ("MM/dd/yyyy", 2),
        ]),
        (2, Locale::English) => {
            Ok(&[("dddd, MMMM d, yyyy", 1), ("MMMM d, yyyy", 1), ("dddd, d MMMM, yyyy", 1), ("d MMMM, yyyy", 1), ("dddd, MMMM dd, yyyy", 1), ("MMMM dd, yyyy", 1)])
        }
        (8, Locale::English) => Ok(&[("MMMM yyyy", 1), ("MMMM, yyyy", 2)]),
        (0 | 1, Locale::Polish) => Ok(&[("d.MM.yyyy", 1), ("d MMM yyyy", 1)]),
        (2, Locale::Polish) => Ok(&[("dddd, d MMMM yyyy", 1), ("d MMMM yyyy", 1)]),
        _ => Err(ERROR_INVALID_FLAGS),
    }
}

/// GetFileType's kind of a handle (0: none).
fn kind(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64) -> u32 {
    let Some(handle) = crate::win32::no_handle::file_like(ctx, handle) else {
        return 0;
    };
    crate::win32::ntnative::kernel(ctx, memory, "GetFileType", &[handle])
}

/// The formats handed to the callback (`hand`: the text's address and the
/// format's calendar) until it answers FALSE.
fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, formats: &[(&str, u32)], wide: bool, mut hand: impl FnMut(&mut dyn GuestMemory, u32, u32) -> Option<u64>) {
    let text = scratch(ctx, memory, 2 * 80);
    for (index, (format, calendar)) in formats.iter().enumerate() {
        // (The A function does not give the first format again for
        // another calendar.)
        if !wide && index > 0 && *format == formats[0].0 {
            continue;
        }
        let units: Vec<u16> = format.encode_utf16().collect();
        write_text(memory, text, &units, wide, true);
        if hand(memory, text, *calendar).is_some_and(|answer| answer as u32 == 0) {
            break;
        }
    }
    release(ctx, text);
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(0)
    };
    Some(match name {
        "_hread" => forward_all(ctx, memory, K32, "_lread", &whole_all(ctx, args)[..3]),
        "EnumTimeFormatsA" | "EnumTimeFormatsW" => {
            let wide = name.ends_with('W');
            let Some(locale) = locale_of(args[1]).filter(|_| args[0] != 0) else { return fail(ERROR_INVALID_PARAMETER) };
            let formats = match time_formats(locale, args[2], wide) {
                Ok(formats) => formats,
                Err(code) => return fail(code),
            };
            let formats: Vec<(&str, u32)> = formats.iter().map(|&format| (format, 1)).collect();
            let callback = args[0];
            enumerate(ctx, memory, &formats, wide, |memory, text, _| memory.call_guest_wide(callback, &[u64::from(text)]));
            1
        }
        "EnumDateFormatsA" => {
            let Some(locale) = locale_of(args[1]).filter(|_| args[0] != 0) else { return fail(ERROR_INVALID_PARAMETER) };
            let formats = match date_formats(locale, args[2]) {
                Ok(formats) => formats,
                Err(code) => return fail(code),
            };
            let callback = args[0];
            enumerate(ctx, memory, formats, false, |memory, text, _| memory.call_guest_wide(callback, &[u64::from(text)]));
            1
        }
        // (callback, locale name, flags, lParam)
        "EnumDateFormatsExEx" => {
            let callback = whole(ctx, args, 0);
            let locale_name = whole(ctx, args, 1);
            let locale = if locale_name == 0 {
                Some(Locale::English)
            } else {
                match String::from_utf16_lossy(&read_text_at(memory, locale_name, true)).to_ascii_lowercase().as_str() {
                    "" | "en-us" => Some(Locale::English),
                    "pl-pl" => Some(Locale::Polish),
                    _ => None,
                }
            };
            let Some(locale) = locale.filter(|_| callback != 0) else { return fail(ERROR_INVALID_PARAMETER) };
            let formats = match date_formats(locale, args[2]) {
                Ok(formats) => formats,
                Err(code) => return fail(code),
            };
            let lparam = whole(ctx, args, 3);
            enumerate(ctx, memory, formats, true, |memory, text, calendar| memory.call_guest_at(callback, &[u64::from(text), u64::from(calendar), lparam]));
            1
        }
        "QueryIdleProcessorCycleTime" | "QueryIdleProcessorCycleTimeEx" => {
            let ex = usize::from(name.ends_with("Ex"));
            if ex == 1 && args[0] & 0xFFFF != 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let (length_at, buffer) = (whole(ctx, args, ex), whole(ctx, args, ex + 1));
            let Some(room) = memory.read_u32_at(length_at) else { return fail(ERROR_INVALID_PARAMETER) };
            let processors = crate::win32::processors::processor_count(ctx, true);
            let needed = processors * 8;
            if room < needed || buffer == 0 {
                let _ = memory.write_u32_at(length_at, needed);
                if buffer == 0 && room == 0 {
                    return Some(1);
                }
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let cycles = crate::win32::clock::uptime_us().saturating_mul(1000).max(1);
            for index in 0..u64::from(processors) {
                let _ = memory.write_u64_at(buffer + 8 * index, cycles);
            }
            let _ = memory.write_u32_at(length_at, needed);
            1
        }
        // (thread, selector, &LDT_ENTRY)
        "GetThreadSelectorEntry" => {
            if memory.ptr_size() == 8 {
                return fail(ERROR_NOT_SUPPORTED);
            }
            if args[1] != 0x23 {
                return fail(ERROR_GEN_FAILURE);
            }
            // Limit 0xFFFFF pages from base 0: code, read and execute,
            // accessed (0x1B), ring 3, present, 32-bit.
            let _ = memory.write_bytes_at(whole(ctx, args, 2), &[0xFF, 0xFF, 0, 0, 0, 0xFB, 0xCF, 0]);
            1
        }
        "GetDefaultCommConfigA" => return fail(ERROR_INVALID_PARAMETER),
        "WaitCommEvent" => {
            let kind = kind(ctx, memory, whole(ctx, args, 0));
            return fail(crate::win32::comm::error_for(kind));
        }
        "ReadFileScatter" | "WriteFileGather" => {
            let kind = kind(ctx, memory, whole(ctx, args, 0));
            return fail(if kind == 0 { ERROR_INVALID_HANDLE } else { ERROR_INVALID_PARAMETER });
        }
        // (replaced, replacement, backup, flags, exclude, reserved)
        "ReplaceFileA" => {
            let mut own = whole_all(ctx, args);
            let mut made = Vec::new();
            for index in 0..3 {
                if own[index] != 0 {
                    let units = read_text_at(memory, own[index], false);
                    let va = scratch_wide(ctx, memory, &units, 0);
                    made.push(va);
                    own[index] = u64::from(va);
                }
            }
            let result = api_whole(ctx, memory, K32, "ReplaceFileW", &own[..6]);
            for va in made {
                release(ctx, va);
            }
            result
        }
        "SetLocaleInfoA" | "SetLocaleInfoW" => {
            if whole(ctx, args, 2) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            if !SETTABLE.contains(&(args[1] & 0xFFFF)) {
                return fail(ERROR_INVALID_FLAGS);
            }
            1
        }
        "SetUserGeoID" => {
            // (GEOCLASS_NATION)
            if args[0] != api(ctx, memory, K32, "GetUserGeoID", &[16]) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            1
        }
        // (flags, extension GUID, section, GUID, &data)
        "FindActCtxSectionGuid" => return fail(if whole(ctx, args, 3) == 0 { ERROR_INVALID_PARAMETER } else { ERROR_SXS_KEY_NOT_FOUND }),
        "ZombifyActCtx" => {
            if matches!(args[0], 0 | u32::MAX) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            1
        }
        "CloseConsoleHandle" => {
            if kind(ctx, memory, whole(ctx, args, 0)) == 0 {
                return fail(ERROR_INVALID_HANDLE);
            }
            api(ctx, memory, K32, "CloseHandle", &[args[0]])
        }
        // (handle, access, inherit, options)
        "DuplicateConsoleHandle" => {
            if kind(ctx, memory, whole(ctx, args, 0)) == 0 {
                return fail(ERROR_INVALID_HANDLE);
            }
            let out = scratch(ctx, memory, 8);
            let own = u32::MAX; // the process's pseudo-handle
            let ok = api(ctx, memory, K32, "DuplicateHandle", &[own, args[0], own, out, args[1], args[2], args[3]]); // guard: values (a handle: 32 bits on Windows too; DWORDs)
            let copy = memory.read_u32(out).unwrap_or(0);
            release(ctx, out);
            if ok == 0 {
                return Some(0);
            }
            copy
        }
        "DeleteVolumeMountPointA" | "DeleteVolumeMountPointW" => {
            let path = whole(ctx, args, 0);
            if path == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let units = read_text_at(memory, path, name.ends_with('W'));
            let wide = scratch_wide(ctx, memory, &units, 0);
            let attributes = api(ctx, memory, K32, "GetFileAttributesW", &[wide]);
            release(ctx, wide);
            return fail(if attributes == u32::MAX { ERROR_FILE_NOT_FOUND } else { ERROR_NOT_A_REPARSE_POINT });
        }
        "ImpersonateNamedPipeClient" => match kind(ctx, memory, whole(ctx, args, 0)) {
            0 => return fail(ERROR_INVALID_HANDLE),
            3 => 1,
            _ => return fail(1), // ERROR_INVALID_FUNCTION
        },
        _ => return None,
    })
}

#[cfg(test)]
#[path = "kernel32_conf_tests.rs"]
mod tests;
