//! The C runtime functions NTDLL exports (#2255): `atoi`, `_itow`,
//! `qsort`, `_snprintf`, `wcslen`, ... A program that keeps off the C
//! runtime DLLs (a native program, a loader stub, a driver's user-mode
//! half) imports them from NTDLL or looks them up there with
//! GetProcAddress. They are the functions MSVCRT has under the same
//! names, so an import of one from NTDLL runs MSVCRT's.
//!
//! Only the names Windows' NTDLL really exports (its export table,
//! `scripts/api-inventory/exports/*/ntdll.dll.txt`) and OTW's MSVCRT has:
//! NTDLL has no `fopen` or `malloc`, and a lookup of one must fail.
//! (`memcpy`, `memset`, `memmove`, `memcmp` and the others NTDLL had
//! before are where they were: `nt`, `x86`.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// NTDLL's C runtime exports served by MSVCRT's code, sorted.
const NAMES: &[&str] = &[
    "_atoi64", "_errno", "_i64toa", "_i64tow_s", "_itoa", "_itoa_s", "_itow", "_itow_s", "_ltoa_s", "_ltow_s",
    "_makepath_s", "_memicmp", "_snprintf", "_snwprintf", "_splitpath_s", "_strcmpi", "_stricmp",
    "_strlwr", "_strnicmp", "_strupr", "_swprintf", "_ui64toa", "_ui64tow_s", "_ultow_s", "_vscprintf",
    "_vscwprintf", "_vsnprintf", "_vsnwprintf", "_vswprintf", "_wcsicmp", "_wcslwr", "_wcsnicmp", "_wcstoi64",
    "_wcstoui64", "_wcsupr", "_wcsupr_s", "_wsplitpath_s", "_wtoi", "_wtol", "abs", "atoi", "atol", "bsearch",
    "isalnum", "isalpha", "iscntrl", "isdigit", "isgraph", "islower", "isprint", "ispunct", "isspace", "isupper",
    "iswalnum", "iswalpha", "iswascii", "iswctype", "iswdigit", "iswlower", "iswspace", "isxdigit", "mbstowcs",
    "memchr", "memcpy_s", "qsort", "sprintf", "sscanf", "strcat", "strcat_s", "strchr", "strcmp", "strcpy",
    "strcpy_s", "strcspn", "strlen", "strncat", "strncat_s", "strncmp", "strncpy", "strncpy_s", "strnlen",
    "strpbrk", "strrchr", "strspn", "strstr", "strtok_s", "strtol", "strtoul", "swprintf", "tolower", "toupper",
    "towlower", "towupper", "vsprintf", "wcscat", "wcscat_s", "wcschr", "wcscmp", "wcscpy", "wcscpy_s", "wcscspn",
    "wcslen", "wcsncat", "wcsncat_s", "wcsncmp", "wcsncpy", "wcsncpy_s", "wcsnlen", "wcspbrk", "wcsrchr", "wcsspn",
    "wcsstr", "wcstok_s", "wcstol", "wcstombs", "wcstoul",
];

/// The ones only the 64-bit NTDLL exports.
const ONLY_X64: &[&str] = &["_setjmp", "_setjmpex", "longjmp"];

fn is_ntdll(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("ntdll.dll") || dll.eq_ignore_ascii_case("ntdll")
}

/// Names the 64-bit MSVCRT counts the arguments of and has no call for
/// (its export there is machine code), and [`call64`] has not either: a
/// 64-bit program's call of one could not be answered. (`_splitpath` is
/// such a name and is left out of [`NAMES`]: a lookup has no width.)
const UNANSWERED_64: &[&str] = &[];

/// The arguments of the ones the 64-bit MSVCRT has no call for and
/// [`call64`] answers itself.
const OWN_64: &[(&str, usize)] = &[("_itoa", 3), ("_itow", 3), ("_strcmpi", 2), ("_strlwr", 1), ("_strupr", 1), ("_wcsupr", 1), ("_wtol", 1)];

/// A 64-bit program's argument count of one of them.
pub fn arg_count64(name: &str) -> Option<usize> {
    OWN_64.iter().find(|(own, _)| *own == name).map(|&(_, count)| count).or_else(|| crate::win32::msvcrt64::arg_count(name))
}

/// A 64-bit program's call of one of them: MSVCRT's, and for the ones
/// the 64-bit MSVCRT has no call for the same done here, in the C locale: `_itoa` and `_itow` (value,
/// buffer, radix: a negative value has a sign in radix 10 only),
/// `_strlwr`, `_strupr` and `_wcsupr` (in place, ASCII letters),
/// `_strcmpi` (`_stricmp`) and `_wtol` (`_wtoi`).
pub fn call64(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, a: &[u64]) -> Option<crate::win32::ApiOutcome> {
    use crate::win32::{msvcrt64, ApiOutcome};
    let count = arg_count64(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match name {
        "_strcmpi" => msvcrt64::call(ctx, memory, "_stricmp", a),
        "_wtol" => msvcrt64::call(ctx, memory, "_wtoi", a),
        "_itoa" | "_itow" => {
            let radix = arg(2) as u32;
            if arg(1) != 0 && (2..=36).contains(&radix) {
                let value = arg(0) as u32;
                let negative = radix == 10 && (value as i32) < 0;
                let mut left = if negative { (value as i32).unsigned_abs() } else { value };
                let mut digits = Vec::new();
                loop {
                    digits.push(char::from_digit(left % radix, radix).unwrap_or('0') as u8);
                    left /= radix;
                    if left == 0 {
                        break;
                    }
                }
                if negative {
                    digits.push(b'-');
                }
                digits.reverse();
                digits.push(0);
                let bytes: Vec<u8> = if name == "_itow" { digits.iter().flat_map(|&d| [d, 0]).collect() } else { digits };
                let _ = memory.write_bytes_at(arg(1), &bytes);
            }
            Some(ApiOutcome::wide(arg(1), count))
        }
        "_strlwr" | "_strupr" | "_wcsupr" => {
            let size: u64 = if name == "_wcsupr" { 2 } else { 1 };
            let mut at = arg(0);
            while at != 0 {
                let Some(unit) = memory.read_bytes_at(at, size as usize) else { break };
                if unit.iter().all(|&b| b == 0) {
                    break;
                }
                if size == 1 || unit[1] == 0 {
                    let changed = if name == "_strlwr" { unit[0].to_ascii_lowercase() } else { unit[0].to_ascii_uppercase() };
                    if changed != unit[0] {
                        let _ = memory.write_bytes_at(at, &[changed]);
                    }
                }
                at += size;
            }
            Some(ApiOutcome::wide(arg(0), count))
        }
        _ => msvcrt64::call(ctx, memory, name, a),
    }
}

/// Whether a 32-bit program's `dll!name` is one of them (and the 32-bit
/// MSVCRT has it).
pub fn serves32(dll: &str, name: &str) -> bool {
    is_ntdll(dll) && NAMES.binary_search(&name).is_ok() && crate::win32::msvcrt::arg_count(name).is_some()
}

/// Whether a 64-bit program's `dll!name` is one of them (and the 64-bit
/// MSVCRT has it).
pub fn serves64(dll: &str, name: &str) -> bool {
    is_ntdll(dll) && !UNANSWERED_64.contains(&name) && (NAMES.binary_search(&name).is_ok() || ONLY_X64.contains(&name)) && arg_count64(name).is_some()
}

#[cfg(test)]
#[path = "ntdll_crt_tests.rs"]
mod tests;
