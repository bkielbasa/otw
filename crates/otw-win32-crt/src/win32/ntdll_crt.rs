//! The C runtime functions NTDLL exports (#2255, #2489): `atoi`, `_itow`,
//! `qsort`, `_snprintf`, `wcslen`, ... A program that keeps off the C
//! runtime DLLs (a native program, a loader stub, a driver's user-mode
//! half) imports them from NTDLL or looks them up there with
//! GetProcAddress.
//!
//! NTDLL has code of its own for them (`ntcrt2489.c` on Windows,
//! testdata/ntcrt2489-windows.txt). Most answer as MSVCRT's functions of
//! the same names do, and run those here, but for what NTDLL has not got:
//!
//! - no locale (`ucrt::as_ntdll`), so its character functions, its
//!   comparisons without regard to case and its changes of case are its
//!   own ([`chars`], [`compare`], [`casing`]);
//! - an `errno` of its own (`_errno`), which only a number that does not
//!   fit ([`numbers`]) and the maths functions ([`maths`]) set; a refused
//!   argument sets none;
//! - no floating point in its printf and scanf functions, which are its
//!   own too (`ucrt::ntdll_text`).
//!
//! Only the names Windows' NTDLL really exports (its export table,
//! `scripts/api-inventory/exports/*/ntdll.dll.txt`) and OTW has: NTDLL has
//! no `fopen` or `malloc`, and a lookup of one must fail. (`memcpy`,
//! `memset`, `memmove`, `memcmp` and the others NTDLL had before are where
//! they were: `nt`, `x86`.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::Native;
use crate::win32::ucrt::ntdll_text::{Form, Place};
use crate::win32::{msvcrt, msvcrt64, ucrt, ApiContext, ApiOutcome, GuestMemory, ImportName};

mod casing;
mod chars;
mod compare;
mod maths;
mod numbers;

/// NTDLL's C runtime exports OTW has in both widths, sorted.
const NAMES: &[&str] = &[
    "__isascii", "__iscsym", "__iscsymf", "__toascii", "_atoi64", "_errno", "_i64toa", "_i64toa_s", "_i64tow",
    "_i64tow_s", "_itoa", "_itoa_s", "_itow", "_itow_s", "_lfind", "_ltoa", "_ltoa_s", "_ltow", "_ltow_s",
    "_makepath_s", "_memccpy", "_memicmp", "_snprintf", "_snprintf_s", "_snscanf_s", "_snwprintf", "_snwprintf_s",
    "_snwscanf_s", "_splitpath", "_splitpath_s", "_strcmpi", "_stricmp", "_strlwr", "_strlwr_s", "_strnicmp",
    "_strnset_s", "_strset_s", "_strupr", "_strupr_s", "_swprintf", "_ui64toa", "_ui64toa_s", "_ui64tow",
    "_ui64tow_s", "_ultoa", "_ultoa_s", "_ultow", "_ultow_s", "_vscprintf", "_vscwprintf", "_vsnprintf",
    "_vsnprintf_s", "_vsnwprintf", "_vsnwprintf_s", "_vswprintf", "_wcsicmp", "_wcslwr", "_wcslwr_s", "_wcsnicmp",
    "_wcsnset_s", "_wcsset_s", "_wcstoi64", "_wcstoui64", "_wcsupr", "_wcsupr_s", "_wmakepath_s", "_wsplitpath_s",
    "_wtoi", "_wtoi64", "_wtol", "abs", "atan", "atan2", "atoi", "atol", "bsearch", "bsearch_s", "ceil", "cos",
    "fabs", "floor", "isalnum", "isalpha", "iscntrl", "isdigit", "isgraph", "islower", "isprint", "ispunct",
    "isspace", "isupper", "iswalnum", "iswalpha", "iswascii", "iswctype", "iswdigit", "iswgraph", "iswlower",
    "iswprint", "iswspace", "iswxdigit", "isxdigit", "labs", "log", "mbstowcs", "memchr", "memcpy_s", "memmove_s",
    "pow", "qsort", "qsort_s", "sin", "sprintf", "sprintf_s", "sqrt", "sscanf", "sscanf_s", "strcat", "strcat_s",
    "strchr", "strcmp", "strcpy", "strcpy_s", "strcspn", "strlen", "strncat", "strncat_s", "strncmp", "strncpy",
    "strncpy_s", "strnlen", "strpbrk", "strrchr", "strspn", "strstr", "strtok_s", "strtol", "strtoul", "swprintf",
    "swprintf_s", "swscanf_s", "tan", "tolower", "toupper", "towlower", "towupper", "vsprintf", "vsprintf_s",
    "vswprintf_s", "wcscat", "wcscat_s", "wcschr", "wcscmp", "wcscpy", "wcscpy_s", "wcscspn", "wcslen", "wcsncat",
    "wcsncat_s", "wcsncmp", "wcsncpy", "wcsncpy_s", "wcsnlen", "wcspbrk", "wcsrchr", "wcsspn", "wcsstr", "wcstok_s",
    "wcstol", "wcstombs", "wcstoul",
];

