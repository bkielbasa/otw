//! MSVCRT.DLL, the C runtime of Windows itself, as 32-bit programs
//! (installers such as 7-Zip's, programs built with Visual C++ 6 or
//! MinGW) import it.
//!
//! It is put together from what OTW already has: MSVCRT20's start-up,
//! exceptions and exit (the same entry points under the same names), the
//! older C library functions (`crt`), and the Universal C Runtime (`ucrt`)
//! for the rest, whose functions take the same arguments: its streams
//! and file descriptors among them, with their text mode (#987). MSVCRT's own
//! additions are here: `__set_app_type`, `__wgetmainargs`, the printf
//! functions whose arguments follow the format on the stack, and the
//! variables it exports (`_acmdln` and others: `data_import`).
//!
//! Every function is `cdecl`: the caller removes the arguments. The UCRT's
//! floating-point functions are not offered: a 32-bit caller expects the
//! result on the x87 stack (the older C library's `atof` and `strtod` put
//! it there).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::{
        eh,
        memory::{ApiOutcome, GuestMemory},
        pe::ImportName,
        syscall::{DataImport, Native},
    },
    win32::{ucrt, ApiContext},
};

// The maths and scanf functions of 32-bit MSVCRT (#2256).
mod x86_more;
pub use x86_more::x87_native;
// The memory and string functions as machine code (#2987).
mod x86_leaf;
pub use x86_leaf::leaf_native;
// More of its variables (#2256).
mod vars;
pub(crate) use vars::get_environ;
pub(crate) use vars::fill_imported;
pub use vars::{fills_at_first_call, IMPORTED_BLOCKS};

/// Whether `dll` is MSVCRT.DLL.
pub fn is_msvcrt(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("msvcrt.dll") || dll.eq_ignore_ascii_case("msvcrt")
}

/// Stack slots read after the fixed arguments of a function that takes a
/// variable number (the caller's frame beyond them is read, not used).
const VARIADIC_SLOTS: usize = 24;

/// MSVCRT's printf functions that take their values after the format:
/// (fixed arguments, UCRT function, where the buffer, its size and the
/// format are among the fixed ones).
fn variadic(name: &str) -> Option<(usize, Printf)> {
    Some(match name {
        // (The narrow ones too, not the older C library's wsprintf-like
        // formatter: `%ls` in the C locale, floats, `%I64d`, #786.)
        "sprintf" => (2, Printf::Buffer { wide: false, counted: false }),
        "_snprintf" => (3, Printf::Buffer { wide: false, counted: true }),
        "swprintf" | "_swprintf" => (2, Printf::Buffer { wide: true, counted: false }),
        "_snwprintf" => (3, Printf::Buffer { wide: true, counted: true }),
        "wprintf" => (1, Printf::Stream { wide: true, stream: false }),
        "printf" => (1, Printf::Stream { wide: false, stream: false }),
        "fwprintf" => (2, Printf::Stream { wide: true, stream: true }),
        "fprintf" => (2, Printf::Stream { wide: false, stream: true }),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Printf {
    /// Into a buffer, with its size first when `counted`.
    Buffer { wide: bool, counted: bool },
    /// To a stream: the one given first, or standard output.
    Stream { wide: bool, stream: bool },
}

/// MSVCRT's `va_list` printf functions with the arguments in a list
/// already: (fixed arguments, wide, counted).
fn listed(name: &str) -> Option<(bool, bool)> {
    Some(match name {
        "vswprintf" => (true, false),
        "_vsnwprintf" => (true, true),
        "vsprintf" => (false, false),
        "_vsnprintf" => (false, true),
        _ => return None,
    })
}

/// Functions of MSVCRT's own besides those of MSVCRT20, the C library and
/// the UCRT.
fn own_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        // (`vars::pointed`, #2256.)
        "__p__osver" | "__p__winver" | "__p__winmajor" | "__p__winminor" | "__p__mbctype" | "__p__iob" | "__p__tzname"
        | "__p__pctype" | "__p__pwctype" | "__p__mbcasemap" | "__p__fileinfo" | "__p__amblksiz" => 0,
        "__p__wcmdln" | "__p___initenv" | "__p___winitenv" | "_crt_debugger_hook" | "__lconv_init"
        | "_endthread" | "__iob_func" | "__p__timezone" | "__p__daylight" | "__p__dstbias"
        | "_get_current_locale" | "_Gettnames" => 0,
        "_get_environ" | "_get_wenviron" | "tmpnam" | "_wtmpnam" => 1,
        "wcstok" => 2,
        "__STRINGTOLD" => 4,
        "__set_app_type" | "_amsg_exit" | "_lock" | "_unlock" | "_wcsupr" | "_wtol" => 1,
        "wcsstr" | "wcschr" | "wcsrchr" | "wcscat" | "wcsspn" | "wcscspn" => 2,
        "_itow" | "_beginthread" => 3,
        "_endthreadex" => 1,
        "_beginthreadex" => 6,
        "__wgetmainargs" => 5,
        "vswprintf" | "vsprintf" => 3,
        "vprintf" | "vwprintf" => 2,
        "vfprintf" | "vfwprintf" => 3,
        "_create_locale" | "_wcreate_locale" | "setlocale" | "_wsetlocale" => 2,
        "_get_fmode" => 1,
        "_setmode" => 2,
        "_vsnwprintf" | "_vsnprintf" => 4,
        _ => return None,
    })
}

/// Functions the UCRT has that a 32-bit caller cannot use: their
/// floating-point arguments or result are in XMM registers there.
fn floating_point(name: &str) -> bool {
    matches!(
        name,
        "atof" | "strtod" | "strtof" | "wcstod" | "wcstof" | "ldexp" | "scalbn" | "scalbnf" | "frexp" | "modf"
            | "modff" | "_difftime64" | "nan" | "nanf" | "_dtest" | "_fdtest" | "_ldtest"
    ) || ucrt::is_math(name)
}

/// The UCRT's names of MSVCRT's file-status and file-time functions: a
/// 32-bit MSVCRT's time_t is 32-bit; `_stat`, `_findfirst` take a 32-bit
/// size, their i64 forms a 64-bit one (#789). (`_stat64`, `_findfirst64`,
/// `_utime64` are the UCRT's names already.)
fn alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "_stat" => "_stat32",
        "_wstat" => "_wstat32",
        "_fstat" => "_fstat32",
        "_stati64" => "_stat32i64",
        "_wstati64" => "_wstat32i64",
        "_fstati64" => "_fstat32i64",
        "_findfirst" => "_findfirst32",
        "_wfindfirst" => "_wfindfirst32",
        "_findnext" => "_findnext32",
        "_wfindnext" => "_wfindnext32",
        "_findfirsti64" => "_findfirst32i64",
        "_wfindfirsti64" => "_wfindfirst32i64",
        "_findnexti64" => "_findnext32i64",
        "_wfindnexti64" => "_wfindnext32i64",
        "_utime" | "utime" => "_utime32",
        "_wutime" => "_wutime32",
        "_futime" => "_futime32",
        // (#2256.)
        "ctime" => "_ctime32",
        "_wctime" => "_wctime32",
        "_mkgmtime" => "_mkgmtime32",
        "_ftime" => "_ftime32",
        "difftime" => "_difftime32",
        _ => return None,
    })
}

/// The stream and descriptor functions MSVCRT takes from the UCRT, not
/// from the older C library (`crt`) whose functions MSVCRT20's are: the
/// UCRT's have a file's text mode (#942), and 32-bit MSVCRT.DLL's are the
/// same as 64-bit's (#987: Windows Server 2025, x86, crtlocale.c's
/// streams). `_fmode` (`__p__fmode`) with them: what a file opened
/// without "t" or "b" gets.
fn ucrt_stream(name: &str) -> bool {
    matches!(
        name,
        "fopen" | "fclose" | "fflush" | "clearerr" | "fseek" | "ftell" | "rewind" | "fgetpos" | "fsetpos" | "fread"
            | "fwrite" | "fgets" | "fgetc" | "fputs" | "fputc" | "_fileno" | "_fdopen" | "_open_osfhandle"
            | "_get_osfhandle" | "_isatty" | "_close" | "_read" | "_write" | "_lseek" | "__p__fmode" | "setvbuf"
            | "setbuf" | "_flushall" | "_fcloseall"
    ) || ucrt::is_mbcs(name)
        || ucrt::is_cxx(name)
}

