//! MSVCRT.DLL for 64-bit programs: the C runtime MinGW-w64 builds (Git for
//! Windows and its libraries) import.
//!
//! Most of its functions are the UCRT's under the same names and take the
//! same arguments (`ucrt`); what is MSVCRT's own is here: its start-up
//! (`__set_app_type`, `__wgetmainargs`), its standard streams as one array
//! (`__iob_func`), its exit and lock functions, the printf and scanf
//! functions in their MSVCRT forms (the values after the format, or a
//! `va_list`, with `%s` in the wide ones meaning a wide string), the
//! string functions the UCRT part lacks, `setjmp`/`longjmp`, the C
//! language handler (`__C_specific_handler`, `seh64`) and C++ exceptions
//! (`_CxxThrowException`, `__CxxFrameHandler3`, `seh64::cxx_frame`) for
//! programs MSVC built against the system's MSVCRT (7-Zip, #2030).
//!
//! In x64 code a function taking a variable number of arguments gets them
//! as any other: the first four in registers, the rest on the stack, a
//! `double` in an integer register as well. They are read as pointer-sized
//! slots and laid out in a list as `va_list` is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{seh64, ucrt, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// Slots read after the fixed arguments of a variadic function.
const VARIADIC_SLOTS: usize = 20;

/// The UCRT's `_CRT_INTERNAL_PRINTF_LEGACY_VSPRINTF_NULL_TERMINATION` and
/// `_CRT_INTERNAL_PRINTF_LEGACY_WIDE_SPECIFIERS`: MSVCRT's behaviour.
const LEGACY_TERMINATION: u64 = 1;
const LEGACY_WIDE: u64 = 4;
/// `_CRT_INTERNAL_SCANF_LEGACY_WIDE_SPECIFIERS`.
const SCANF_LEGACY_WIDE: u64 = 2;

/// A printf or scanf function of MSVCRT's: where its arguments are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Formatted {
    /// Fixed arguments before the values (or the `va_list`).
    fixed: usize,
    /// Its values follow the format (else a `va_list` is the last fixed one).
    variadic: bool,
    wide: bool,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// To standard output.
    Out,
    /// To the stream given first.
    Stream,
    /// Into a buffer given first, with its size next when `counted`.
    Buffer { counted: bool },
    /// Only the length it would have.
    Count,
    /// Scanning a string given first.
    ScanString,
    /// Scanning the stream given first.
    ScanStream,
    /// Scanning standard input.
    ScanIn,
}

fn formatted(name: &str) -> Option<Formatted> {
    let f = |fixed, variadic, wide, kind| Some(Formatted { fixed, variadic, wide, kind });
    match name {
        "printf" => f(1, true, false, Kind::Out),
        "wprintf" => f(1, true, true, Kind::Out),
        "fprintf" => f(2, true, false, Kind::Stream),
        "fwprintf" => f(2, true, true, Kind::Stream),
        "sprintf" => f(2, true, false, Kind::Buffer { counted: false }),
        "swprintf" | "_swprintf" => f(2, true, true, Kind::Buffer { counted: false }),
        "_snprintf" | "snprintf" => f(3, true, false, Kind::Buffer { counted: true }),
        "_snwprintf" => f(3, true, true, Kind::Buffer { counted: true }),
        "_scprintf" => f(1, true, false, Kind::Count),
        "_scwprintf" => f(1, true, true, Kind::Count),
        "vprintf" => f(2, false, false, Kind::Out),
        "vwprintf" => f(2, false, true, Kind::Out),
        "vfprintf" => f(3, false, false, Kind::Stream),
        "vfwprintf" => f(3, false, true, Kind::Stream),
        "vsprintf" => f(3, false, false, Kind::Buffer { counted: false }),
        "vswprintf" | "_vswprintf" => f(3, false, true, Kind::Buffer { counted: false }),
        "_vsnprintf" | "vsnprintf" => f(4, false, false, Kind::Buffer { counted: true }),
        "_vsnwprintf" => f(4, false, true, Kind::Buffer { counted: true }),
        "_vscprintf" => f(2, false, false, Kind::Count),
        "_vscwprintf" => f(2, false, true, Kind::Count),
        "sscanf" => f(2, true, false, Kind::ScanString),
        "swscanf" => f(2, true, true, Kind::ScanString),
        "fscanf" => f(2, true, false, Kind::ScanStream),
        "fwscanf" => f(2, true, true, Kind::ScanStream),
        "scanf" => f(1, true, false, Kind::ScanIn),
        "wscanf" => f(1, true, true, Kind::ScanIn),
        _ => None,
    }
}