/// The ones only the 64-bit NTDLL exports.
const ONLY_X64: &[&str] = &["_setjmp", "_setjmpex", "longjmp"];

/// The ones only the 32-bit NTDLL exports: what a compiler calls by
/// itself, with its arguments on the x87 stack or in XMM registers.
const ONLY_X86: &[&str] = &[
    "_CIcos", "_CIlog", "_CIpow", "_CIsin", "_CIsqrt", "_ftol", "_ftol2", "_ftol2_sse", "_libm_sse2_cos_precise",
    "_libm_sse2_sin_precise", "_libm_sse2_sqrt_precise",
];

/// The borrowed functions a number that does not fit sets `errno`
/// (ERANGE) in.
const NUMBERS: &[&str] = &["_atoi64", "_wcstoi64", "_wcstoui64", "_wtoi64", "wcstol", "wcstoul"];

/// The functions that call the program back, and how many of their
/// arguments must not be 0 for one to.
const CALLING: &[(&str, usize)] = &[("_lfind", 5), ("bsearch", 5), ("bsearch_s", 5), ("qsort", 4), ("qsort_s", 4)];

/// Slots read after the fixed arguments of a function that takes a
/// variable number, as MSVCRT's in each width.
const VALUES_32: usize = 24;
const VALUES_64: usize = 20;

fn is_ntdll(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("ntdll.dll") || dll.eq_ignore_ascii_case("ntdll")
}

/// NTDLL's own printf or scanf function `name`.
fn formatted(name: &str) -> Option<Form> {
    use Place::{Buffer, Counted, Length, Sized, SizedMost, Text, TextCounted, TextSized};
    const FORMATTED: &[(&str, Place, bool, bool)] = &[
        // (The name, its place, whether it is wide, and takes a list.)
        ("sprintf", Buffer, false, false),
        ("vsprintf", Buffer, false, true),
        ("swprintf", Buffer, true, false),
        ("_swprintf", Buffer, true, false),
        ("_vswprintf", Buffer, true, true),
        ("_snprintf", Counted, false, false),
        ("_vsnprintf", Counted, false, true),
        ("_snwprintf", Counted, true, false),
        ("_vsnwprintf", Counted, true, true),
        ("_vscprintf", Length, false, true),
        ("_vscwprintf", Length, true, true),
        ("sprintf_s", Sized, false, false),
        ("vsprintf_s", Sized, false, true),
        ("swprintf_s", Sized, true, false),
        ("vswprintf_s", Sized, true, true),
        ("_snprintf_s", SizedMost, false, false),
        ("_vsnprintf_s", SizedMost, false, true),
        ("_snwprintf_s", SizedMost, true, false),
        ("_vsnwprintf_s", SizedMost, true, true),
        ("sscanf", Text, false, false),
        ("sscanf_s", TextSized, false, false),
        ("swscanf_s", TextSized, true, false),
        ("_snscanf_s", TextCounted, false, false),
        ("_snwscanf_s", TextCounted, true, false),
    ];
    FORMATTED.iter().find(|(own, ..)| *own == name).map(|&(_, place, wide, list)| Form { place, wide, list })
}