/// The code a 32-bit program's import of one of the C++ classes' member
/// functions runs as (#2327): `this` comes in ECX (`__thiscall`).
pub fn thiscall_native(dll: &str, name: &str) -> Option<Native> {
    (is_msvcrt(dll) && ucrt::member_arg_count(name).is_some()).then_some(Native { code: ucrt::THISCALL, slow: true })
}

/// How many stack slots an MSVCRT function reads; `None` if OTW lacks it.
pub fn arg_count(name: &str) -> Option<usize> {
    // The C++ classes' member functions, `this` first (#2327).
    if let Some(count) = ucrt::member_arg_count(name) {
        return Some(count);
    }
    // The floating-point control and status (#2385), before the older C
    // library's `_controlfp`.
    if ucrt_stream(name) || ucrt::fpenv::is(name) {
        return ucrt::x86::arg_count(name);
    }
    if let Some(ucrt_name) = alias(name) {
        return ucrt::x86::arg_count(ucrt_name);
    }
    if let Some((fixed, _)) = variadic(name) {
        return Some(fixed + VARIADIC_SLOTS);
    }
    if let Some(f) = ucrt::runtime::locale_printf(name) {
        return Some(f.fixed() + if f.variadic { VARIADIC_SLOTS } else { 1 });
    }
    own_arg_count(name)
        .or_else(|| super::msvcrt20::arg_count(name))
        .or_else(|| x86_more::arg_count(name))
        // (`__uncaught_exceptions` is the UCRT's alone: a program that asks
        // GetProcAddress for it does without, #2585.)
        .or_else(|| (!floating_point(name) && name != "__uncaught_exceptions").then(|| ucrt::x86::arg_count(name)).flatten())
}

/// Call an MSVCRT function from 32-bit code.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
    let text = name.as_str()?;
    // (MSVCRT has no invalid-parameter handler, #2424.)
    let _msvcrt = ucrt::invalid::msvcrt(ctx, memory.current_thread());
    vars::fill_imported(ctx, memory);
    let wide_args: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    if ucrt::member_arg_count(text).is_some() {
        // `__thiscall`: the function removes its arguments (and `this`,
        // which the import's code put on the stack).
        return ucrt::member_call(ctx, memory, text, &wide_args);
    }
    if text == "_mbstok" {
        return mbstok(ctx, memory, args);
    }
    // (What `fread`'s own code took from the streams given, #2987.)
    ucrt::window::absorb(ctx, memory, args);
    let outcome = if let Some(length) = arg_count(text).and_then(|_| ucrt::runtime::msvcrt_length(ctx, memory, text, &wide_args)) {
        Some(ApiOutcome::cdecl(length as u32))
    } else if ucrt::fpenv::is(text) {
        ucrt::fpenv::msvcrt_call(ctx, memory, text, &wide_args)
    } else if ucrt_stream(text) {
        ucrt::x86::call(ctx, memory, text, args)
    } else if let Some(ucrt_name) = alias(text) {
        ucrt::x86::call(ctx, memory, ucrt_name, args)
    } else if let Some((fixed, kind)) = variadic(text) {
        printf(ctx, memory, kind, &args[..fixed], &args[fixed..])
    } else if let Some(f) = ucrt::runtime::locale_printf(text) {
        locale_printf(ctx, memory, f, args)
    } else if own_arg_count(text).is_some() {
        own(ctx, memory, text, args)
    } else if super::msvcrt20::arg_count(text).is_some() {
        super::msvcrt20::dispatch(ctx, memory, name, args)
    } else if x86_more::arg_count(text).is_some() {
        // The maths and scanf functions (#2256).
        x86_more::call(ctx, memory, text, args)
    } else if !floating_point(text) && ucrt::arg_count(text).is_some() {
        // Through the 32-bit convention (a 64-bit integer in two slots).
        ucrt::x86::call(ctx, memory, text, args)
    } else {
        None
    }?;
    ucrt::window::show(ctx, memory, args);
    // (`__pioinfo`, where the program reads it, #2329.)
    ucrt::sync_pioinfo(ctx, memory);
    // cdecl: the caller removes the arguments.
    Some(ApiOutcome { arg_count: 0, ..outcome })
}

