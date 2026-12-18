//! MSVCRT.DLL for 64-bit programs: the C runtime MinGW-w64 builds (Git for
//! Windows and its libraries) import.
//!
//! Most of its functions are the UCRT's under the same names and take the
//! same arguments (`ucrt`); what is MSVCRT's own is here: its start-up
//! (`__set_app_type`, `__wgetmainargs`), its standard streams as one array
//! (`__iob_func`), its exit and lock functions, the printf and scanf
//! functions in their MSVCRT forms (the values after the format, or a
//! `va_list`, with `%s` in the wide ones meaning a wide string), the
//! string functions the UCRT part lacks, `setjmp`/`longjmp` and the C
//! language handler (`__C_specific_handler`, `seh64`).
//!
//! In x64 code a function taking a variable number of arguments gets them
//! as any other: the first four in registers, the rest on the stack, a
//! `double` in an integer register as well. They are read as pointer-sized
//! slots and laid out in a list as `va_list` is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{seh64, ucrt, unicode, ApiContext, ApiOutcome, GuestMemory};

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
        _ => return None,
    })
}

/// MSVCRT's own functions and how many arguments each takes.
fn own_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__iob_func" | "__p___initenv" | "__p___winitenv" | "__p__acmdln" | "__p__wcmdln" | "__lconv_init"
        | "_crt_debugger_hook" => 0,
        "__set_app_type" | "_amsg_exit" | "_lock" | "_unlock" | "atexit" | "_onexit" => 1,
        "wcscat" | "wcsspn" | "wcscspn" | "iswctype" | "_setjmp" | "setjmp" | "longjmp" | "_setjmpex" | "_XcptFilter" => 2,
        "wcsncat" | "_assert" | "__dllonexit" => 3,
        "_findclose" | "_filbuf" => 1,
        "_flsbuf" => 2,
        "_findfirst" | "_wfindfirst" | "_findnext" | "_wfindnext" | "_findfirst64i32" | "_wfindfirst64i32"
        | "_findnext64i32" | "_wfindnext64i32" => 2,
        "__getmainargs" | "__wgetmainargs" => 5,
        _ => return None,
    })
}

/// How many arguments a 64-bit program's MSVCRT function takes; `None` if
/// OTW lacks it.
pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(f) = formatted(name) {
        // The wide buffer forms may have a size first: one more read.
        let sized = usize::from(f.wide && f.kind == Kind::Buffer { counted: false });
        return Some(f.fixed + sized + if f.variadic { VARIADIC_SLOTS } else { 0 });
    }
    own_arg_count(name)
        .or_else(|| ucrt::arg_count(alias(name).unwrap_or(name)))
        .or_else(|| seh64::arg_count(name).filter(|_| name == "__C_specific_handler"))
}

/// The machine code of a 64-bit program's MSVCRT function that runs in
/// the program without a system call: the UCRT's, for the functions MSVCRT
/// takes from it unchanged (`strcmp`, `strlen`, `memcpy`, `memset`...).
/// VLC calls them tens of thousands of times a second, and each call
/// took the process's lock (#203).
pub fn native_x64(name: &str) -> Option<&'static [u8]> {
    if formatted(name).is_some() || own_arg_count(name).is_some() || alias(name).is_some() {
        return None;
    }
    ucrt::native_x64(name)
}

/// Call an MSVCRT function from 64-bit code.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let outcome = dispatch(ctx, memory, name, a);
    if std::env::var_os("OTW_TRACE_MSVCRT").is_some() {
        eprintln!("[msvcrt] {name} {:x?} -> {:x?}", &a[..a.len().min(4)], outcome.and_then(|o| o.wide));
    }
    outcome
}

fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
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
        "__set_app_type" | "_lock" | "_unlock" | "__lconv_init" | "_crt_debugger_hook" => ok(0),
        "__iob_func" => ok(ucrt::msvcrt_iob(ctx, memory) as u64),
        "__getmainargs" | "__wgetmainargs" => {
            // (&argc, &argv, &environment, expand wildcards, &start-up info)
            let wide = name == "__wgetmainargs";
            program_path_variables(ctx, memory);
            let argc = ucrt_value(ctx, memory, "__p___argc", &[]) as u32;
            let argv = ucrt_value(ctx, memory, if wide { "__p___wargv" } else { "__p___argv" }, &[]) as u32;
            let environment = ucrt_value(ctx, memory, if wide { "__p__wenviron" } else { "__p__environ" }, &[]) as u32;
            let argc = memory.read_u32(argc).unwrap_or(0);
            let argv = memory.read_ptr(argv).unwrap_or(0);
            let environment = memory.read_ptr(environment).unwrap_or(0);
            let _ = memory.write_u32(p(0), argc);
            let _ = memory.write_ptr(p(1), argv);
            let _ = memory.write_ptr(p(2), environment);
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
            let message = crate::win32::read_cstr(memory, p(0));
            let file = crate::win32::read_cstr(memory, p(1));
            eprintln!("Assertion failed: {}, file {}, line {}", String::from_utf8_lossy(&message), String::from_utf8_lossy(&file), p(2));
            Some(ApiOutcome { value: 3, wide: None, arg_count: count, exit_code: Some(3) })
        }
        "atexit" | "_onexit" => {
            ucrt::call(ctx, memory, "_crt_atexit", &[arg(0)])?;
            ok(if name == "atexit" { 0 } else { arg(0) })
        }
        "__dllonexit" => {
            // (function, &table begin, &table end): a DLL's own table, run
            // when it is unloaded; the process's exit runs it here.
            ucrt::call(ctx, memory, "_crt_atexit", &[arg(0)])?;
            ok(arg(0))
        }
        "wcscat" | "wcsncat" => {
            let mut tail = unicode::read_wstr(memory, p(1));
            if name == "wcsncat" {
                tail.truncate(arg(2) as usize);
            }
            let length = unicode::read_wstr(memory, p(0)).len() as u32;
            unicode::write_wide(memory, p(0) + 2 * length, &tail, true);
            ok(arg(0))
        }
        "wcsspn" | "wcscspn" => {
            let (text, set) = (unicode::read_wstr(memory, p(0)), unicode::read_wstr(memory, p(1)));
            ok(span(&text, &set, name == "wcsspn") as u64)
        }
        "iswctype" => ok(u64::from(wide_class(p(0) as u16, p(1) as u16))),
        // The filter of an MSVC program's start-up `__except` (#310, #332).
        "_XcptFilter" => ok(u64::from(crate::win32::cxx::xcpt_filter(ctx, memory, p(0), arg(1)))),
        "_setjmp" | "setjmp" | "_setjmpex" => {
            set_jump(memory, p(0), arg(1));
            ok(0)
        }
        "longjmp" => {
            long_jump(memory, p(0), arg(1));
            ok(arg(1))
        }
        "_findfirst" | "_wfindfirst" | "_findnext" | "_wfindnext" | "_findfirst64i32" | "_wfindfirst64i32"
        | "_findnext64i32" | "_wfindnext64i32" | "_findclose" => ok(find(ctx, memory, name, p(0), p(1))),
        // MinGW's putc and getc macros count down the FILE's _cnt (at 8)
        // and call these when it runs out; OTW's streams keep no buffer
        // in the FILE (_cnt stays 0): each character goes through.
        "_flsbuf" => {
            let _ = memory.write_u32(p(1) + 8, 0);
            ok(ucrt_value(ctx, memory, "fputc", &[arg(0), arg(1)]))
        }
        "_filbuf" => {
            let _ = memory.write_u32(p(0) + 8, 0);
            ok(ucrt_value(ctx, memory, "fgetc", &[arg(0)]))
        }
        _ => None,
    }
}