/// Names the 64-bit MSVCRT counts the arguments of and has no call for
/// (its export there is machine code), and [`call64`] has not either: a
/// 64-bit program's call of one could not be answered.
const UNANSWERED_64: &[&str] = &[];

/// The arguments of the ones the 64-bit MSVCRT has no call for and
/// [`call64`] answers itself.
const OWN_64: &[(&str, usize)] = &[("_itoa", 3), ("_itow", 3)];

/// The arguments of the functions NTDLL has of its own.
fn own_count(name: &str, values: usize) -> Option<usize> {
    if let Some(form) = formatted(name) {
        return Some(form.fixed() + if form.list { 1 } else { values });
    }
    chars::arg_count(name)
        .or_else(|| compare::arg_count(name))
        .or_else(|| casing::arg_count(name))
        .or_else(|| numbers::arg_count(name))
}

/// A 64-bit program's argument count of one of them.
pub fn arg_count64(name: &str) -> Option<usize> {
    own_count(name, VALUES_64)
        .or_else(|| OWN_64.iter().find(|(own, _)| *own == name).map(|&(_, count)| count))
        .or_else(|| msvcrt64::arg_count(name))
}

/// How many stack slots a 32-bit program's call of one of them reads.
pub fn arg_count32(name: &str) -> Option<usize> {
    if by_x87(name) {
        return ucrt::x86::arg_count(name);
    }
    own_count(name, VALUES_32).or_else(|| msvcrt::arg_count(name))
}

/// The call of a function NTDLL has of its own, in either width.
fn own(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if name == "_errno" {
        return Some(ucrt::ntdll_errno(ctx, memory).into());
    }
    if let Some((value, error)) = numbers::call(memory, name, a) {
        set_errno(ctx, memory, error);
        return Some(value);
    }
    let Some(form) = formatted(name) else {
        if chars::arg_count(name).is_some() {
            return chars::call(memory, name, a);
        }
        return compare::call(memory, name, a).or_else(|| casing::call(memory, name, a));
    };
    let (fixed, values) = a.split_at(form.fixed().min(a.len()));
    if form.list {
        let list = values.first().copied().unwrap_or(0);
        return Some(ucrt::ntdll_text::call(memory, form, fixed, list) as i64 as u64);
    }
    // The values as a `va_list` of the program's width.
    let slot = memory.ptr_size() as usize;
    let bytes: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes().into_iter().take(slot)).collect();
    let list = ucrt::scratch(ctx, bytes.len() as u64);
    let _ = memory.write_bytes(list, &bytes);
    let answer = ucrt::ntdll_text::call(memory, form, fixed, list.into());
    ucrt::release_scratch(ctx, list);
    Some(answer as i64 as u64)
}

/// Whether a 32-bit program's import of NTDLL's `name` is machine code
/// that takes its numbers or gives its answer on the x87 stack or in XMM
/// registers.
fn by_x87(name: &str) -> bool {
    maths::numbers(name).is_some() || ONLY_X86.contains(&name)
}

/// NTDLL's `errno` set to `error`, if there is one.
fn set_errno(ctx: &ApiContext, memory: &mut dyn GuestMemory, error: Option<u32>) {
    if let Some(error) = error {
        let at = ucrt::ntdll_errno(ctx, memory);
        let _ = memory.write_u32(at, error);
    }
}

/// Another runtime's function `run` as NTDLL's `name`: NTDLL's `errno`
/// takes what NTDLL sets, and the runtime's is left alone.
fn borrowed(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    a: &[u64],
    run: impl FnOnce(&mut dyn GuestMemory) -> Option<ApiOutcome>,
) -> Option<ApiOutcome> {
    // (While the program's own code runs the runtime's state is the
    // program's to use; such a call sets no `errno` of its own.)
    if CALLING.iter().any(|&(calling, needs)| calling == name && a.iter().take(needs).all(|&arg| arg != 0)) {
        return run(memory);
    }
    let _msvcrt = ucrt::invalid::msvcrt(ctx, memory.current_thread());
    let (outcome, error) = ucrt::as_ntdll(ctx, memory, run);
    set_errno(ctx, memory, (NUMBERS.contains(&name) && error == ucrt::ERANGE).then_some(error));
    outcome
}