/// A 32-bit MSVCRT's `_mbstok(text, delimiters)` (#2425, fp2385.c's
/// `mbstok` section, testdata/mbstok2425-windows.txt): it goes on from
/// the place `strtok` keeps, so the two take turns on one text, and it
/// reads what it is given without a look: no delimiters, or no text
/// with nothing kept yet, is an access violation (the UCRT and a 64-bit
/// MSVCRT answer NULL with EINVAL and keep a place of `_mbstok`'s own).
fn mbstok(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<ApiOutcome> {
    let (text, delimiters) = (args.first().copied().unwrap_or(0), args.get(1).copied().unwrap_or(0));
    let place = super::crt::strtok_place(ctx, memory);
    if mbstok_faults(text, delimiters, memory.read_u32(place).unwrap_or(0)) {
        // (Reading address 0; cdecl: the caller removes the arguments.)
        return Some(eh::raise(memory, eh::STATUS_ACCESS_VIOLATION, 0, &[0, 0], 0));
    }
    let outcome = ucrt::x86::call(ctx, memory, "_mbstok_s", &[text, delimiters, place])?;
    Some(ApiOutcome { arg_count: 0, ..outcome })
}

/// Whether that `_mbstok` reads through a NULL pointer.
fn mbstok_faults(text: u32, delimiters: u32, kept: u32) -> bool {
    delimiters == 0 || (text == 0 && kept == 0)
}

/// The printf functions that take a locale (#796): their values after
/// it are made into a list as `printf` makes one.
fn locale_printf(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: ucrt::runtime::LocalePrintf, args: &[u32]) -> Option<ApiOutcome> {
    let count = f.fixed().min(args.len());
    let fixed: Vec<u64> = args[..count].iter().map(|&a| u64::from(a)).collect();
    let (list, made) = if f.variadic {
        let rest = &args[count..];
        let list = ctx.shared.borrow_mut().heap.alloc(rest.len() as u32 * 4)?;
        let bytes: Vec<u8> = rest.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(list, &bytes);
        (list, Some(list))
    } else {
        (args.get(count).copied().unwrap_or(0), None)
    };
    let value = ucrt::runtime::locale_printf_call(ctx, memory, f, &fixed, list.into());
    if let Some(list) = made {
        ctx.shared.borrow_mut().heap.free(list);
    }
    Some(ApiOutcome::cdecl(value? as u32))
}

fn own(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::cdecl(value));
    if let Some(at) = vars::point(ctx, memory, name) {
        return ok(at);
    }
    match name {
        // MSVCRT's names for temporary files are in "\" and count from
        // nothing, and it alone reads a `long double` (#2328).
        "tmpnam" | "_wtmpnam" => ok(ucrt::msvcrt_tmpnam(ctx, memory, args[0].into(), name == "_wtmpnam") as u32),
        "__STRINGTOLD" => {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            ok(ucrt::stringtold(memory, &wide) as u32)
        }
        // MSVCRT knows fewer names than the UCRT (#796, #963, #2629).
        "_create_locale" | "_wcreate_locale" | "setlocale" | "_wsetlocale" => {
            let locale = (args[1] != 0).then(|| {
                if name.starts_with("_w") {
                    String::from_utf16_lossy(&read_wide(memory, args[1]))
                } else {
                    String::from_utf8_lossy(&crate::win32::read_cstr(memory, args[1])).into_owned()
                }
            });
            let sets = name.ends_with("setlocale") && args[0] <= 5;
            let takes = |locale: &str| if sets { ucrt::msvcrt_takes(ctx, memory, args[0], locale) } else { ucrt::locale::msvcrt_takes(locale) };
            if args[0] <= 5 && locale.as_deref().is_some_and(|locale| !takes(locale)) {
                return ok(0);
            }
            let outcome = ucrt::x86::call(ctx, memory, name, args)?;
            if sets {
                ucrt::msvcrt_gave(ctx, memory, args[0]);
            }
            if let (true, Some(locale)) = (name.ends_with("create_locale"), locale) {
                // What a program reads through it (#2329).
                ucrt::msvcrt_object(ctx, memory, u64::from(outcome.value), Some((args[0], locale)));
            }
            Some(outcome)
        }
        "_get_current_locale" => {
            let object = ucrt::x86::call(ctx, memory, name, args)?.value;
            ucrt::msvcrt_object(ctx, memory, u64::from(object), None);
            ok(object)
        }
        "_Gettnames" => ok(ucrt::msvcrt_gettnames(ctx, memory)),
        // MSVCRT's `_fmode` starts as 0 (the UCRT's as _O_TEXT), and its
        // `_setmode` calls UTF-8 _O_WTEXT too (#942, #987: crtlocale.c's
        // streams, x86 as x64).
        "_get_fmode" => {
            let at = ucrt::x86::call(ctx, memory, "__p__fmode", &[])?.value;
            let value = memory.read_u32(at).unwrap_or(0);
            if args[0] != 0 {
                let _ = memory.write_u32(args[0], value);
            }
            ok(0)
        }
        "_setmode" => {
            let before = ucrt::x86::call(ctx, memory, name, args)?.value;
            ok(if before == 0x4_0000 { 0x1_0000 } else { before })
        }
        "__set_app_type" | "_crt_debugger_hook" | "__lconv_init" => ok(0),
        "_lock" | "_unlock" => {
            ucrt::msvcrt_lock(ctx, memory, args[0], name == "_lock");
            ok(0)
        }
        "wcsstr" | "wcschr" | "wcsrchr" | "wcscat" | "wcsspn" | "wcscspn" | "_wcsupr" | "_wtol" | "_itow" => {
            ok(wide_string(memory, name, args))
        }
        "_amsg_exit" => {
            eprintln!("[msvcrt] run-time error R60{:02}", args[0]);
            Some(ApiOutcome { value: 0, wide: None, arg_count: 0, exit_code: Some(255) })
        }
        // The `_iob` array of the three standard streams, 32 bytes each
        // (as 64-bit MSVCRT's, `msvcrt64`).
        "__iob_func" => ok(ucrt::msvcrt_iob(ctx, memory)),
        // The zone variables' addresses, MSVCRT's own wide-token context
        // and what `_environ` holds (#2256).
        "__p__timezone" | "__p__daylight" | "__p__dstbias" => {
            ok(ucrt::call(ctx, memory, &name[3..], &[])?.wide.unwrap_or(0) as u32)
        }
        "wcstok" => ok(ucrt::wcstok_static(ctx, memory, args[0].into(), args[1].into()) as u32),
        "_get_environ" | "_get_wenviron" => ok(get_environ(ctx, memory, name, args[0].into()) as u32),
        "__p__wcmdln" => ok(wide_globals(ctx, memory).command_line),
        "__p___initenv" | "__p___winitenv" => ok(wide_globals(ctx, memory).environment),
        "__wgetmainargs" => {
            // (&argc, &wargv, &wenviron, expand wildcards, &startup info)
            let globals = wide_globals(ctx, memory);
            let _ = memory.write_u32(args[0], globals.argc);
            let _ = memory.write_u32(args[1], globals.argv);
            let _ = memory.write_u32(args[2], globals.environment_block);
            ok(0)
        }
        // Threads: the system's (the older C library has none).
        "_beginthreadex" | "_endthreadex" | "_beginthread" | "_endthread" => {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            let outcome = ucrt::call(ctx, memory, name, &wide)?;
            Some(ApiOutcome { arg_count: 0, ..outcome })
        }
        "vswprintf" | "_vsnwprintf" | "vsprintf" | "_vsnprintf" => {
            let (wide, counted) = listed(name)?;
            let (buffer, count, format, list) =
                if counted { (args[0], args[1], args[2], args[3]) } else { (args[0], i32::MAX as u32, args[1], args[2]) };
            let function = if wide { "__stdio_common_vswprintf" } else { "__stdio_common_vsprintf" };
            // Legacy: no terminating zero when it fills the buffer.
            let outcome = ucrt::call(ctx, memory, function, &[1, buffer.into(), count.into(), format.into(), 0, list.into()])?;
            ok(outcome.value)
        }
        // (format, va_list) to standard output; (stream, format, va_list).
        "vprintf" | "vwprintf" | "vfprintf" | "vfwprintf" => {
            let (file, format, list) = if name.starts_with("vf") {
                (u64::from(args[0]), args[1], args[2])
            } else {
                (ucrt::call(ctx, memory, "__acrt_iob_func", &[1])?.wide.unwrap_or(0), args[0], args[1])
            };
            let function = if name.contains('w') { "__stdio_common_vfwprintf" } else { "__stdio_common_vfprintf" };
            let outcome = ucrt::call(ctx, memory, function, &[ucrt::MSVCRT_STREAM, file, format.into(), 0, list.into()])?;
            ok(outcome.value)
        }
        _ => None,
    }
}

/// (Of any length, #2963.)
fn read_wide(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    ucrt::wstr(memory, va.into())
}

fn write_wide(memory: &mut dyn GuestMemory, va: u32, units: &[u16]) {
    let bytes: Vec<u8> = units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(va, &bytes);
}

/// The wide string functions the UCRT part lacks.
fn wide_string(memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    match name {
        "wcsstr" => {
            let (text, part) = (read_wide(memory, args[0]), read_wide(memory, args[1]));
            if part.is_empty() {
                return args[0];
            }
            text.windows(part.len()).position(|w| w == part.as_slice()).map_or(0, |i| args[0] + 2 * i as u32)
        }
        "wcschr" | "wcsrchr" => {
            let unit = args[1] as u16;
            // The terminating zero is part of the string; the text only as
            // far as the answer.
            let found = if unit == 0 {
                Some(ucrt::scan_units(memory, args[0].into(), true, usize::MAX, |_| false).0)
            } else if name == "wcschr" {
                let (at, unit) = ucrt::scan_units(memory, args[0].into(), true, usize::MAX, |u| u == unit);
                unit.map(|_| at)
            } else {
                read_wide(memory, args[0]).iter().rposition(|&u| u == unit)
            };
            found.map_or(0, |i| args[0] + 2 * i as u32)
        }
        "wcscat" => {
            let length = read_wide(memory, args[0]).len() as u32;
            let tail = read_wide(memory, args[1]);
            write_wide(memory, args[0] + 2 * length, &tail);
            args[0]
        }
        "wcsspn" | "wcscspn" => {
            let set = read_wide(memory, args[1]);
            let inside = name == "wcsspn";
            ucrt::scan_units(memory, args[0].into(), true, usize::MAX, |u| set.contains(&u) != inside).0 as u32
        }
        "_wcsupr" => {
            let text: Vec<u16> = read_wide(memory, args[0])
                .into_iter()
                .map(|u| char::from_u32(u as u32).map_or(u, |c| {
                    let mut upper = c.to_uppercase();
                    match (upper.next(), upper.next()) {
                        (Some(one), None) if (one as u32) < 0x10000 => one as u16,
                        _ => u,
                    }
                }))
                .collect();
            write_wide(memory, args[0], &text);
            args[0]
        }
        "_wtol" => {
            let text = String::from_utf16_lossy(&read_wide(memory, args[0]));
            let text = text.trim_start();
            let (negative, digits) = match text.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, text.strip_prefix('+').unwrap_or(text)),
            };
            let value = digits.chars().take_while(char::is_ascii_digit).fold(0i32, |v, c| v.wrapping_mul(10).wrapping_add(c as i32 - '0' as i32));
            (if negative { value.wrapping_neg() } else { value }) as u32
        }
        "_itow" => {
            // (value, buffer, radix): negative only in base 10.
            let radix = if (2..=36).contains(&args[2]) { args[2] } else { 10 };
            let negative = radix == 10 && (args[0] as i32) < 0;
            let mut magnitude = if negative { (args[0] as i32).unsigned_abs() } else { args[0] };
            let mut digits = Vec::new();
            loop {
                digits.push(char::from_digit(magnitude % radix, radix).unwrap() as u16);
                magnitude /= radix;
                if magnitude == 0 {
                    break;
                }
            }
            if negative {
                digits.push(b'-' as u16);
            }
            digits.reverse();
            write_wide(memory, args[1], &digits);
            args[1]
        }
        _ => 0,
    }
}