/// `_findfirst`, `_findnext` and `_findclose` (and their wide forms):
/// a folder's entries, as MinGW-w64's `opendir` and `readdir` read them
/// (VLC finds its plugins with them). KERNEL32's FindFirstFile does the
/// search; the entry is copied into MSVCRT's `_finddata_t`, which for a
/// 64-bit program is `_finddata64i32_t`: the attributes (u32), the
/// creation, access and write times (64-bit Unix times at 8, 16 and 24),
/// the size (u32 at 32) and the name at 36. Failure: -1, errno from the
/// search's Win32 error (ENOENT for a name not found).
pub(crate) fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a0: u32, a1: u32) -> u64 {
    const FAILED: u64 = u64::MAX;
    // (Passed on with the program's own pattern: an A search's paths are
    // in the code page, as the program's call takes them, #706.)
    let kernel32 = |memory: &mut dyn GuestMemory, function: &str, args: &[u32]| {
        let import = crate::kernel::pe::ImportName::ByName(function.into());
        crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &import, args, 0).map_or(0, |o| o.value)
    };
    let fail = |memory: &mut dyn GuestMemory| {
        // FindFirstFile's error (no such file or folder: ENOENT).
        let error = match ctx.shared.borrow().last_error {
            0 => 2,
            error => error,
        };
        ucrt::set_dos_error(ctx, memory, error);
        FAILED
    };
    if name == "_findclose" {
        return if kernel32(memory, "FindClose", &[a0]) != 0 { 0 } else { fail(memory) };
    }
    let wide = name.starts_with("_w");
    let first = name.contains("first");
    // WIN32_FIND_DATAA or W, for the search to fill.
    let size = if wide { 592 } else { 320 };
    let Some(data) = ctx.shared.borrow_mut().heap.alloc(size) else {
        return fail(memory);
    };
    let suffix = if wide { "W" } else { "A" };
    let found = if first {
        kernel32(memory, &format!("FindFirstFile{suffix}"), &[a0, data])
    } else {
        kernel32(memory, &format!("FindNextFile{suffix}"), &[a0, data])
    };
    let result = if (first && found == u32::MAX) || (!first && found == 0) {
        fail(memory)
    } else {
        let entry = memory.read_bytes(data, size as usize).unwrap_or_default();
        let _ = memory.write_bytes(a1, &finddata(&entry, wide));
        if first { u64::from(found) } else { 0 }
    };
    ctx.shared.borrow_mut().heap.free(data);
    result
}