/// A 32-bit program's call of one of them.
pub fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    if let Some((base, way)) = maths::function(name) {
        // (`_libm_sse2_sin_precise` alone has them in registers here.)
        let slot = |i: usize| u64::from(args.get(i).copied().unwrap_or(0));
        let mut number = |i: usize| {
            f64::from_bits(if way == maths::Way::Registers { memory.xmm(i) } else { slot(2 * i) | slot(2 * i + 1) << 32 })
        };
        let (x, y) = (number(0), number(1));
        let (value, error) = maths::value(base, x, y)?;
        set_errno(ctx, memory, error);
        if way == maths::Way::Registers {
            memory.set_xmm0(value.to_bits());
            return Some(ApiOutcome::cdecl(0));
        }
        // (For the machine code to put on the x87 stack.)
        return Some(ApiOutcome::wide(value.to_bits(), 0));
    }
    let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
    if let Some(value) = own(ctx, memory, name, &wide) {
        // cdecl: the caller removes the arguments.
        return Some(ApiOutcome::cdecl(value as u32));
    }
    borrowed(ctx, memory, name, &wide, |memory| msvcrt::call(ctx, memory, &ImportName::ByName(name.into()), args))
}

/// A 64-bit program's call of one of them.
pub fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count64(name)?;
    if maths::numbers(name).is_some() {
        let (x, y) = (f64::from_bits(memory.xmm(0)), f64::from_bits(memory.xmm(1)));
        let (value, error) = maths::value(name, x, y)?;
        set_errno(ctx, memory, error);
        memory.set_xmm0(value.to_bits());
        return Some(ApiOutcome::wide(0, count));
    }
    if let Some(value) = own(ctx, memory, name, a) {
        return Some(ApiOutcome::wide(value, count));
    }
    borrowed(ctx, memory, name, a, |memory| msvcrt_call64(ctx, memory, name, a, count))
}

/// MSVCRT's function, and `_itoa` and `_itow`, which the 64-bit MSVCRT
/// has no call for (value, buffer, radix: a negative value has a sign in
/// radix 10 only).
fn msvcrt_call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match name {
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
        _ => msvcrt64::call(ctx, memory, name, a),
    }
}

/// The machine code a 32-bit program's import of `dll!name` runs as, for
/// NTDLL's maths functions and what a compiler calls by itself: MSVCRT's,
/// but for `_ftol2_sse`, which in NTDLL gives 64 bits as `_ftol2` does.
pub fn native_x86(dll: &str, name: &str) -> Option<Native> {
    if !is_ntdll(dll) || !by_x87(name) {
        return None;
    }
    ucrt::x86::native(if name == "_ftol2_sse" { "_ftol2" } else { name })
}

/// Whether a 32-bit program's `dll!name` is one of them (and OTW has it).
pub fn serves32(dll: &str, name: &str) -> bool {
    is_ntdll(dll) && (NAMES.binary_search(&name).is_ok() || ONLY_X86.contains(&name)) && arg_count32(name).is_some()
}

/// Whether `dll!name` is one the 32-bit NTDLL alone exports.
pub fn only_x86(dll: &str, name: &str) -> bool {
    is_ntdll(dll) && ONLY_X86.contains(&name)
}

/// Whether a 64-bit program's `dll!name` is one of them (and OTW has it).
pub fn serves64(dll: &str, name: &str) -> bool {
    is_ntdll(dll) && !UNANSWERED_64.contains(&name) && (NAMES.binary_search(&name).is_ok() || ONLY_X64.contains(&name)) && arg_count64(name).is_some()
}

#[cfg(test)]
#[path = "ntdll_crt_tests.rs"]
mod tests;