/// `printf`, `swprintf` and the like: their values after the format are
/// made into a list as `va_list` is in 32-bit code (one slot each, two
/// for a `double`).
fn printf(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Printf, fixed: &[u32], rest: &[u32]) -> Option<ApiOutcome> {
    let list = ctx.shared.borrow_mut().heap.alloc(rest.len() as u32 * 4)?;
    let bytes: Vec<u8> = rest.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(list, &bytes);
    let call = |memory: &mut dyn GuestMemory, function: &str, args: &[u64]| ucrt::call(ctx, memory, function, args);
    let outcome = match kind {
        Printf::Buffer { wide, counted } => {
            let (buffer, count, format) = if counted { (fixed[0], fixed[1], fixed[2]) } else { (fixed[0], i32::MAX as u32, fixed[1]) };
            let function = if wide { "__stdio_common_vswprintf" } else { "__stdio_common_vsprintf" };
            call(memory, function, &[1, buffer.into(), count.into(), format.into(), 0, list.into()])
        }
        Printf::Stream { wide, stream } => {
            let (file, format) = if stream {
                (u64::from(fixed[0]), fixed[1])
            } else {
                (call(memory, "__acrt_iob_func", &[1])?.wide.unwrap_or(0), fixed[0])
            };
            let function = if wide { "__stdio_common_vfwprintf" } else { "__stdio_common_vfprintf" };
            call(memory, function, &[ucrt::MSVCRT_STREAM, file, format.into(), 0, list.into()])
        }
    };
    ctx.shared.borrow_mut().heap.free(list);
    outcome
}

/// What the wide start-up functions hand out, made once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WideGlobals {
    /// `wchar_t *_wcmdln`'s address.
    pub command_line: u32,
    /// The arguments, split as a C program has them (#756), then NULL.
    pub argv: u32,
    /// How many.
    pub argc: u32,
    /// `{ NULL }`: the environment (programs ask the system for it).
    pub environment_block: u32,
    /// The address of a pointer to it (`__winitenv`).
    pub environment: u32,
}

fn wide_globals(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> WideGlobals {
    let current = ctx.shared.borrow().msvcrt;
    if current.command_line != 0 {
        return current;
    }
    // The line whole (#726).
    let line = crate::win32::command_line_wide(ctx, memory);
    let wide = |units: &[u16]| -> Vec<u8> { units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect() };
    let globals = {
        let mut shared = ctx.shared.borrow_mut();
        let bytes = wide(&line);
        let text = shared.bump_alloc(bytes.len() as u32);
        let _ = memory.write_bytes(text, &bytes);
        let argv = argument_list(&mut shared, memory, &line, wide);
        let globals = WideGlobals {
            command_line: shared.bump_alloc(4),
            argv: argv.0,
            argc: argv.1,
            environment_block: shared.bump_alloc(4),
            environment: shared.bump_alloc(4),
        };
        let _ = memory.write_u32(globals.command_line, text);
        let _ = memory.write_u32(globals.environment_block, 0);
        let _ = memory.write_u32(globals.environment, globals.environment_block);
        shared.msvcrt = globals;
        globals
    };
    globals
}

/// A 32-bit program's arguments as its C run-time splits command line
/// `line` (#756): each in the form `form` gives (its bytes with the
/// ending NUL), in a list ended by NULL. The list's address and its
/// length.
pub(crate) fn argument_list(
    shared: &mut crate::win32::SharedState,
    memory: &mut dyn GuestMemory,
    line: &[u16],
    form: impl Fn(&[u16]) -> Vec<u8>,
) -> (u32, u32) {
    let arguments = crate::kernel::image::c_arguments(line);
    let pointer = memory.ptr_size();
    let list = shared.bump_alloc((arguments.len() as u32 + 1) * pointer);
    for (index, arg) in arguments.iter().enumerate() {
        let bytes = form(arg);
        let text = shared.bump_alloc(bytes.len() as u32);
        let _ = memory.write_bytes(text, &bytes);
        let _ = memory.write_ptr(list + index as u32 * pointer, u64::from(text));
    }
    let _ = memory.write_ptr(list + arguments.len() as u32 * pointer, 0);
    (list, arguments.len() as u32)
}

/// MSVCRT's helpers that are not functions with arguments on the stack but
/// machine code with a convention of their own, as Windows' MSVCRT has it.
fn machine_code(name: &str) -> Option<&'static [u8]> {
    ucrt::intrinsics::native(name).filter(|native| !native.slow).map(|native| native.code)
}

/// The address of one of MSVCRT's machine-code helpers (`machine_code`)
/// in a 32-bit process, written out on first use.
pub fn native_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> Option<u32> {
    if memory.ptr_size() != 4 || !is_msvcrt(dll) {
        return None;
    }
    let code = machine_code(name)?;
    crate::win32::native::place(ctx, memory, "MSVCRT.dll", name, crate::kernel::syscall::Native { code, slow: false }, || None)
}

/// The address of a variable MSVCRT exports (`_acmdln` and the others of
/// `data_import`), for a 32-bit program that looks it up with
/// GetProcAddress rather than importing it: a UPX-packed program (the
/// 7-Zip self-extractor of Firefox's installer) resolves its imports so.
/// Made once per process; `None` for a name that is not a variable.
pub fn variable(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    if let Some(at) = vars::variable(ctx, memory, name) {
        return Some(at);
    }
    let data = data_import(name)?;
    if memory.ptr_size() == 8 && matches!(data, DataImport::WideCommandLine | DataImport::WideArguments | DataImport::EmptyList) {
        // Their lists are the 32-bit runtime's (`wide_globals`).
        return None;
    }
    let key = format!("MSVCRT.dll!{name}");
    if let Some(&at) = ctx.shared.borrow().ucrt.native.get(&key) {
        return Some(at);
    }
    let alloc = |size: u32| ctx.shared.borrow_mut().bump_alloc(size);
    let pointer = memory.ptr_size();
    let at = if let DataImport::WideCommandLine = data {
        // Its own `wchar_t *` variable.
        wide_globals(ctx, memory).command_line
    } else {
        let value = match data {
            DataImport::Value(value) => value,
            // (`vars::variable` has answered each of them.)
            DataImport::Zeroed { .. } => return None,
            DataImport::CommandLine => ctx.command_line_va,
            DataImport::WideArguments => wide_globals(ctx, memory).argv,
            DataImport::EmptyList => wide_globals(ctx, memory).environment_block,
            DataImport::Arguments | DataImport::ArgumentCount => {
                let line = crate::win32::command_line_wide(ctx, memory);
                let narrow = |arg: &[u16]| crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, arg).into_iter().chain([0]).collect();
                let (list, count) = argument_list(&mut ctx.shared.borrow_mut(), memory, &line, narrow);
                if let DataImport::ArgumentCount = data {
                    count
                } else {
                    list
                }
            }
            DataImport::Strings(strings) => {
                let list = alloc(strings.len() as u32 * pointer);
                for (index, text) in strings.iter().enumerate() {
                    let at = alloc(text.len() as u32 + 1);
                    memory.write_bytes(at, &text.bytes().chain([0]).collect::<Vec<u8>>())?;
                    memory.write_ptr(list + index as u32 * pointer, u64::from(at))?;
                }
                list
            }
            DataImport::ProgramPath | DataImport::WideProgramPath | DataImport::WideCommandLine => {
                let line = crate::win32::command_line_text(ctx, memory);
                let program = crate::kernel::image::program_of(&line);
                let bytes: Vec<u8> = if matches!(data, DataImport::WideProgramPath) {
                    program.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
                } else {
                    crate::win32::unicode::string_to_cp(program).into_iter().chain([0]).collect()
                };
                let text = alloc(bytes.len() as u32);
                memory.write_bytes(text, &bytes)?;
                text
            }
        };
        if let DataImport::Strings(_) = data {
            // An array: the export is the list itself.
            value
        } else {
            let at = alloc(pointer);
            memory.write_ptr(at, u64::from(value))?;
            at
        }
    };
    if at == 0 {
        return None;
    }
    ctx.shared.borrow_mut().ucrt.native.insert(key, at);
    Some(at)
}

