//! The NLS functions .NET's globalization uses when ICU is not there (it
//! falls back to them, as on Windows before 10): finding a string in
//! another, Unicode normalization, calendar data and the formats a culture
//! offers. They answer for the user's locale (en-US unless changed), with
//! the Gregorian calendar, as `GetLocaleInfoEx` does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const FIND_STARTSWITH: u32 = 0x0010_0000;
const FIND_ENDSWITH: u32 = 0x0020_0000;
const FIND_FROMEND: u32 = 0x0080_0000;
const CAL_RETURN_NUMBER: u32 = 0x2000_0000;
const CAL_GREGORIAN: u32 = 1;

/// Where 32-bit ARM programs' system files would be, as
/// GetSystemWow64Directory2 names the folder (OTW runs none).
const SYSARM32: &str = "C:\\WINDOWS\\SysArm32";

/// GetMachineTypeAttributes' answer on a `native` machine for programs of
/// `machine`, as Windows answers on x64 and on ARM64
/// (testdata/arch1339-windows.txt): user mode (1), kernel mode (2), under
/// WOW64 (4). x86 runs under WOW64 on both; the machine's own runs in
/// both modes; x64 runs in user mode on ARM64 (emulated, #1338); 32-bit
/// ARM and ARM64EC are no machine of their own.
pub fn machine_type_attributes(native: u16, machine: u16) -> u32 {
    use crate::kernel::pe::{IMAGE_FILE_MACHINE_AMD64 as AMD64, IMAGE_FILE_MACHINE_ARM64 as ARM64, IMAGE_FILE_MACHINE_I386 as I386};
    const USER: u32 = 1;
    const KERNEL: u32 = 2;
    const WOW64: u32 = 4;
    match machine {
        I386 => USER | WOW64,
        _ if machine == native => USER | KERNEL,
        AMD64 if native == ARM64 => USER,
        _ => 0,
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsNLSDefinedString" | "NormalizeString" => 5,
        "FindStringOrdinal" => 6,
        "IsNormalizedString" => 3,
        "IdnToAscii" | "IdnToUnicode" | "IdnToNameprepUnicode" => 5,
        "RtlIdnToAscii" | "RtlIdnToUnicode" | "RtlIdnToNameprepUnicode" | "RtlNormalizeString" => 5,
        "RtlIsNormalizedString" => 4,
        "ResolveLocaleName" | "GetNLSVersionEx" => 3,
        "FindNLSStringEx" => 10,
        "FindNLSString" => 7,
        "GetCalendarInfoEx" => 7,
        "EnumCalendarInfoExEx" => 6,
        "EnumTimeFormatsEx" => 4,
        "SetThreadDescription" | "GetThreadDescription" | "GetTempPath2W" => 2,
        "IsWow64Process2" | "GetSystemWow64Directory2W" => 3,
        "GetMachineTypeAttributes" | "IsWow64GuestMachineSupported" => 2,
        "IsValidLocaleName" => 1,
        _ => return None,
    })
}

fn units(memory: &mut dyn GuestMemory, va: u64, count: i32) -> Vec<u16> {
    if count < 0 {
        crate::win32::unicode::read_wstr_at(memory, va)
    } else {
        memory
            .read_bytes_at(va, count as usize * 2)
            .unwrap_or_default()
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    }
}

fn fold(unit: u16) -> u16 {
    char::from_u32(unit as u32).map(|c| c.to_lowercase().next().unwrap_or(c) as u32 as u16).unwrap_or(unit)
}

/// Where `value` is in `source`: its first (or last) place, or one at the
/// start or end only; with the length found.
pub fn find(source: &[u16], value: &[u16], flags: u32, ignore_case: bool) -> Option<usize> {
    let same = |a: &[u16], b: &[u16]| a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| if ignore_case { fold(x) == fold(y) } else { x == y });
    if value.len() > source.len() {
        return None;
    }
    let last = source.len() - value.len();
    if flags & FIND_STARTSWITH != 0 {
        return same(&source[..value.len()], value).then_some(0);
    }
    if flags & FIND_ENDSWITH != 0 {
        return same(&source[last..], value).then_some(last);
    }
    if flags & FIND_FROMEND != 0 {
        (0..=last).rev().find(|&i| same(&source[i..i + value.len()], value))
    } else {
        (0..=last).find(|&i| same(&source[i..i + value.len()], value))
    }
}