/// What the UCRT has under another name.
fn alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "_strtoi64" => "strtoll",
        "_wcstoi64" => "wcstoll",
        "_wcstoui64" => "wcstoull",
        "_strtoui64" => "strtoull",
        // A 64-bit MSVCRT's time_t is 64-bit; `_stat`, `_findfirst` take
        // a 32-bit size, their i64 forms a 64-bit one (#789).
        "_stat" => "_stat64i32",
        "_wstat" => "_wstat64i32",
        "_fstat" => "_fstat64i32",
        "_stati64" => "_stat64",
        "_wstati64" => "_wstat64",
        "_fstati64" => "_fstat64",
        "_findfirst" => "_findfirst64i32",
        "_wfindfirst" => "_wfindfirst64i32",
        "_findnext" => "_findnext64i32",
        "_wfindnext" => "_wfindnext64i32",
        "_findfirsti64" => "_findfirst64",
        "_wfindfirsti64" => "_wfindfirst64",
        "_findnexti64" => "_findnext64",
        "_wfindnexti64" => "_wfindnext64",
        "_utime" | "utime" => "_utime64",
        "_wutime" => "_wutime64",
        "_futime" => "_futime64",
        // (#2256: `gmtime` of a 64-bit MSVCRT reads a 64-bit time.)
        "gmtime" => "_gmtime64",
        "localtime" => "_localtime64",
        "mktime" => "_mktime64",
        "ctime" => "_ctime64",
        "time" => "_time64",
        "_wctime" => "_wctime64",
        "_mkgmtime" => "_mkgmtime64",
        "_ftime" => "_ftime64",
        "difftime" => "_difftime64",
        // std::terminate().
        "?terminate@@YAXXZ" => "terminate",
        _ => return None,
    })
}

/// MSVCRT's own functions and how many arguments each takes.
fn own_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__iob_func" | "__p___initenv" | "__p___winitenv" | "__p__acmdln" | "__p__wcmdln" | "__lconv_init"
        | "_crt_debugger_hook" | "_get_current_locale" | "_Gettnames" | "_cexit" | "_c_exit" => 0,
        "__set_app_type" | "_amsg_exit" | "_lock" | "_unlock" | "atexit" | "_onexit" | "exit" | "_exit" | "_get_environ"
        | "_get_wenviron" | "tmpnam" | "_wtmpnam" => 1,
        "wcstok" => 2,
        "__STRINGTOLD" => 4,
        "wcscat" | "wcsspn" | "wcscspn" | "iswctype" | "_setjmp" | "setjmp" | "longjmp" | "_setjmpex" | "_XcptFilter" => 2,
        "wcsncat" | "_assert" | "__dllonexit" => 3,
        "_filbuf" => 1,
        "_flsbuf" => 2,
        "__getmainargs" | "__wgetmainargs" => 5,
        "_create_locale" | "_wcreate_locale" | "setlocale" | "_wsetlocale" => 2,
        "_get_fmode" => 1,
        "_setmode" => 2,
        _ => return None,
    })
}

/// How many arguments a 64-bit program's MSVCRT function takes; `None` if
/// OTW lacks it.
pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(f) = ucrt::runtime::locale_printf(name) {
        return Some(f.fixed() + if f.variadic { VARIADIC_SLOTS } else { 1 });
    }
    if let Some(f) = formatted(name) {
        // The wide buffer forms may have a size first: one more read.
        let sized = usize::from(f.wide && f.kind == Kind::Buffer { counted: false });
        return Some(f.fixed + sized + if f.variadic { VARIADIC_SLOTS } else { 0 });
    }
    own_arg_count(name)
        .or_else(|| seh64::cxx_arg_count(name))
        .or_else(|| ucrt::member_arg_count(name))
        .or_else(|| ucrt::arg_count(alias(name).unwrap_or(name)))
        .or_else(|| seh64::arg_count(name).filter(|_| name == "__C_specific_handler"))
}

/// The machine code of a 64-bit program's MSVCRT function that runs in
/// the program without a system call: the UCRT's, for the functions MSVCRT
/// takes from it unchanged (`strcmp`, `strlen`, `memcpy`, `memset`...).
/// VLC calls them tens of thousands of times a second, and each call
/// took the process's lock (#203).
pub fn native_x64(name: &str) -> Option<&'static [u8]> {
    if formatted(name).is_some()
        || own_arg_count(name).is_some()
        || alias(name).is_some()
        || ucrt::runtime::locale_printf(name).is_some()
        // (MSVCRT's standard streams are 48 bytes each in `_iob`, with no
        // room for what `fgetc`'s own code reads behind a `FILE`, #3030.)
        || ucrt::getc_native::is(name)
    {
        return None;
    }
    ucrt::native_x64(name)
}

/// Call an MSVCRT function from 64-bit code.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    // (MSVCRT has no invalid-parameter handler, #2424.)
    let _msvcrt = ucrt::invalid::msvcrt(ctx, memory.current_thread());
    crate::win32::msvcrt::fill_imported(ctx, memory);
    let outcome = dispatch(ctx, memory, name, a);
    // (`__pioinfo`, where the program reads it, #2329.)
    ucrt::sync_pioinfo(ctx, memory);
    if std::env::var_os("OTW_TRACE_MSVCRT").is_some() {
        eprintln!("[msvcrt] {name} {:x?} -> {:x?}", &a[..a.len().min(4)], outcome.and_then(|o| o.wide));
    }
    outcome
}

fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // The C++ classes' member functions, `this` first (#2327).
    if ucrt::member_arg_count(name).is_some() {
        return ucrt::member_call(ctx, memory, name, a);
    }
    // C++ exceptions: `throw`, `catch` (#2030).
    if seh64::cxx_arg_count(name).is_some() {
        return seh64::cxx_call(ctx, memory, name, a);
    }
    if let Some(length) = ucrt::runtime::msvcrt_length(ctx, memory, name, a) {
        return Some(ApiOutcome::wide(length, count));
    }
    if let Some(f) = ucrt::runtime::locale_printf(name) {
        // The printf functions that take a locale (#796): their values
        // after it laid out as a `va_list`, as `format` does.
        let fixed = f.fixed().min(a.len());
        let (list, made) = if f.variadic {
            let bytes: Vec<u8> = a[fixed..].iter().flat_map(|v| v.to_le_bytes()).collect();
            let list = ucrt::scratch(ctx, bytes.len() as u64);
            let _ = memory.write_bytes(list, &bytes);
            (list as u64, Some(list))
        } else {
            (a.get(fixed).copied().unwrap_or(0), None)
        };
        let value = ucrt::runtime::locale_printf_call(ctx, memory, f, &a[..fixed], list);
        if let Some(list) = made {
            ucrt::release_scratch(ctx, list);
        }
        return Some(ApiOutcome::wide(value?, count));
    }
    if let Some(f) = formatted(name) {
        let value = format(ctx, memory, f, a)?;
        return Some(ApiOutcome::wide(value, count));
    }
    if own_arg_count(name).is_some() {
        return own(ctx, memory, name, a, count);
    }
    if name == "__C_specific_handler" {
        return seh64::call(ctx, memory, name, a);
    }
    ucrt::call(ctx, memory, alias(name).unwrap_or(name), a)
}

fn ucrt_value(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    ucrt::call(ctx, memory, name, args).and_then(|o| o.wide).unwrap_or(0)
}