/// The variables MSVCRT exports, as the loader places them.
pub fn data_import(name: &str) -> Option<DataImport> {
    Some(match name {
        "_acmdln" => DataImport::CommandLine,
        "_wcmdln" => DataImport::WideCommandLine,
        "__argv" => DataImport::Arguments,
        "__wargv" => DataImport::WideArguments,
        "__argc" => DataImport::ArgumentCount,
        // 0: files open in the default (text) mode.
        "_fmode" | "_commode" | "_adjust_fdiv" | "__mb_cur_max" => DataImport::Value(if name == "__mb_cur_max" { 1 } else { 0 }),
        "_environ" | "_wenviron" | "__initenv" | "__winitenv" => DataImport::EmptyList,
        "_pgmptr" => DataImport::ProgramPath,
        "_wpgmptr" => DataImport::WideProgramPath,
        // The error messages, which MinGW's strerror wrappers (VLC's
        // vlc_strerror_c) index themselves for an errno below the count.
        "_sys_errlist" => DataImport::Strings(crate::win32::ucrt::ERROR_MESSAGES),
        "_sys_nerr" => DataImport::Value(crate::win32::ucrt::ERROR_MESSAGES.len() as u32),
        // What the runtime fills in at the program's first call into it
        // (`vars::fill_imported`, #2328): the system's version, the table
        // `_setmbcp` changes, and the C++ classes' vtables (#2327), each
        // with room for the pointer before it.
        "_osver" | "_winver" | "_winmajor" | "_winminor" | "_osplatform" => DataImport::Zeroed { before: 0, size: 4 },
        "_mbctype" => DataImport::Zeroed { before: 0, size: 257 },
        // The table of descriptors: 64 pointers; and one entry (#2329).
        "__pioinfo" => DataImport::Zeroed { before: 0, size: 512 },
        "__badioinfo" => DataImport::Zeroed { before: 0, size: 56 },
        _ if ucrt::exported_vtable(name).is_some() => DataImport::Zeroed { before: 8, size: 16 },
        // The streams, the zone, the tables and the locale (#2256).
        _ => DataImport::Zeroed { before: 0, size: ucrt::crtdata::size(name)? },
    })
}

#[cfg(test)]
#[path = "msvcrt/atexit2656_tests.rs"]
mod atexit2656_tests;

#[cfg(test)]
#[path = "msvcrt_iob_tests.rs"]
mod iob_tests;