/// The LOCALE_* value a CAL_* type of the Gregorian calendar is.
fn locale_type(caltype: u32) -> Option<u32> {
    Some(match caltype {
        5 => 0x1F,                   // CAL_SSHORTDATE: LOCALE_SSHORTDATE
        6 => 0x20,                   // CAL_SLONGDATE
        7..=13 => 0x2A + caltype - 7, // CAL_SDAYNAME1..7 (Monday first)
        14..=20 => 0x31 + caltype - 14,
        21..=32 => 0x38 + caltype - 21, // CAL_SMONTHNAME1..12
        34..=45 => 0x44 + caltype - 34,
        47 => 0x1006, // CAL_SYEARMONTH
        49..=55 => 0x60 + caltype - 49,
        56 => 0x78, // CAL_SMONTHDAY
        _ => return None,
    })
}

/// A Gregorian calendar value of `lcid` as text (CAL_* type), or None.
pub(super) fn locale_calendar_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, lcid: u32, caltype: u32) -> Option<String> {
    match caltype & !CAL_RETURN_NUMBER {
        1 => Some("1".into()),                 // CAL_ICALINTVALUE
        2 => Some("Gregorian Calendar".into()), // CAL_SCALNAME
        3 => Some("0".into()),                 // CAL_IYEAROFFSETRANGE
        4 => Some("A.D.".into()),              // CAL_SERASTRING
        57 => Some("AD".into()),               // CAL_SABBERASTRING
        33 | 46 => Some(String::new()),        // the 13th month
        48 => Some("2049".into()),             // CAL_ITWODIGITYEARMAX
        other => {
            let lctype = locale_type(other)?;
            // The locale's text, through a scratch buffer.
            let scratch = ctx.shared.borrow_mut().heap.alloc(256 * 2).unwrap_or(0);
            let length = crate::win32::modern::get_locale_info(ctx, memory, lcid, lctype, scratch.into(), 256, true);
            let text = (length > 0).then(|| String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, scratch)));
            ctx.shared.borrow_mut().heap.free(scratch);
            text
        }
    }
}

/// A guest copy of `text`, terminated (freed by the caller).
fn guest_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let va = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2).unwrap_or(0);
    crate::win32::unicode::write_wide(memory, va, &units, true);
    va
}

/// Whether `name` is a locale's for Windows (case does not matter; ""
/// is the invariant locale): one it has data for, or any name shaped like
/// a locale's (`locales`, #2298).
pub fn is_valid_locale_name(name: &str) -> bool {
    super::locales::is_valid_name(name)
}

/// A locale's name as Windows spells it (`zh-hans` is `zh-Hans`), if
/// Windows has data for it; not the invariant locale's "".
pub fn known_locale_name(name: &str) -> Option<&'static str> {
    super::locales::by_name(name).map(|row| row.name).filter(|name| !name.is_empty())
}

/// Copy `text` out as a W function does: the length with the terminator,
/// the length needed when there is no room, 0 when it does not fit.
/// `buffer` whole (#1963).
fn give_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str, buffer: u64, capacity: u32) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let needed = units.len() as u32 + 1;
    if capacity == 0 {
        return needed as u64;
    }
    if buffer == 0 || capacity < needed {
        return fail(ctx, 122);
    }
    crate::win32::unicode::write_wide_at(memory, buffer, &units, true);
    needed as u64
}

/// What SetThreadDescription and GetThreadDescription answer when they
/// work: HRESULT_FROM_NT(STATUS_SUCCESS), not S_OK.
const DESCRIBED: u64 = 0x1000_0000;
/// The longest description a thread takes, in UTF-16 units.
const MAX_DESCRIPTION: usize = 32766;