fn own(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    match name {
        "__set_app_type" | "__lconv_init" | "_crt_debugger_hook" => ok(0),
        "_lock" | "_unlock" => {
            ucrt::msvcrt_lock(ctx, memory, p(0), name == "_lock");
            ok(0)
        }
        // MSVCRT knows fewer names than the UCRT (#796; setlocale's
        // "ja-JP" is NULL too, #963, #2629).
        "_create_locale" | "_wcreate_locale" | "setlocale" | "_wsetlocale" => {
            // (The name whole: a 64-bit program's may be above 4 GiB, #2028.)
            let locale = (arg(1) != 0).then(|| {
                if name.starts_with("_w") {
                    String::from_utf16_lossy(&unicode::read_wstr_at(memory, arg(1)))
                } else {
                    String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, arg(1))).into_owned()
                }
            });
            let sets = name.ends_with("setlocale") && p(0) <= 5;
            let takes = |locale: &str| if sets { ucrt::msvcrt_takes(ctx, memory, p(0), locale) } else { ucrt::locale::msvcrt_takes(locale) };
            if p(0) <= 5 && locale.as_deref().is_some_and(|locale| !takes(locale)) {
                return ok(0);
            }
            let outcome = ucrt::call(ctx, memory, name, a)?;
            if sets {
                ucrt::msvcrt_gave(ctx, memory, p(0));
            }
            if let (true, Some(locale)) = (name.ends_with("create_locale"), locale) {
                // What a program reads through it (#2329).
                ucrt::msvcrt_object(ctx, memory, outcome.wide.unwrap_or(0), Some((p(0), locale)));
            }
            Some(outcome)
        }
        "_get_current_locale" => {
            let object = ucrt_value(ctx, memory, name, &[]);
            ucrt::msvcrt_object(ctx, memory, object, None);
            ok(object)
        }
        "_Gettnames" => ok(u64::from(ucrt::msvcrt_gettnames(ctx, memory))),
        "__iob_func" => ok(ucrt::msvcrt_iob(ctx, memory) as u64),
        // MSVCRT's `wcstok` keeps its own context, and what `_environ`
        // holds (#2256).
        "wcstok" => ok(ucrt::wcstok_static(ctx, memory, arg(0), arg(1))),
        "_get_environ" | "_get_wenviron" => ok(crate::win32::msvcrt::get_environ(ctx, memory, name, arg(0))),
        // MSVCRT's names for temporary files are in "\" and count from
        // nothing, and it alone reads a `long double` (#2328).
        "tmpnam" | "_wtmpnam" => ok(ucrt::msvcrt_tmpnam(ctx, memory, arg(0), name == "_wtmpnam")),
        "__STRINGTOLD" => ok(ucrt::stringtold(memory, a)),
        // MSVCRT's `_fmode` starts as 0 (the UCRT's as _O_TEXT), and its
        // `_setmode` calls UTF-8 _O_WTEXT too (#942, crtlocale.c's
        // streams).
        "_get_fmode" => {
            let at = ucrt::call(ctx, memory, "__p__fmode", &[])?.wide.unwrap_or(0) as u32;
            let value = memory.read_u32(at).unwrap_or(0);
            // (Its out whole: a 64-bit program's may be above 4 GiB, #2028.)
            if arg(0) != 0 {
                let _ = memory.write_u32_at(arg(0), value);
            }
            ok(0)
        }
        "_setmode" => {
            let before = ucrt::call(ctx, memory, name, a)?.wide.unwrap_or(0);
            ok(if before == 0x4_0000 { 0x1_0000 } else { before })
        }
        "__getmainargs" | "__wgetmainargs" => {
            // (&argc, &argv, &environment, expand wildcards, &start-up info)
            let wide = name == "__wgetmainargs";
            program_path_variables(ctx, memory);
            // Its list is made now (`_wenviron` is NULL until a wide
            // call), and the wildcards expanded if asked (#2329).
            ucrt_value(ctx, memory, if wide { "_initialize_wide_environment" } else { "_initialize_narrow_environment" }, &[]);
            ucrt_value(ctx, memory, if wide { "_configure_wide_argv" } else { "_configure_narrow_argv" }, &[if arg(3) != 0 { 2 } else { 1 }]);
            let argc = ucrt_value(ctx, memory, "__p___argc", &[]);
            let argv = ucrt_value(ctx, memory, if wide { "__p___wargv" } else { "__p___argv" }, &[]);
            let environment = ucrt_value(ctx, memory, if wide { "__p__wenviron" } else { "__p__environ" }, &[]);
            let argc = memory.read_u32_at(argc).unwrap_or(0);
            let argv = memory.read_ptr_at(argv).unwrap_or(0);
            let environment = memory.read_ptr_at(environment).unwrap_or(0);
            // (The outs whole: a 64-bit program's may be above 4 GiB, #2028.)
            let _ = memory.write_u32_at(arg(0), argc);
            let _ = memory.write_ptr_at(arg(1), argv);
            let _ = memory.write_ptr_at(arg(2), environment);
            // The `_environ` (or `_wenviron`) the program imports (#2256).
            if let Some(&variable) = ctx.builtin.get(if wide { "__variable__wenviron" } else { "__variable__environ" }) {
                let _ = memory.write_ptr(variable, environment);
            }
            ok(0)
        }
        "__p___initenv" | "__p___winitenv" => {
            ok(ucrt_value(ctx, memory, if name == "__p___winitenv" { "__p__wenviron" } else { "__p__environ" }, &[]))
        }
        "__p__acmdln" | "__p__wcmdln" => {
            let wide = name == "__p__wcmdln";
            // (Whole; the narrow one in the code page, #726.)
            let line = crate::win32::command_line_wide(ctx, memory);
            let key = if wide { "msvcrt64_wcmdln" } else { "msvcrt64_acmdln" };
            let text = ucrt::static_text(ctx, memory, &line, wide);
            ok(ucrt::static_slot(ctx, memory, key, text as u64) as u64)
        }
        "_amsg_exit" => {
            eprintln!("[msvcrt] run-time error R60{:02}", p(0));
            Some(ApiOutcome { value: 255, wide: None, arg_count: count, exit_code: Some(255) })
        }
        "_assert" => {
            let message = crate::win32::read_cstr_at(memory, arg(0));
            let file = crate::win32::read_cstr_at(memory, arg(1));
            eprintln!("Assertion failed: {}, file {}, line {}", String::from_utf8_lossy(&message), String::from_utf8_lossy(&file), p(2));
            Some(ApiOutcome { value: 3, wide: None, arg_count: count, exit_code: Some(3) })
        }
        // (MSVCRT's own exits, #2656.)
        "atexit" => ok(if ucrt::msvcrt_onexit(ctx, arg(0)) == 0 { u64::from(u32::MAX) } else { 0 }),
        "_onexit" => ok(ucrt::msvcrt_onexit(ctx, arg(0))),
        "exit" | "_exit" => Some(ucrt::msvcrt_leave(ctx, memory, name, p(0), count)),
        "_cexit" | "_c_exit" => Some(ucrt::msvcrt_leave(ctx, memory, name, 0, count)),
        "__dllonexit" => {
            // (function, &table begin, &table end)
            ok(ucrt::dllonexit(ctx, memory, arg(0), arg(1), arg(2)))
        }
        "wcscat" | "wcsncat" => {
            // (The strings whole, #2028.)
            let mut tail = unicode::read_wstr_at(memory, arg(1));
            if name == "wcsncat" {
                tail.truncate(arg(2) as usize);
            }
            let length = unicode::read_wstr_at(memory, arg(0)).len() as u64;
            unicode::write_wide_at(memory, arg(0) + 2 * length, &tail, true);
            ok(arg(0))
        }
        "wcsspn" | "wcscspn" => {
            let (text, set) = (unicode::read_wstr_at(memory, arg(0)), unicode::read_wstr_at(memory, arg(1)));
            ok(span(&text, &set, name == "wcsspn") as u64)
        }
        "iswctype" => ok(u64::from(wide_class(p(0) as u16, p(1) as u16))),
        // The filter of an MSVC program's start-up `__except` (#310, #332).
        "_XcptFilter" => ok(u64::from(crate::win32::cxx::xcpt_filter(ctx, memory, p(0), arg(1)))),
        // (The buffer whole: `ucrt::jump`.)
        "_setjmp" | "setjmp" | "_setjmpex" | "longjmp" => Some(ucrt::jump::call64(ctx, memory, name, arg(0), arg(1), count)),
        // MinGW's putc and getc macros count down the FILE's _cnt (at 8)
        // and call these when it runs out; OTW's streams keep no buffer
        // in the FILE (_cnt stays 0): each character goes through.
        // (The FILE whole, as the program hands it on.)
        "_flsbuf" => {
            let _ = memory.write_u32_at(arg(1) + 8, 0);
            ok(ucrt_value(ctx, memory, "fputc", &[arg(0), arg(1)]))
        }
        "_filbuf" => {
            let _ = memory.write_u32_at(arg(0) + 8, 0);
            ok(ucrt_value(ctx, memory, "fgetc", &[arg(0)]))
        }
        _ => None,
    }
}