/// MSVCRT's `_finddata64i32_t` (`_wfinddata64i32_t` when `wide`) for a
/// WIN32_FIND_DATA.
fn finddata(entry: &[u8], wide: bool) -> Vec<u8> {
    let u32_at = |at: usize| entry.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    // FILETIME (100 ns since 1601) to seconds since 1970.
    let unix = |at: usize| {
        let filetime = u64::from(u32_at(at)) | u64::from(u32_at(at + 4)) << 32;
        (filetime / 10_000_000) as i64 - 11_644_473_600
    };
    let mut out = vec![0u8; if wide { 560 } else { 296 }];
    out[0..4].copy_from_slice(&u32_at(0).to_le_bytes());
    for (i, at) in [4, 12, 20].into_iter().enumerate() {
        let time = if u32_at(at) | u32_at(at + 4) == 0 { -1 } else { unix(at) };
        out[8 + 8 * i..16 + 8 * i].copy_from_slice(&time.to_le_bytes());
    }
    out[32..36].copy_from_slice(&u32_at(32).to_le_bytes());
    let name = &entry[44..(44 + if wide { 520 } else { 260 }).min(entry.len())];
    out[36..36 + name.len()].copy_from_slice(name);
    out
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
    let scan = if f.wide { SCANF_LEGACY_WIDE } else { 0 };
    let value = |memory: &mut dyn GuestMemory, function: &str, args: &[u64]| {
        ucrt::call(ctx, memory, function, args).and_then(|o| o.wide).unwrap_or(u64::MAX)
    };
    let stream = |memory: &mut dyn GuestMemory, index: u64| value(memory, "__acrt_iob_func", &[index]);
    let w = |narrow: &'static str, wide: &'static str| if f.wide { wide } else { narrow };
    let result = match f.kind {
        Kind::Out => {
            let out = stream(memory, 1);
            value(memory, w("__stdio_common_vfprintf", "__stdio_common_vfwprintf"), &[print, out, arg(0), 0, list])
        }
        Kind::Stream => value(memory, w("__stdio_common_vfprintf", "__stdio_common_vfwprintf"), &[print, arg(0), arg(1), 0, list]),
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

// ── setjmp and longjmp ───────────────────────────────────────────────────

/// `_JUMP_BUFFER` (x64): Frame, Rbx, Rsp, Rbp, Rsi, Rdi, R12-R15, Rip,
/// MxCsr and FpCsr, then Xmm6-Xmm15.
const JUMP_GPRS: [(usize, u32); 9] = [(3, 0x08), (4, 0x10), (5, 0x18), (6, 0x20), (7, 0x28), (12, 0x30), (13, 0x38), (14, 0x40), (15, 0x48)];

/// Save where `setjmp` was called from: its caller's registers as they
/// are when it returns.
fn set_jump(memory: &mut dyn GuestMemory, buffer: u32, frame: u64) {
    let Some(mut regs) = memory.full_registers() else { return };
    let rsp = regs.gpr[4];
    regs.rip = memory.read_u64(rsp as u32).unwrap_or(0);
    regs.gpr[4] = rsp + 8;
    let _ = memory.write_u64(buffer, frame);
    for (register, offset) in JUMP_GPRS {
        let _ = memory.write_u64(buffer + offset, regs.gpr[register]);
    }
    let _ = memory.write_u64(buffer + 0x50, regs.rip);
    let _ = memory.write_u32(buffer + 0x58, regs.mxcsr);
    let _ = memory.write_bytes(buffer + 0x5C, &0x27Fu16.to_le_bytes());
    for (index, xmm) in regs.xmm[6..16].iter().enumerate() {
        let _ = memory.write_bytes(buffer + 0x60 + index as u32 * 16, xmm);
    }
}

/// Go back to where `setjmp` saved, `setjmp` returning `value` (1 for 0).
fn long_jump(memory: &mut dyn GuestMemory, buffer: u32, value: u64) {
    let Some(mut regs) = memory.full_registers() else { return };
    for (register, offset) in JUMP_GPRS {
        regs.gpr[register] = memory.read_u64(buffer + offset).unwrap_or(0);
    }
    regs.rip = memory.read_u64(buffer + 0x50).unwrap_or(0);
    regs.mxcsr = memory.read_u32(buffer + 0x58).unwrap_or(0x1F80);
    for index in 0..10 {
        if let Some(bytes) = memory.read_bytes(buffer + 0x60 + index * 16, 16) {
            regs.xmm[6 + index as usize].copy_from_slice(&bytes);
        }
    }
    regs.gpr[0] = if value as u32 == 0 { 1 } else { value as u32 as u64 };
    memory.request_resume_full(regs);
}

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
        // MSVCRT's own forms, and what has state (the heap, streams): the
        // system call.
        for name in ["printf", "_strtoi64", "_lock", "malloc", "fputc", "_flsbuf"] {
            assert_eq!(native_x64(name), None, "{name}");
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let import = |dll: &str, name: &str| crate::kernel::syscall::SystemCalls::native_x64(&ctx, dll, &crate::kernel::pe::ImportName::ByName(name.into()));
        assert!(import("msvcrt.dll", "strcmp").is_some_and(|n| !n.slow));
        assert!(import("MSVCRT.DLL", "memcpy").is_some());
        assert!(import("msvcrt.dll", "malloc").is_none());
        // bsearch, which calls the program back, goes to its system call
        // for the arguments the C runtime refuses (#256).
        assert!(import("msvcrt.dll", "bsearch").is_some_and(|n| n.slow));
        assert!(import("msvcrt.dll", "qsort").is_some_and(|n| n.slow), "the same for qsort (#261)");
        assert!(import("msvcrt.dll", "strchr").is_some_and(|n| !n.slow));
    }

    #[test]
    fn finddata_is_the_64_bit_msvcrt_layout() {
        // WIN32_FIND_DATAW: a folder, written 2001-09-09 01:46:40 UTC
        // (10^9 seconds after 1970), 0x1234 bytes, "plugins".
        let mut entry = vec![0u8; 592];
        entry[0..4].copy_from_slice(&0x10u32.to_le_bytes());
        let filetime: u64 = (1_000_000_000 + 11_644_473_600) * 10_000_000;
        entry[20..28].copy_from_slice(&filetime.to_le_bytes());
        entry[32..36].copy_from_slice(&0x1234u32.to_le_bytes());
        entry[44..60].copy_from_slice(&wide("plugins")[..16]);
        let out = finddata(&entry, true);
        assert_eq!(out.len(), 560);
        assert_eq!(u32::from_le_bytes(out[0..4].try_into().unwrap()), 0x10, "attrib");
        assert_eq!(i64::from_le_bytes(out[8..16].try_into().unwrap()), -1, "no creation time");
        assert_eq!(i64::from_le_bytes(out[24..32].try_into().unwrap()), 1_000_000_000, "time_write");
        assert_eq!(u32::from_le_bytes(out[32..36].try_into().unwrap()), 0x1234, "size");
        assert_eq!(&out[36..52], &wide("plugins")[..16]);
        // The ANSI form: 260 bytes of name.
        let mut entry = vec![0u8; 320];
        entry[44..48].copy_from_slice(b"a.d\0");
        assert_eq!(&finddata(&entry, false)[36..40], b"a.d\0");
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