#[cfg(test)]
#[path = "msvcrt/conf2256_tests.rs"]
mod conf2256_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_seven_zip_installer_imports_are_there() {
        // 7-Zip 24.09's installer (7z2409.exe) imports these.
        for name in [
            "_exit", "_XcptFilter", "__getmainargs", "_initterm", "__setusermatherr", "_adjust_fdiv",
            "__p__commode", "__p__fmode", "__set_app_type", "_except_handler3", "_controlfp", "memcpy", "memcmp",
            "memmove", "malloc", "free", "exit", "memset",
        ] {
            assert!(arg_count(name).is_some(), "{name}");
        }
        assert_eq!(data_import("_acmdln"), Some(DataImport::CommandLine));
    }

    #[test]
    fn the_seven_zip_file_manager_imports_are_there() {
        // 7-Zip 24.09's 7zFM.exe imports these.
        for name in [
            "??1type_info@@UAE@XZ", "_beginthreadex", "__CxxFrameHandler", "_CxxThrowException", "__dllonexit",
            "_onexit", "_purecall", "rand", "srand", "strcmp", "strlen", "?terminate@@YAXXZ", "wcscmp", "wcslen",
            "_endthreadex", "_beginthread", "_endthread",
            "wcsstr", "wcschr", "wcsrchr", "wcsncpy", "wcscpy", "wcscat", "_wcsicmp", "_wcsnicmp", "towupper",
        ] {
            assert!(arg_count(name).is_some(), "{name}");
        }
    }

    /// Flat memory from address 0.
    struct Flat(Vec<u8>);
    impl GuestMemory for Flat {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            4
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn current_tib(&self) -> u32 {
            0
        }
    }

    #[test]
    fn stat_and_utime_are_the_32_bit_time_forms() {
        // #789: a 32-bit MSVCRT's _stat is the UCRT's _stat32 (36 bytes,
        // st_mtime at 28), _stati64 its _stat32i64 (st_mtime at 36),
        // _utime its _utime32; a file of 1965 is -1, and 1965 is not set.
        for name in ["_stat", "_wstat", "_fstat", "_stati64", "_findfirst", "_wfindnexti64", "_utime", "_futime", "_findclose", "_stat64", "_utime64"] {
            assert_eq!(arg_count(name), Some(if name == "_findclose" { 1 } else { 2 }), "{name}");
        }
        let drive = crate::win32::crt::TestDir::drive("msvcrt32-stat").kept();
        std::fs::write(drive.join("OLD.TXT"), b"old").unwrap();
        std::fs::write(drive.join("NEW.TXT"), b"new!").unwrap();
        let (y1965, billion) = (0x0198990b3a637687u64, 116_444_736_000_000_000 + 10_000_000_000_000_000u64);
        assert!(crate::win32::kernel32::set_host_times(&drive.join("OLD.TXT"), None, Some(y1965), Some(y1965)));
        assert!(crate::win32::kernel32::set_host_times(&drive.join("NEW.TXT"), None, Some(billion), Some(billion)));
        let ctx = ApiContext::default();
        let mut m = Flat(vec![0; 0x400]);
        m.write_bytes(0x100, b"C:\\OLD.TXT\0").unwrap();
        m.write_bytes(0x140, b"C:\\NEW.TXT\0").unwrap();
        let value = |m: &mut Flat, name: &str, args: &[u32]| call(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
        assert_eq!(value(&mut m, "_stat", &[0x100, 0x200]), 0);
        assert_eq!((m.read_u32(0x200 + 20), m.read_u32(0x200 + 28)), (Some(3), Some(u32::MAX)), "size, st_mtime");
        m.write_bytes(0x200, &[0xAA; 0x40]).unwrap();
        assert_eq!(value(&mut m, "_stat", &[0x140, 0x200]), 0);
        assert_eq!(m.read_u32(0x200 + 28), Some(1_000_000_000));
        assert_eq!(m.read_u32(0x200 + 36), Some(0xAAAA_AAAA), "36 bytes written");
        assert_eq!(value(&mut m, "_stati64", &[0x100, 0x200]), 0);
        assert_eq!((m.read_u64(0x200 + 24), m.read_u32(0x200 + 36)), (Some(3), Some(u32::MAX)));
        // _utime with 1965 (a negative 32-bit time): -1, the file kept.
        m.write_bytes(0x300, &(-143_467_200i32).to_le_bytes()).unwrap();
        m.write_bytes(0x304, &(-143_467_200i32).to_le_bytes()).unwrap();
        assert_eq!(value(&mut m, "_utime", &[0x140, 0x300]), u32::MAX);
        let written = crate::win32::kernel32::metadata_times(&std::fs::metadata(drive.join("NEW.TXT")).unwrap()).2;
        assert_eq!(written, billion);
        m.write_bytes(0x304, &500_000_000i32.to_le_bytes()).unwrap();
        m.write_bytes(0x300, &500_000_000i32.to_le_bytes()).unwrap();
        assert_eq!(value(&mut m, "_utime", &[0x140, 0x300]), 0);
        assert_eq!(value(&mut m, "_stat", &[0x140, 0x200]), 0);
        assert_eq!(m.read_u32(0x200 + 28), Some(500_000_000));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    }

    fn put(memory: &mut Flat, va: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        write_wide(memory, va, &units);
    }

    fn get(memory: &mut Flat, va: u32) -> String {
        String::from_utf16_lossy(&read_wide(memory, va))
    }

    #[test]
    fn wide_string_functions() {
        let mut m = Flat(vec![0; 0x400]);
        put(&mut m, 0x100, "C:\\Program Files\\7-Zip");
        put(&mut m, 0x200, "Files");
        assert_eq!(wide_string(&mut m, "wcsstr", &[0x100, 0x200]), 0x100 + 2 * 11);
        put(&mut m, 0x200, "nothing");
        assert_eq!(wide_string(&mut m, "wcsstr", &[0x100, 0x200]), 0);
        assert_eq!(wide_string(&mut m, "wcschr", &[0x100, '\\' as u32]), 0x100 + 4);
        assert_eq!(wide_string(&mut m, "wcsrchr", &[0x100, '\\' as u32]), 0x100 + 2 * 16);
        assert_eq!(wide_string(&mut m, "wcschr", &[0x100, 0]), 0x100 + 2 * 22);
        put(&mut m, 0x200, "\\7z.exe");
        assert_eq!(wide_string(&mut m, "wcscat", &[0x100, 0x200]), 0x100);
        assert_eq!(get(&mut m, 0x100), "C:\\Program Files\\7-Zip\\7z.exe");
        put(&mut m, 0x200, "C:\\");
        assert_eq!(wide_string(&mut m, "wcsspn", &[0x100, 0x200]), 3);
        put(&mut m, 0x200, " ");
        assert_eq!(wide_string(&mut m, "wcscspn", &[0x100, 0x200]), 10);
        wide_string(&mut m, "_wcsupr", &[0x100]);
        assert_eq!(get(&mut m, 0x100), "C:\\PROGRAM FILES\\7-ZIP\\7Z.EXE");
        put(&mut m, 0x200, "  -42abc");
        assert_eq!(wide_string(&mut m, "_wtol", &[0x200]) as i32, -42);
        assert_eq!(wide_string(&mut m, "_itow", &[(-305i32) as u32, 0x300, 10]), 0x300);
        assert_eq!(get(&mut m, 0x300), "-305");
        wide_string(&mut m, "_itow", &[255, 0x300, 16]);
        assert_eq!(get(&mut m, 0x300), "ff");
    }

    #[test]
    fn calls_are_cdecl() {
        let ctx = ApiContext::default();
        let mut m = Flat(vec![0; 0x400]);
        put(&mut m, 0x100, "7-Zip");
        put(&mut m, 0x200, "Zip");
        let found = call(&ctx, &mut m, &ImportName::ByName("wcsstr".into()), &[0x100, 0x200]).unwrap();
        assert_eq!((found.value, found.arg_count), (0x104, 0));
        // From the UCRT part.
        let length = call(&ctx, &mut m, &ImportName::ByName("wcslen".into()), &[0x100]).unwrap();
        assert_eq!((length.value, length.arg_count), (5, 0));
    }

    #[test]
    fn floating_point_functions_are_not_offered() {
        // The UCRT's take and give doubles in XMM registers.
        // (`sqrt` and the other `double` maths go through the x87 code,
        // `x86_more`, #2256.)
        assert_eq!(arg_count("sqrtf"), None);
        assert_eq!(arg_count("wcstod"), None);
        assert_eq!(arg_count("_hypotf"), None);
        // The older C library's give theirs on the x87 stack.
        assert!(arg_count("atof").is_some());
        assert!(arg_count("wcslen").is_some());
    }

    #[test]
    fn variadic_functions_read_their_values() {
        assert_eq!(arg_count("swprintf"), Some(2 + VARIADIC_SLOTS));
        assert_eq!(arg_count("_snwprintf"), Some(3 + VARIADIC_SLOTS));
        assert_eq!(arg_count("printf"), Some(1 + VARIADIC_SLOTS));
    }

    #[test]
    fn exported_variables() {
        assert_eq!(data_import("__argc"), Some(DataImport::ArgumentCount));
        assert_eq!(data_import("_fmode"), Some(DataImport::Value(0)));
        assert_eq!(data_import("_wcmdln"), Some(DataImport::WideCommandLine));
        assert_eq!(data_import("printf"), None);
    }

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
            Some(preferred)
        }
    }

    #[test]
    fn errno_is_the_one_the_ucrt_functions_set() {
        // #160: MSVCRT's _errno (the older C library's) gave a block of its
        // own, which none of the UCRT functions MSVCRT hands on wrote: a
        // failed fopen left the program's errno 0.
        let root = crate::win32::crt::TestDir::drive("msvcrt-errno").kept();
        std::fs::create_dir_all(&root).unwrap();
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x100, b"C:\\MISSING.TXT\0").unwrap();
        m.write_bytes(0x180, b"r\0").unwrap();
        let by_name = |name: &str| ImportName::ByName(name.into());
        let file = call(&ctx, &mut m, &by_name("fopen"), &[0x100, 0x180]).unwrap();
        assert_eq!((file.value, file.arg_count), (0, 0), "failed, cdecl");
        let errno = call(&ctx, &mut m, &by_name("_errno"), &[]).unwrap().value;
        let doserrno = call(&ctx, &mut m, &by_name("__doserrno"), &[]).unwrap().value;
        assert_eq!(m.read_u32(errno), Some(2), "ENOENT");
        assert_eq!(m.read_u32(doserrno), Some(2), "ERROR_FILE_NOT_FOUND");
    }

    /// #786: 32-bit MSVCRT's sprintf family formats as its printf does
    /// (the UCRT's formatter): `%ls` in the C locale, floats, `%I64d`,
    /// `_snprintf`'s legacy truncation. #785: its mbstowcs follows the
    /// locale too.
    #[test]
    fn narrow_buffer_printf_is_the_c_run_times() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let by_name = |name: &str| ImportName::ByName(name.into());
        let run = |m: &mut Sparse, name: &str, args: &[u32]| {
            let outcome = call(&ctx, m, &by_name(name), args).unwrap();
            assert_eq!(outcome.arg_count, 0, "cdecl");
            outcome.value
        };
        let cstr = |m: &mut Sparse, va: u32| crate::win32::read_cstr(m, va);
        assert_eq!(arg_count("sprintf"), Some(2 + VARIADIC_SLOTS));
        assert_eq!(arg_count("_snprintf"), Some(3 + VARIADIC_SLOTS));
        assert_eq!((arg_count("vsprintf"), arg_count("_vsnprintf")), (Some(3), Some(4)));
        let turtle: Vec<u8> = "\u{17B}\u{F3}\u{142}w\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x1000, &turtle).unwrap();
        m.write_bytes(0x1100, b"[%ls]\0").unwrap();
        // "C": Ż does not convert, -1 and what came before.
        assert_eq!(run(&mut m, "sprintf", &[0x2000, 0x1100, 0x1000]), u32::MAX);
        assert_eq!(cstr(&mut m, 0x2000), b"[");
        m.write_bytes(0x1200, b".ACP\0").unwrap();
        assert_ne!(run(&mut m, "setlocale", &[0, 0x1200]), 0);
        assert_eq!(run(&mut m, "sprintf", &[0x2000, 0x1100, 0x1000]), 6);
        assert_eq!(cstr(&mut m, 0x2000), b"[Z\xF3lw]");
        // What wsprintf does not take: floats, %I64d.
        m.write_bytes(0x1300, b"%.2f|%I64d|%5.1s|\0").unwrap();
        let pi = 3.14159f64.to_bits();
        let big = 1u64 << 40;
        let args = [0x2000, 0x1300, pi as u32, (pi >> 32) as u32, big as u32, (big >> 32) as u32, 0x1100];
        assert_eq!(run(&mut m, "sprintf", &args), 25);
        assert_eq!(cstr(&mut m, 0x2000), b"3.14|1099511627776|    [|");
        // _snprintf: no terminator when it fills the buffer, -1 past it.
        m.write_bytes(0x1400, b"%d\0").unwrap();
        m.write_bytes(0x3000, b"xxxxxx").unwrap();
        assert_eq!(run(&mut m, "_snprintf", &[0x3000, 3, 0x1400, 12345]), u32::MAX);
        assert_eq!(m.read_bytes(0x3000, 4).unwrap(), b"123x");
        assert_eq!(run(&mut m, "_snprintf", &[0x3000, 8, 0x1400, 12345]), 5);
        assert_eq!(cstr(&mut m, 0x3000), b"12345");
        // vsprintf with the values in a list.
        m.write_u32(0x4000, 0x1000).unwrap();
        assert_eq!(run(&mut m, "vsprintf", &[0x2000, 0x1100, 0x4000]), 6);
        assert_eq!(cstr(&mut m, 0x2000), b"[Z\xF3lw]");
        assert_eq!(run(&mut m, "_vsnprintf", &[0x2000, 2, 0x1100, 0x4000]), u32::MAX);
        // mbstowcs in ".ACP": 0x80 is the euro sign; in "C" U+0080.
        m.write_bytes(0x5000, b"\x80\0").unwrap();
        assert_eq!(run(&mut m, "mbstowcs", &[0x6000, 0x5000, 4]), 1);
        assert_eq!(m.read_bytes(0x6000, 2).unwrap(), 0x20ACu16.to_le_bytes());
        m.write_bytes(0x1200, b"C\0").unwrap();
        assert_ne!(run(&mut m, "setlocale", &[0, 0x1200]), 0);
        assert_eq!(run(&mut m, "mbstowcs", &[0x6000, 0x5000, 4]), 1);
        assert_eq!(m.read_bytes(0x6000, 2).unwrap(), 0x0080u16.to_le_bytes());
    }

    #[test]
    fn eh_prolog_is_machine_code() {
        // Firefox's installer's 7-Zip self-extractor (Visual C++ 6) calls
        // it with the handler in EAX: no arguments on the stack, so not a
        // call into the subsystem.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let at = native_address(&ctx, &mut m, "MSVCRT.dll", "_EH_prolog").unwrap();
        let code = machine_code("_EH_prolog").unwrap();
        // (After the prologue a detour copies, #2530.)
        let prologue = crate::kernel::thunk::Width::X86.call();
        assert_eq!(m.read_bytes(at + prologue, code.len()).unwrap(), code);
        assert_eq!((code[0], code[code.len() - 1]), (0x6A, 0xC3), "push -1 ... ret");
        assert_eq!(native_address(&ctx, &mut m, "msvcrt", "_EH_prolog"), Some(at), "written once");
        assert_eq!(native_address(&ctx, &mut m, "MSVCRT.dll", "malloc"), None);
        assert_eq!(native_address(&ctx, &mut m, "KERNEL32.dll", "_EH_prolog"), None);
        // Through GetProcAddress's path, too.
        assert_eq!(crate::win32::native::address(&ctx, &mut m, "MSVCRT.dll", "_EH_prolog", || None), Some(at));
    }

    #[test]
    fn a_32_bit_program_reads_its_keys_with_conio() {
        // msvcrt has no conio of its own; its 32-bit programs get the
        // console's keys all the same.
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let console = crate::win32::console::with(|s| {
            let id = s.create("msvcrt");
            s.attach(pid, id);
            id
        });
        crate::win32::console::with(|s| s.consoles.get_mut(&console).unwrap().type_text(&[b'k' as u16]));
        assert_eq!(call32(&ctx, &mut m, "msvcrt.dll", "_kbhit", &[]), 1);
        assert_eq!(call32(&ctx, &mut m, "msvcrt.dll", "_getch", &[]), u64::from(b'k'));
    }

    #[test]
    fn exported_variables_by_name() {
        // A UPX-packed program asks GetProcAddress for `_acmdln`: the
        // address of a `char *` to its command line, the same each time.
        let mut ctx = ApiContext::default();
        ctx.command_line_va = 0x100;
        let mut m = Sparse::default();
        m.write_bytes(0x100, b"\"C:\\Firefox Setup.exe\" /S\0").unwrap();
        let acmdln = variable(&ctx, &mut m, "_acmdln").unwrap();
        assert_eq!(m.read_u32(acmdln), Some(0x100));
        assert_eq!(variable(&ctx, &mut m, "_acmdln"), Some(acmdln));
        // `__argc` and `__argv`: the line split as the C run-time does
        // (#756), not the whole line as one argument.
        let argc = variable(&ctx, &mut m, "__argc").unwrap();
        assert_eq!(m.read_u32(argc), Some(2));
        let at = variable(&ctx, &mut m, "__argv").unwrap();
        let argv = m.read_u32(at).unwrap();
        let arg = |m: &mut Sparse, i: u32| {
            let text = m.read_u32(argv + 4 * i).unwrap();
            crate::win32::read_cstr(m, text)
        };
        assert_eq!((arg(&mut m, 0), arg(&mut m, 1)), (b"C:\\Firefox Setup.exe".to_vec(), b"/S".to_vec()));
        assert_eq!(m.read_u32(argv + 8), Some(0));
        let at = variable(&ctx, &mut m, "_pgmptr").unwrap();
        let pgmptr = m.read_u32(at).unwrap();
        assert_eq!(crate::win32::read_cstr(&mut m, pgmptr), b"C:\\Firefox Setup.exe");
        let at = variable(&ctx, &mut m, "_wcmdln").unwrap();
        let wcmdln = m.read_u32(at).unwrap();
        assert_eq!(m.read_bytes(wcmdln, 4), Some(vec![b'"', 0, b'C', 0]));
        // Functions are not variables.
        assert_eq!(variable(&ctx, &mut m, "malloc"), None);
    }

    #[test]
    fn the_error_messages_are_a_list_as_long_as_their_count() {
        // VLC's vlc_strerror_c (MinGW) indexes `_sys_errlist` itself for an
        // errno below `_sys_nerr`, in 32-bit and 64-bit programs (#158).
        for x64 in [false, true] {
            let ctx = ApiContext::default();
            let mut m = Pointers(Sparse::default(), if x64 { 8 } else { 4 });
            let nerr = variable(&ctx, &mut m, "_sys_nerr").unwrap();
            let count = m.read_u32(nerr).unwrap();
            assert_eq!(count as usize, crate::win32::ucrt::ERROR_MESSAGES.len());
            assert_eq!(count, 43, "EILSEQ (42) is the last");
            // `char *_sys_errlist[]`: the export is the array itself.
            let list = variable(&ctx, &mut m, "_sys_errlist").unwrap();
            let message = |m: &mut Pointers, errno: u32| {
                let at = m.read_ptr(list + errno * m.1).unwrap() as u32;
                crate::win32::read_cstr(m, at)
            };
            assert_eq!(message(&mut m, 0), b"No error");
            assert_eq!(message(&mut m, 2), b"No such file or directory");
            assert_eq!(message(&mut m, count - 1), b"Illegal byte sequence");
            let first = variable(&ctx, &mut m, "_sys_errlist");
            assert_eq!(variable(&ctx, &mut m, "_sys_errlist"), first, "made once");
        }
    }

    /// `Sparse` with pointers of a size.
    struct Pointers(Sparse, u32);
    impl GuestMemory for Pointers {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
            self.0.map_region(preferred, size)
        }
        fn ptr_size(&self) -> u32 {
            self.1
        }
    }

    /// #2629: a 32-bit program's `msvcrt.dll` refuses the locale names only
    /// the UCRT knows in `setlocale` and `_wsetlocale` (as in
    /// `_create_locale`), leaving the chosen locale and `errno` alone, while
    /// `ucrtbase.dll` takes them.
    #[test]
    fn setlocale_and_create_locale_take_only_msvcrts_names() {
        use crate::kernel::syscall::{Args, SystemCalls};
        use crate::win32::nt6::testing::x86;

        let (ctx, mut m) = x86();
        let call_dll = |m: &mut crate::win32::nt6::testing::Sparse, dll: &str, name: &str, args: &[u32]| -> u32 {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            let outcome = ctx.call(m, dll, &ImportName::ByName(name.into()), &Args::new(wide, false), 0).unwrap();
            assert_eq!(outcome.arg_count, 0, "{dll}!{name} is cdecl");
            outcome.value
        };
        let put_c = |m: &mut crate::win32::nt6::testing::Sparse, va: u32, text: &str| {
            m.write_bytes(va, &[text.as_bytes(), &[0]].concat()).unwrap();
            va
        };
        let put_w = |m: &mut crate::win32::nt6::testing::Sparse, va: u32, text: &str| {
            let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            m.write_bytes(va, &bytes).unwrap();
            va
        };
        let read_c = |m: &mut crate::win32::nt6::testing::Sparse, va: u32| {
            String::from_utf8(crate::win32::read_cstr(m, va)).unwrap()
        };
        let read_w = |m: &mut crate::win32::nt6::testing::Sparse, va: u32| {
            String::from_utf16(&read_wide(m, va)).unwrap()
        };
        let errno = |m: &mut crate::win32::nt6::testing::Sparse, set: Option<u32>| -> u32 {
            let at = call_dll(m, "msvcrt.dll", "_errno", &[]);
            if let Some(v) = set {
                m.write_u32(at, v).unwrap();
            }
            m.read_u32(at).unwrap()
        };

        // NULL queries the starting "C" locale.
        let got = call_dll(&mut m, "msvcrt.dll", "setlocale", &[0, 0]);
        assert_eq!(read_c(&mut m, got), "C");
        let got_w = call_dll(&mut m, "msvcrt.dll", "_wsetlocale", &[0, 0]);
        assert_eq!(read_w(&mut m, got_w), "C");

        // "", "C", and MSVCRT's classic names succeed in both narrow and wide forms.
        for (asked, expected) in [
            ("", "English_United States.1252"),
            ("C", "C"),
            ("English_United States.1252", "English_United States.1252"),
            ("Japanese_Japan.932", "Japanese_Japan.932"),
        ] {
            let narrow = put_c(&mut m, 0x1000, asked);
            let got = call_dll(&mut m, "msvcrt.dll", "setlocale", &[0, narrow]);
            assert_ne!(got, 0, "setlocale({asked:?})");
            assert_eq!(read_c(&mut m, got), expected);

            let c_narrow = put_c(&mut m, 0x1080, "C");
            call_dll(&mut m, "msvcrt.dll", "setlocale", &[0, c_narrow]);

            let wide = put_w(&mut m, 0x1100, asked);
            let got_w = call_dll(&mut m, "msvcrt.dll", "_wsetlocale", &[0, wide]);
            assert_ne!(got_w, 0, "_wsetlocale({asked:?})");
            assert_eq!(read_w(&mut m, got_w), expected);

            let made = call_dll(&mut m, "msvcrt.dll", "_create_locale", &[0, narrow]);
            assert_ne!(made, 0, "_create_locale({asked:?})");
            call_dll(&mut m, "msvcrt.dll", "_free_locale", &[made]);

            let made_w = call_dll(&mut m, "msvcrt.dll", "_wcreate_locale", &[0, wide]);
            assert_ne!(made_w, 0, "_wcreate_locale({asked:?})");
            let info = m.read_u32(made_w).unwrap();
            assert_eq!(m.read_u32(info + 4), Some(if expected == "C" { 0 } else if expected.ends_with("932") { 932 } else { 1252 }));
            call_dll(&mut m, "msvcrt.dll", "_free_locale", &[made_w]);
        }
        assert_eq!(call_dll(&mut m, "msvcrt.dll", "_create_locale", &[0, 0]), 0);
        assert_eq!(call_dll(&mut m, "msvcrt.dll", "_wcreate_locale", &[0, 0]), 0);

        // Names only the UCRT takes: NULL, errno stays 0, and Japanese_Japan.932 stays chosen.
        for refused in [
            "en-US",
            "ja-JP",
            "pl-PL",
            ".UTF8",
            ".utf-8",
            ".65001",
            "Polish.OCP",
            "LC_COLLATE=C;LC_CTYPE=en-US;LC_MONETARY=C;LC_NUMERIC=C;LC_TIME=C",
            "LC_COLLATE=C;LC_CTYPE=.UTF8;LC_MONETARY=C;LC_NUMERIC=C;LC_TIME=C",
        ] {
            let narrow = put_c(&mut m, 0x1200, refused);
            let wide = put_w(&mut m, 0x1300, refused);
            errno(&mut m, Some(0));
            assert_eq!(call_dll(&mut m, "msvcrt.dll", "setlocale", &[0, narrow]), 0, "msvcrt setlocale({refused:?})");
            assert_eq!(errno(&mut m, None), 0, "errno after setlocale({refused:?})");
            assert_eq!(call_dll(&mut m, "msvcrt.dll", "_wsetlocale", &[0, wide]), 0, "msvcrt _wsetlocale({refused:?})");
            assert_eq!(errno(&mut m, None), 0, "errno after _wsetlocale({refused:?})");
            assert_eq!(call_dll(&mut m, "msvcrt.dll", "_create_locale", &[0, narrow]), 0, "msvcrt _create_locale({refused:?})");
            assert_eq!(call_dll(&mut m, "msvcrt.dll", "_wcreate_locale", &[0, wide]), 0, "msvcrt _wcreate_locale({refused:?})");

            let kept = call_dll(&mut m, "msvcrt.dll", "setlocale", &[0, 0]);
            assert_eq!(read_c(&mut m, kept), "Japanese_Japan.932");
            let kept_w = call_dll(&mut m, "msvcrt.dll", "_wsetlocale", &[0, 0]);
            assert_eq!(read_w(&mut m, kept_w), "Japanese_Japan.932");
        }

        // A category out of range sets EINVAL (22) and returns NULL even for a refused name.
        let c_narrow = put_c(&mut m, 0x1400, "C");
        let en_narrow = put_c(&mut m, 0x1420, "en-US");
        let c_wide = put_w(&mut m, 0x1440, "C");
        for (fn_name, cat, arg) in [
            ("setlocale", 99u32, c_narrow),
            ("setlocale", u32::MAX, 0),
            ("setlocale", 99, en_narrow),
            ("_wsetlocale", 99, c_wide),
        ] {
            errno(&mut m, Some(0));
            assert_eq!(call_dll(&mut m, "msvcrt.dll", fn_name, &[cat, arg]), 0, "{fn_name}({cat}, ...)");
            assert_eq!(errno(&mut m, None), 22, "{fn_name}({cat}, ...) sets EINVAL");
        }

        // In the same 32-bit process, ucrtbase.dll takes BCP-47 and UTF-8 names.
        for accepted in ["en-US", "ja-JP"] {
            let narrow = put_c(&mut m, 0x1500, accepted);
            let got = call_dll(&mut m, "ucrtbase.dll", "setlocale", &[0, narrow]);
            assert_ne!(got, 0, "ucrtbase setlocale({accepted:?})");
            assert_eq!(read_c(&mut m, got), accepted);

            let wide = put_w(&mut m, 0x1600, accepted);
            let got_w = call_dll(&mut m, "ucrtbase.dll", "_wsetlocale", &[0, wide]);
            assert_ne!(got_w, 0, "ucrtbase _wsetlocale({accepted:?})");
            assert_eq!(read_w(&mut m, got_w), accepted);

            let made = call_dll(&mut m, "ucrtbase.dll", "_create_locale", &[0, narrow]);
            assert_ne!(made, 0, "ucrtbase _create_locale({accepted:?})");
            call_dll(&mut m, "ucrtbase.dll", "_free_locale", &[made]);

            let made_w = call_dll(&mut m, "ucrtbase.dll", "_wcreate_locale", &[0, wide]);
            assert_ne!(made_w, 0, "ucrtbase _wcreate_locale({accepted:?})");
            call_dll(&mut m, "ucrtbase.dll", "_free_locale", &[made_w]);
        }
    }
}