/// Point `_pgmptr` and `_wpgmptr` at the program's full path, which the
/// loader could only take from the command line (Git's start-up makes its
/// `argv[0]` from `_wpgmptr` and wants it absolute). Done by the start-up
/// functions, which run before the program reads them.
fn program_path_variables(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let path = ctx.shared.borrow().program_path.clone();
    if path.is_empty() {
        return;
    }
    let units = crate::win32::crt::path_wide(&path);
    for (name, wide) in [("_pgmptr", false), ("_wpgmptr", true)] {
        if let Some(&variable) = ctx.builtin.get(&format!("__variable_{name}")) {
            let text = ucrt::static_text(ctx, memory, &units, wide);
            let _ = memory.write_ptr(variable, text as u64);
        }
    }
}

/// How many units at the start of `text` are (`inside`) or are not in `set`.
fn span(text: &[u16], set: &[u16], inside: bool) -> usize {
    text.iter().position(|u| set.contains(u) != inside).unwrap_or(text.len())
}

/// `iswctype`: whether `unit` is in the classes of `mask` (the `_UPPER`,
/// `_LOWER`, ... bits of the C library's table).
fn wide_class(unit: u16, mask: u16) -> bool {
    let Some(c) = char::from_u32(unit as u32) else { return false };
    let mut class = 0u16;
    if c.is_uppercase() {
        class |= 0x1;
    }
    if c.is_lowercase() {
        class |= 0x2;
    }
    if c.is_ascii_digit() {
        class |= 0x4;
    }
    if c.is_whitespace() {
        class |= 0x8;
    }
    if c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace() && !c.is_control() && unit > 0x7F) {
        class |= 0x10;
    }
    if c.is_control() {
        class |= 0x20;
    }
    if c == ' ' || c == '\t' {
        class |= 0x40;
    }
    if c.is_ascii_hexdigit() {
        class |= 0x80;
    }
    if c.is_alphabetic() {
        class |= 0x100;
    }
    class & mask != 0
}

/// The printf and scanf functions: a `va_list` made of the values after
/// the format when they follow it, then the UCRT's function.
fn format(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: Formatted, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (list, made) = if f.variadic {
        let values = &a[f.fixed.min(a.len())..];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let list = ucrt::scratch(ctx, bytes.len() as u64);
        let _ = memory.write_bytes(list, &bytes);
        (list as u64, Some(list))
    } else {
        (arg(f.fixed - 1), None)
    };
    let print = if f.wide { LEGACY_WIDE } else { 0 };
    // (MSVCRT's own way with wide output to a narrow stream, #915.)
    let to_stream = print | ucrt::MSVCRT_STREAM;
    let scan = if f.wide { SCANF_LEGACY_WIDE } else { 0 };
    let value = |memory: &mut dyn GuestMemory, function: &str, args: &[u64]| {
        ucrt::call(ctx, memory, function, args).and_then(|o| o.wide).unwrap_or(u64::MAX)
    };
    let stream = |memory: &mut dyn GuestMemory, index: u64| value(memory, "__acrt_iob_func", &[index]);
    let w = |narrow: &'static str, wide: &'static str| if f.wide { wide } else { narrow };
    let result = match f.kind {
        Kind::Out => {
            let out = stream(memory, 1);
            value(memory, w("__stdio_common_vfprintf", "__stdio_common_vfwprintf"), &[to_stream, out, arg(0), 0, list])
        }
        Kind::Stream => value(memory, w("__stdio_common_vfprintf", "__stdio_common_vfwprintf"), &[to_stream, arg(0), arg(1), 0, list]),
        Kind::Buffer { counted } => {
            // swprintf and vswprintf: MSVCRT's take no size, the C
            // standard's do; a size where the format would be (formats
            // are never in the first 64 KiB) is taken as one.
            let sized = !counted && f.wide && arg(1) < 0x10000;
            let (buffer, size, format) = if counted || sized { (arg(0), arg(1), arg(2)) } else { (arg(0), i32::MAX as u64, arg(1)) };
            let list = match (sized, made) {
                (true, Some(list)) => shift(memory, list, a, f.fixed + 1),
                (true, None) => arg(3),
                (false, _) => list,
            };
            value(memory, w("__stdio_common_vsprintf", "__stdio_common_vswprintf"), &[print | LEGACY_TERMINATION, buffer, size, format, 0, list])
        }
        Kind::Count => value(memory, w("__stdio_common_vsprintf", "__stdio_common_vswprintf"), &[print, 0, 0, arg(0), 0, list]),
        Kind::ScanString => value(memory, w("__stdio_common_vsscanf", "__stdio_common_vswscanf"), &[scan, arg(0), u64::MAX, arg(1), 0, list]),
        Kind::ScanStream => value(memory, w("__stdio_common_vfscanf", "__stdio_common_vfwscanf"), &[scan, arg(0), arg(1), 0, list]),
        Kind::ScanIn => {
            let input = stream(memory, 0);
            value(memory, w("__stdio_common_vfscanf", "__stdio_common_vfwscanf"), &[scan, input, arg(0), 0, list])
        }
    };
    if let Some(list) = made {
        ucrt::release_scratch(ctx, list);
    }
    Some(result)
}