/// Resolve a thread handle for SetThreadDescription / GetThreadDescription,
/// checking handle validity, object type and `right` (returning an NT-backed
/// HRESULT on failure without touching GetLastError).
fn thread_for_description(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    raw_handle: u64,
    right: u32,
) -> Result<crate::win32::sync::ThreadOf, u64> {
    let Some(raw) = crate::win32::no_handle::narrow(raw_handle) else {
        return Err(0xD000_0008); // HRESULT_FROM_NT(STATUS_INVALID_HANDLE)
    };
    if raw >= crate::win32::kobj::FIRST_HANDLE && raw < 0xFFFF_FFF0 {
        crate::win32::ipc::adopt_files(ctx, &[u64::from(raw)]);
    }
    let handle = crate::win32::no_handle::untag(ctx, raw);
    if crate::win32::no_handle::is_no_handle(ctx, handle) {
        return Err(0xD000_0008); // HRESULT_FROM_NT(STATUS_INVALID_HANDLE)
    }
    let Some(thread) = crate::win32::sync::thread_of(ctx, memory, handle) else {
        return Err(0xD000_0024); // HRESULT_FROM_NT(STATUS_OBJECT_TYPE_MISMATCH)
    };
    if handle != 0xFFFF_FFFE && crate::win32::sync::access::denies(ctx, handle, right) {
        return Err(0xD000_0022); // HRESULT_FROM_NT(STATUS_ACCESS_DENIED)
    }
    Ok(thread)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    // A pointer argument whole: a 64-bit program's may be above 4 GiB
    // (#1963).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        // (locale, flags, source, source length, value, value length,
        // &found length, version, reserved, sort handle) and FindNLSString
        // (LCID, flags, source, length, value, length, &found length): the
        // first (or last) place where a stretch of the source compares
        // equal to the value in Windows' linguistic order with the flags
        // (#700): -1 when none, and with ERROR_INVALID_PARAMETER for a NULL
        // or empty string.
        "FindNLSStringEx" | "FindNLSString" => {
            let flags = p(1);
            let (source_len, value_len) = (p(3) as i32, p(5) as i32);
            if w(2) == 0 || source_len == 0 || source_len < -1 || w(4) == 0 || value_len == 0 || value_len < -1 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return Some(u32::MAX as u64);
            }
            let source = units(memory, w(2), source_len);
            let value = units(memory, w(4), value_len);
            // The locale's order (#1650): a name, or FindNLSString's LCID.
            let lcid = match (name, a[0]) {
                ("FindNLSString", lcid) => lcid as u32,
                (_, 0) => 0x409,
                (_, va) => crate::win32::collate::tailor::lcid_of_name(&String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))),
            };
            let tailoring = crate::win32::collate::tailor::of_lcid(lcid);
            match crate::win32::collate::nls::find_in(&source, &value, flags, tailoring) {
                Some((at, length)) => {
                    if w(6) != 0 {
                        let _ = memory.write_u32_at(w(6), length as u32);
                    }
                    at as u64
                }
                None => u32::MAX as u64, // -1
            }
        }
        "FindStringOrdinal" => {
            // (flags, source, length, value, length, ignore case)
            let source = units(memory, w(1), p(2) as i32);
            let value = units(memory, w(3), p(4) as i32);
            find(&source, &value, p(0), p(5) != 0).map_or(u32::MAX as u64, |at| at as u64)
        }
        "IsNLSDefinedString" => 1,
        "NormalizeString" => normalizing::normalize_string(ctx, memory, a),
        "IsNormalizedString" => normalizing::is_normalized_string(ctx, memory, a),
        "IdnToAscii" | "IdnToUnicode" | "IdnToNameprepUnicode" => idn::win32(ctx, memory, name, a),
        "RtlIdnToAscii" | "RtlIdnToUnicode" | "RtlIdnToNameprepUnicode" => idn::native(memory, name, a),
        "RtlNormalizeString" => normalizing::rtl_normalize(memory, a),
        "RtlIsNormalizedString" => normalizing::rtl_is_normalized(memory, a),
        "ResolveLocaleName" => {
            // (name, buffer, length): the specific locale of the longest
            // start of the name Windows knows (`locales`, #2298).
            super::locales::resolve_locale_name(ctx, memory, w(0), w(1), p(2))
        }
        "IsValidLocaleName" => {
            // (name): one of the locales Windows knows, by name in any
            // case; "" is the invariant locale. The last error stays.
            if w(0) == 0 {
                return Some(0);
            }
            let name = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, w(0)));
            u64::from(is_valid_locale_name(&name))
        }
        "GetNLSVersionEx" => {
            // (function, locale, NLSVERSIONINFOEX): its size stays, the
            // versions are 0 (data that never changes).
            let size = memory.read_u32_at(w(2)).unwrap_or(0);
            if size < 32 {
                return Some(fail(ctx, 122));
            }
            // Only the structure's own 28 bytes after its size: the size
            // is the program's, and may be anything (#348).
            let _ = memory.write_bytes_at(w(2) + 4, &[0u8; 28]);
            1
        }
        "GetCalendarInfoEx" => {
            // (locale, calendar, reserved, type, buffer, length, &number)
            if p(1) != CAL_GREGORIAN {
                return Some(fail(ctx, 87));
            }
            let lcid = if w(0) == 0 {
                crate::win32::modern::LOCALE_USER_DEFAULT
            } else {
                let locale = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, w(0)));
                super::calendar::lcid_of_name(&locale)
            };
            let caltype = p(3);
            let Some(text) = locale_calendar_text(ctx, memory, lcid, caltype) else {
                return Some(fail(ctx, 1004)); // ERROR_INVALID_FLAGS
            };
            if caltype & CAL_RETURN_NUMBER != 0 {
                let _ = memory.write_u32_at(w(6), text.parse().unwrap_or(0));
                return Some(2);
            }
            give_text(ctx, memory, &text, w(4), p(5))
        }
        "EnumCalendarInfoExEx" => {
            // (callback, locale, calendar, reserved, type, lparam): as
            // EnumCalendarInfo (`calendar`), the locale by name. The
            // callback is (text, calendar, reserved, lparam).
            let locale = if w(1) == 0 { String::new() } else { String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, w(1))) };
            let lcid = super::calendar::lcid_of_name(&locale);
            super::calendar::enumerate(ctx, memory, super::calendar::Callback::ExEx(a[0], a[5]), lcid, p(2), p(4))
        }
        "EnumTimeFormatsEx" => {
            // (callback, locale, flags, lparam): TIME_NOSECONDS (2) asks
            // for the short format.
            let format = if p(2) & 2 != 0 { "h:mm tt" } else { "h:mm:ss tt" };
            let va = guest_text(ctx, memory, format);
            memory.call_guest_at(a[0], &[va as u64, a[3]]);
            ctx.shared.borrow_mut().heap.free(va);
            1
        }
        // Threads' descriptions are for debuggers: OTW's logs name the
        // threads with them, and GetThreadDescription hands back a
        // LocalAlloc'd UTF-16 copy (#2122). Both answer an HRESULT made of
        // the NTSTATUS, a success too (`rev2806.c threaddesc`).
        "SetThreadDescription" => {
            // THREAD_SET_LIMITED_INFORMATION (0x400).
            let thread = match thread_for_description(ctx, memory, w(0), 0x400) {
                Ok(thread) => thread,
                Err(hr) => return Some(hr),
            };
            let units = if w(1) == 0 {
                Vec::new()
            } else {
                crate::win32::unicode::read_wstr_at(memory, w(1))
            };
            // (Its bytes with the NUL are counted in 16 bits.)
            if units.len() > MAX_DESCRIPTION {
                return Some(0xD000_0106); // HRESULT_FROM_NT(STATUS_NAME_TOO_LONG)
            }
            crate::win32::sync::set_thread_description(thread.pid, thread.id, units);
            DESCRIBED
        }
        "GetThreadDescription" => {
            if w(1) == 0 {
                return Some(0xD000_0005); // HRESULT_FROM_NT(STATUS_ACCESS_VIOLATION)
            }
            let right = crate::win32::sync::access::THREAD_QUERY_LIMITED_INFORMATION;
            let thread = match thread_for_description(ctx, memory, w(0), right) {
                Ok(thread) => thread,
                Err(hr) => {
                    let _ = memory.write_ptr_at(w(1), 0);
                    return Some(hr);
                }
            };
            let units = crate::win32::sync::thread_description(thread.pid, thread.id);
            let size = (units.len() as u32).saturating_add(1).saturating_mul(2);
            let prev_error = ctx.shared.borrow().last_error;
            let block = crate::win32::kernel32::global_alloc(ctx, memory, false, 0, size);
            ctx.shared.borrow_mut().last_error = prev_error;
            if block == 0 {
                let _ = memory.write_ptr_at(w(1), 0);
                return Some(0x8007_000E); // E_OUTOFMEMORY
            }
            crate::win32::unicode::write_wide_at(memory, u64::from(block), &units, true);
            let _ = memory.write_ptr_at(w(1), u64::from(block));
            DESCRIBED
        }
        // (machine, &attributes): what the machine runs a program of
        // `machine` in, as Windows answers (testdata/arch1339-windows.txt).
        "GetMachineTypeAttributes" => {
            let attributes = machine_type_attributes(ctx.shared.borrow().native_machine(), p(0) as u16);
            let _ = memory.write_u32_at(w(1), attributes);
            0 // S_OK
        }
        // (machine, &supported): only x86 runs under WOW64, on x64 and
        // ARM64 machines alike (testdata/arch1339-windows.txt).
        "IsWow64GuestMachineSupported" => {
            let _ = memory.write_u32_at(w(1), u32::from(p(0) as u16 == crate::kernel::pe::IMAGE_FILE_MACHINE_I386));
            0 // S_OK
        }
        // (buffer, size, machine): SysWOW64 for x86, SysArm32 for 32-bit
        // ARM; another machine fails with ERROR_BAD_ARGUMENTS
        // (testdata/arch1339-windows.txt). As GetSystemWow64DirectoryW:
        // the size needed (with its NUL) when the buffer is too small.
        "GetSystemWow64Directory2W" => {
            let folder = match p(2) as u16 {
                crate::kernel::pe::IMAGE_FILE_MACHINE_I386 => crate::win32::crt::SYSWOW64,
                0x01C4 => SYSARM32,
                _ => {
                    super::set_error(ctx, 160);
                    return Some(0);
                }
            };
            let path: Vec<u16> = folder.encode_utf16().collect();
            if (p(1) as usize) <= path.len() {
                return Some(path.len() as u64 + 1);
            }
            crate::win32::unicode::write_wide_at(memory, w(0), &path, true);
            path.len() as u64
        }
        // (The buffer whole: GetTempPathW carries it, #2066.)
        "GetTempPath2W" => crate::win32::x64::as_call(ctx, &[w(0), w(1)], || {
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("GetTempPathW".into()), &[p(0), p(1)], 0) // guard: values (whole in the scope)
        })
        .map_or(0, |o| o.value as u64),
        "IsWow64Process2" => {
            // (process, &process machine, &native machine) on an x64
            // machine: a 64-bit process is not under WOW64 (UNKNOWN); a
            // 32-bit one is (I386), as IsWow64Process says (#166: NSIS's
            // RunningX64 asks this first, where it is there).
            let wow64 = { let shared = ctx.shared.borrow(); !shared.x64 && shared.needs_nt };
            let process_machine: u16 = if wow64 { 0x014C } else { 0 };
            let _ = memory.write_bytes_at(w(1), &process_machine.to_le_bytes());
            if w(2) != 0 {
                // The machine's: ARM64 on the aarch64 kernel, to an x86
                // program too, as Windows on ARM answers (#1339).
                let native_machine = if memory.is_arm64() {
                    crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
                } else {
                    ctx.shared.borrow().native_machine()
                };
                let _ = memory.write_bytes_at(w(2), &native_machine.to_le_bytes());
            }
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
mod description_tests;
#[cfg(test)]
mod high_tests;
mod idn;
mod normalizing;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::super::testing::{call, read_wide, wide, x64};
    use super::*;

    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn finding_strings_from_either_end_and_without_case() {
        let s = w("Hello hello");
        assert_eq!(find(&s, &w("hello"), 0, false), Some(6));
        assert_eq!(find(&s, &w("hello"), 0, true), Some(0));
        assert_eq!(find(&s, &w("HELLO"), FIND_FROMEND, true), Some(6));
        assert_eq!(find(&s, &w("Hello"), FIND_STARTSWITH, false), Some(0));
        assert_eq!(find(&s, &w("Hello"), FIND_ENDSWITH, false), None);
        assert_eq!(find(&s, &w("llo"), FIND_ENDSWITH, false), Some(8));
        assert_eq!(find(&w("ab"), &w("abc"), 0, false), None);
    }

    #[test]
    fn find_nls_string_reports_where_and_how_long() {
        // .NET's IndexOf without ICU: FindNLSStringEx with
        // FIND_FROMSTART | LINGUISTIC_IGNORECASE.
        let (ctx, mut m) = x64();
        let _ = m.write_bytes(0x100, &wide("Program Files"));
        let _ = m.write_bytes(0x200, &wide("FILES"));
        let at = call(&ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0010, 0x100, u32::MAX as u64, 0x200, 5, 0x300, 0, 0, 0]);
        assert_eq!(at, 8);
        assert_eq!(m.read_u32(0x300), Some(5));
        let missing = call(&ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, 0x100, u32::MAX as u64, 0x200, 5, 0x300, 0, 0, 0]);
        assert_eq!(missing as u32, u32::MAX, "case matters without the flag");
    }

    #[test]
    fn the_gregorian_calendar_has_names_and_numbers() {
        let (ctx, mut m) = x64();
        assert_eq!(call(&ctx, &mut m, "GetCalendarInfoEx", &[0, 1, 0, 21, 0x400, 64, 0]), 8);
        assert_eq!(read_wide(&mut m, 0x400), "January");
        assert_eq!(call(&ctx, &mut m, "GetCalendarInfoEx", &[0, 1, 0, 7, 0x400, 64, 0]), 7);
        assert_eq!(read_wide(&mut m, 0x400), "Monday", "day 1 is Monday");
        assert_eq!(call(&ctx, &mut m, "GetCalendarInfoEx", &[0, 1, 0, 48 | CAL_RETURN_NUMBER as u64, 0, 0, 0x500]), 2);
        assert_eq!(m.read_u32(0x500), Some(2049));
        assert_eq!(call(&ctx, &mut m, "GetCalendarInfoEx", &[0, 1, 0, 33, 0x400, 64, 0]), 1, "no 13th month");
    }

    #[test]
    fn locale_names_windows_knows_are_valid() {
        for name in ["en-US", "en", "EN-us", "de-DE", "pl-PL", "zh-CN", "zh-TW", "zh-Hans", "zh-Hant-HK", "sr-Latn-RS", "ca-ES-valencia", "es-419", "de-DE_phoneb", "qps-ploc", ""] {
            assert!(is_valid_locale_name(name), "{name:?}");
        }
        // (Names shaped like a locale's are valid too, #2298: `locales`.)
        for name in ["english", "en-", "-US", "root", "en-US "] {
            assert!(!is_valid_locale_name(name), "{name:?}");
        }
    }

    #[test]
    fn is_valid_locale_name_answers_without_touching_the_last_error() {
        let (ctx, mut m) = x64();
        ctx.shared.borrow_mut().last_error = 1234;
        let _ = m.write_bytes(0x100, &wide("fr-CA"));
        assert_eq!(call(&ctx, &mut m, "IsValidLocaleName", &[0x100]), 1);
        let _ = m.write_bytes(0x100, &wide("fr CA"));
        assert_eq!(call(&ctx, &mut m, "IsValidLocaleName", &[0x100]), 0);
        assert_eq!(call(&ctx, &mut m, "IsValidLocaleName", &[0]), 0, "no name");
        assert_eq!(ctx.shared.borrow().last_error, 1234);
    }

    #[test]
    fn locale_names_resolve_and_text_stays_as_it_is() {
        let (ctx, mut m) = x64();
        let _ = m.write_bytes(0x100, &wide("en-US"));
        assert_eq!(call(&ctx, &mut m, "ResolveLocaleName", &[0x100, 0x200, 85]), 6);
        assert_eq!(read_wide(&mut m, 0x200), "en-US");
        let _ = m.write_bytes(0x300, &wide("café"));
        assert_eq!(call(&ctx, &mut m, "NormalizeString", &[1, 0x300, u32::MAX as u64, 0, 0]), 15);
        assert_eq!(call(&ctx, &mut m, "NormalizeString", &[1, 0x300, u32::MAX as u64, 0x400, 5]), 5);
        assert_eq!(read_wide(&mut m, 0x400), "café");
    }

    #[test]
    fn an_enumeration_callback_above_4_gib_is_called_at_its_whole_address() {
        // #271: it was called at the low 32 bits of its address.
        use super::super::testing::{Calls, HIGH};
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        assert_eq!(super::call(&ctx, &mut memory, "EnumTimeFormatsEx", &[HIGH, 0, 2, 0x1_0000_0042]), Some(1));
        assert_eq!(memory.calls.len(), 1);
        assert_eq!(memory.calls[0].0, HIGH);
        assert_eq!(memory.calls[0].1[1], 0x1_0000_0042);
    }

    #[test]
    fn thread_description_checks_handles_and_access_rights() {
        use crate::win32::sync::access::{self, Kind, THREAD_QUERY_LIMITED_INFORMATION};
        let (ctx, mut m) = x64();
        ctx.shared.borrow_mut().last_error = 4321;
        let _ = m.write_bytes(0x100, &wide("worker-thread"));

        // Invalid handles (NULL, high garbage, closed) -> HRESULT_FROM_NT(STATUS_INVALID_HANDLE).
        for bad in [0u64, 0x1_FFFF_FFFE, 0x1234] {
            assert_eq!(call(&ctx, &mut m, "SetThreadDescription", &[bad, 0x100]), 0xD000_0008, "{bad:#x}");
            let _ = m.write_u64(0x200, 0xDEAD_BEEF);
            assert_eq!(call(&ctx, &mut m, "GetThreadDescription", &[bad, 0x200]), 0xD000_0008, "{bad:#x}");
            assert_eq!(m.read_u64(0x200), Some(0), "{bad:#x}");
        }

        // NULL out-pointer -> HRESULT_FROM_NT(STATUS_ACCESS_VIOLATION).
        assert_eq!(call(&ctx, &mut m, "GetThreadDescription", &[0xFFFF_FFFF_FFFF_FFFE, 0]), 0xD000_0005);

        // Wrong object type (process pseudo-handle) -> HRESULT_FROM_NT(STATUS_OBJECT_TYPE_MISMATCH).
        assert_eq!(call(&ctx, &mut m, "SetThreadDescription", &[u64::MAX, 0x100]), 0xD000_0024);
        assert_eq!(call(&ctx, &mut m, "GetThreadDescription", &[u64::MAX, 0x200]), 0xD000_0024);

        // Restricted thread handles enforce THREAD_SET_LIMITED_INFORMATION (0x400)
        // and THREAD_QUERY_LIMITED_INFORMATION (0x800).
        let set_only = crate::win32::sync::new_thread_handle(&ctx, 0x7_2124);
        let query_only = crate::win32::sync::new_thread_handle(&ctx, 0x7_2124);
        ctx.shared.borrow_mut().last_error = 4321;
        access::set_of(&ctx, Kind::Thread, set_only, 0x400);
        access::set_of(&ctx, Kind::Thread, query_only, THREAD_QUERY_LIMITED_INFORMATION);

        assert_eq!(call(&ctx, &mut m, "SetThreadDescription", &[u64::from(query_only), 0x100]), 0xD000_0022);
        assert_eq!(call(&ctx, &mut m, "GetThreadDescription", &[u64::from(set_only), 0x200]), 0xD000_0022);

        // Tagged low bits (#1383) on valid handles work with the right access.
        assert_eq!(call(&ctx, &mut m, "SetThreadDescription", &[u64::from(set_only | 1), 0x100]), DESCRIBED);
        assert_eq!(call(&ctx, &mut m, "GetThreadDescription", &[u64::from(query_only | 2), 0x200]), DESCRIBED);
        let ptr = m.read_u64(0x200).unwrap();
        assert_eq!(read_wide(&mut m, ptr as u32), "worker-thread");
        assert_eq!(ctx.shared.borrow().last_error, 4321, "HRESULT calls leave GetLastError untouched");

        // Closed handle fails with STATUS_INVALID_HANDLE.
        assert!(crate::win32::sync::close(&ctx, query_only));
        assert_eq!(call(&ctx, &mut m, "GetThreadDescription", &[u64::from(query_only), 0x200]), 0xD000_0008);
    }
}