/// The list of a variadic call whose fixed arguments turned out one more
/// than its table says (`swprintf` with a size): its values from `from`.
fn shift(memory: &mut dyn GuestMemory, list: u32, a: &[u64], from: usize) -> u64 {
    let bytes: Vec<u8> = a[from.min(a.len())..].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(list, &bytes);
    list as u64
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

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
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    fn value(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        call(ctx, m, name, args).unwrap().wide.unwrap()
    }

    #[test]
    fn printf_takes_the_values_after_the_format() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x1000, b"git version %s.%d\0").unwrap();
        m.write_bytes(0x1100, b"2.47\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "sprintf", &[0x2000, 0x1000, 0x1100, 1]), 18);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x2000), b"git version 2.47.1");
        assert_eq!(value(&ctx, &mut m, "_scprintf", &[0x1000, 0x1100, 1]), 18);
        // _vsnprintf: a va_list of pointer-sized slots, no terminator when full.
        m.write_u64(0x3000, 0x1100).unwrap();
        m.write_u64(0x3008, 22).unwrap();
        m.write_bytes(0x4000, &[0xEE; 8]).unwrap();
        assert_eq!(value(&ctx, &mut m, "_vsnprintf", &[0x4000, 4, 0x1000, 0x3000]) as i32, -1);
        assert_eq!(m.read_bytes(0x4000, 5).unwrap(), b"git \xEE");
    }

    #[test]
    fn wide_printf_reads_s_as_a_wide_string() {
        // MSVCRT's swprintf: no size, and %s is wide in a wide format.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x10000, &wide("%s\\cmd")).unwrap();
        m.write_bytes(0x11000, &wide("C:\\Git")).unwrap();
        assert_eq!(value(&ctx, &mut m, "swprintf", &[0x20000, 0x10000, 0x11000]), 10);
        assert_eq!(m.read_bytes(0x20000, 22).unwrap(), wide("C:\\Git\\cmd"));
        // The C standard's, with a size first.
        assert_eq!(value(&ctx, &mut m, "swprintf", &[0x30000, 64, 0x10000, 0x11000]), 10);
        assert_eq!(m.read_bytes(0x30000, 22).unwrap(), wide("C:\\Git\\cmd"));
    }

    #[test]
    fn main_arguments_and_wide_strings() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        assert_eq!(value(&ctx, &mut m, "__wgetmainargs", &[0x100, 0x108, 0x110, 0, 0x118]), 0);
        assert_ne!(m.read_ptr(0x108), Some(0), "argv");
        assert_ne!(m.read_ptr(0x110), Some(0), "the environment's list");
        m.write_bytes(0x1000, &wide("ab")).unwrap();
        m.write_bytes(0x1100, &wide("cdef")).unwrap();
        value(&ctx, &mut m, "wcsncat", &[0x1000, 0x1100, 2]);
        assert_eq!(m.read_bytes(0x1000, 10).unwrap(), wide("abcd"));
        m.write_bytes(0x1200, b"-12x\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "_strtoi64", &[0x1200, 0, 10]) as i64, -12);
    }

    #[test]
    fn putc_and_getc_through_flsbuf_and_filbuf() {
        // MinGW's putc(c, stderr) when the FILE's count is spent (VLC's
        // log lines): _flsbuf writes the character and gives it back.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let iob = value(&ctx, &mut m, "__iob_func", &[]);
        let stderr = iob + 2 * 48;
        m.write_u32(stderr as u32 + 8, u32::MAX).unwrap(); // _cnt, counted down to -1
        assert_eq!(value(&ctx, &mut m, "_flsbuf", &[u64::from(b'x'), stderr]), u64::from(b'x'));
        assert_eq!(m.read_u32(stderr as u32 + 8), Some(0), "the count is 0 again");
        assert_eq!(arg_count("_filbuf"), Some(1));
    }

    #[test]
    fn a_line_end_on_stderr_is_printed_without_the_lock() {
        // VLC writes its log to stderr a character a call (putc through
        // _flsbuf). Without a console it goes to the kernel's log, a line
        // at a time: on bare metal the serial port, which took 1.5-2 ms of
        // vlc.exe's lock a call (#203). The character that ends a line,
        // which prints it, is written without the lock; the others,
        // which only add to the line, keep it.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let iob = value(&ctx, &mut m, "__iob_func", &[]);
        let stderr = iob + 2 * 48;
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "_flsbuf");
        assert_eq!(value(&ctx, &mut m, "_flsbuf", &[u64::from(b'x'), stderr]), u64::from(b'x'));
        assert!(crate::win32::slow::take_released().is_empty(), "a character: with the lock");
        assert_eq!(value(&ctx, &mut m, "_flsbuf", &[u64::from(b'\n'), stderr]), u64::from(b'\n'));
        assert_eq!(crate::win32::slow::take_released(), [true], "the line's end: printed without the lock");
        assert!(crate::kernel::lock::holding(), "the lock is back after it");
    }

    #[test]
    fn msvcrt_string_functions_run_as_machine_code() {
        // strcmp, strlen, memcpy... are the UCRT's, with no state of the
        // process: they run in the program as the UCRT's machine code, not
        // as system calls that take the process's lock (VLC: 50,000
        // strcmp calls in 5 seconds, #203).
        for name in ["strcmp", "strncmp", "_stricmp", "strchr", "bsearch", "qsort", "strlen", "wcslen", "memcpy", "memmove", "memset", "memcmp"] {
            assert_eq!(native_x64(name), crate::win32::ucrt::native_x64(name), "{name}");
            assert!(native_x64(name).is_some(), "{name}");
        }
        // MSVCRT's own forms, and what has state (streams): the system call.
        for name in ["printf", "_strtoi64", "_lock", "fputc", "_flsbuf"] {
            assert_eq!(native_x64(name), None, "{name}");
        }
        // The heap's small blocks come from the thread's lists, with the
        // system call for the rest (#3028).
        for name in ["malloc", "free", "calloc"] {
            assert_eq!(native_x64(name), crate::win32::ucrt::native_x64(name), "{name}");
            assert!(native_x64(name).is_some() && crate::win32::ucrt::native_x64_slow(name), "{name}");
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let import = |dll: &str, name: &str| crate::kernel::syscall::SystemCalls::native_x64(&ctx, dll, &crate::kernel::pe::ImportName::ByName(name.into()));
        assert!(import("msvcrt.dll", "strcmp").is_some_and(|n| !n.slow));
        assert!(import("MSVCRT.DLL", "memcpy").is_some());
        assert!(import("msvcrt.dll", "malloc").is_some_and(|n| n.slow));
        assert!(import("msvcrt.dll", "realloc").is_none());
        // bsearch, which calls the program back, goes to its system call
        // for the arguments the C runtime refuses (#256).
        assert!(import("msvcrt.dll", "bsearch").is_some_and(|n| n.slow));
        assert!(import("msvcrt.dll", "qsort").is_some_and(|n| n.slow), "the same for qsort (#261)");
        assert!(import("msvcrt.dll", "strchr").is_some_and(|n| !n.slow));
    }

    #[test]
    fn the_find_functions_list_a_folder() {
        // MinGW-w64's opendir/readdir (VLC's plugin scan): _wfindfirst,
        // _wfindnext until -1, _findclose.
        let drive = crate::win32::crt::TestDir::drive("msvcrt-find").kept();
        std::fs::create_dir_all(drive.join("plugins/gui")).unwrap();
        std::fs::write(drive.join("plugins/libone_plugin.dll"), b"12345").unwrap();
        let ctx = ApiContext::default();
        use crate::win32::security::{Sid, Token};
        ctx.shared.borrow_mut().token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false);
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Sparse::default();
        m.write_bytes(0x10_0000, &wide("C:\\plugins\\*")).unwrap();
        let handle = value(&ctx, &mut m, "_wfindfirst", &[0x10_0000, 0x10_2000]);
        assert_ne!(handle as i64, -1, "last error {}", ctx.shared.borrow().last_error);
        let mut names = Vec::new();
        loop {
            let name: Vec<u16> = m.read_bytes(0x10_2000 + 36, 520).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            let attributes = m.read_u32(0x10_2000).unwrap();
            let size = m.read_u32(0x10_2000 + 32).unwrap();
            names.push((String::from_utf16_lossy(&name), attributes & 0x10 != 0, size));
            if value(&ctx, &mut m, "_wfindnext", &[handle, 0x10_2000]) as i64 == -1 {
                break;
            }
        }
        names.sort();
        assert!(names.contains(&("gui".into(), true, 0)), "{names:?}");
        assert!(names.contains(&("libone_plugin.dll".into(), false, 5)), "{names:?}");
        assert_eq!(value(&ctx, &mut m, "_findclose", &[handle]), 0);
        // No such folder: -1.
        m.write_bytes(0x10_0000, &wide("C:\\nothing\\*")).unwrap();
        assert_eq!(value(&ctx, &mut m, "_wfindfirst", &[0x10_0000, 0x10_2000]) as i64, -1);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }

    #[test]
    fn stat64_answers_for_an_ansi_path() {
        // VLC checks its configuration file with MinGW's stat, msvcrt's
        // _stat64 (64-bit times and size): found, its size at 24; missing,
        // -1. (It said "configuration file is read-only" without it.)
        let drive = crate::win32::crt::TestDir::drive("msvcrt-stat").kept();
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("vlcrc"), b"[core]\n").unwrap();
        let ctx = ApiContext::default();
        use crate::win32::security::{Sid, Token};
        ctx.shared.borrow_mut().token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false);
        let mut m = Sparse::default();
        m.write_bytes(0x10_0000, b"C:\\vlcrc\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "_stat64", &[0x10_0000, 0x10_2000]), 0);
        let mode = u16::from_le_bytes(m.read_bytes(0x10_2000 + 6, 2).unwrap().try_into().unwrap());
        assert_eq!(mode & 0xF000, 0x8000, "a regular file");
        assert_eq!(m.read_bytes(0x10_2000 + 24, 8).unwrap(), 7u64.to_le_bytes());
        m.write_bytes(0x10_0000, b"C:\\nothing\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "_stat64", &[0x10_0000, 0x10_2000]) as i32, -1);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }

    #[test]
    fn stat_and_findfirst_are_the_64_bit_time_forms() {
        // #789: a 64-bit MSVCRT's _stat is the UCRT's _stat64i32
        // (st_mtime at 32), _stati64 its _stat64 (at 40), _findfirst its
        // _findfirst64i32 (time_write at 24); a file of 1965 is -1.
        let drive = crate::win32::crt::TestDir::drive("msvcrt64-old").kept();
        std::fs::write(drive.join("OLD.TXT"), b"old").unwrap();
        assert!(crate::win32::kernel32::set_host_times(&drive.join("OLD.TXT"), None, Some(0x0198990b3a637687), Some(0x0198990b3a637687)));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Sparse::default();
        m.write_bytes(0x10_0000, b"C:\\OLD.TXT\0").unwrap();
        assert_eq!(value(&ctx, &mut m, "_stat", &[0x10_0000, 0x10_2000]), 0);
        assert_eq!((m.read_u32(0x10_2000 + 20), m.read_u64(0x10_2000 + 32)), (Some(3), Some(u64::MAX)));
        assert_eq!(value(&ctx, &mut m, "_stati64", &[0x10_0000, 0x10_2000]), 0);
        assert_eq!((m.read_u64(0x10_2000 + 24), m.read_u64(0x10_2000 + 40)), (Some(3), Some(u64::MAX)));
        let handle = value(&ctx, &mut m, "_findfirst", &[0x10_0000, 0x10_2000]);
        assert_ne!(handle as i64, -1);
        assert_eq!((m.read_u64(0x10_2000 + 24), m.read_u32(0x10_2000 + 32)), (Some(u64::MAX), Some(3)));
        assert_eq!(value(&ctx, &mut m, "_findclose", &[handle]), 0);
        for name in ["_fstat", "_wstat", "_fstati64", "_findnexti64", "_utime", "_wutime", "_futime"] {
            assert_eq!(arg_count(name), Some(2), "{name}");
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    }

    #[test]
    fn spans_and_classes() {
        let text: Vec<u16> = "abc;d".encode_utf16().collect();
        let set: Vec<u16> = "ba".encode_utf16().collect();
        assert_eq!(span(&text, &set, true), 2);
        assert_eq!(span(&text, &[b';' as u16], false), 3);
        assert!(wide_class(b'A' as u16, 0x1) && !wide_class(b'a' as u16, 0x1));
        assert!(wide_class(b' ' as u16, 0x8 | 0x40) && wide_class(b'7' as u16, 0x4 | 0x80));
        assert!(wide_class(0x00E9, 0x100), "é is a letter");
    }

    #[test]
    fn the_functions_git_imports_are_there() {
        // Git for Windows 2.47's git.exe (MinGW-w64) and its libraries.
        for name in [
            "__C_specific_handler", "__iob_func", "__set_app_type", "__wgetmainargs", "_amsg_exit", "_lock", "_unlock",
            "atexit", "vfprintf", "fprintf", "printf", "fwprintf", "swprintf", "_vsnwprintf", "_vsnprintf", "_vscprintf",
            "sscanf", "fscanf", "wcscat", "wcsncat", "wcsspn", "iswctype", "_strtoi64", "_setjmp", "longjmp", "signal",
            "getc", "putc", "clearerr", "_dup2", "_lseeki64", "_commit", "_umask", "_fstat64", "mbstowcs", "_wunlink",
            "_rmdir", "_wmkdir", "_wmktemp", "_wfreopen", "_flushall", "_telli64", "getchar",
        ] {
            assert!(arg_count(name).is_some(), "{name}");
        }
    }
}
