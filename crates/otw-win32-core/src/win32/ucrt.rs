//! The Universal C Runtime (`ucrtbase.dll`, imported through the
//! `api-ms-win-crt-*` API sets) that programs built with Visual Studio 2015
//! and later use: start-up and exit, the heap, strings and conversions,
//! formatted input and output, streams and file descriptors, time,
//! locales (the "C" locale), and the maths library.
//!
//! Arguments arrive in full width; floating-point ones in XMM registers
//! (x64), where floating-point results also go. Formatted output takes the
//! `va_list` the inline `printf` family builds: pointer-sized slots.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::io::Write;

use crate::{
    kernel::pe::ImportName,
    win32::{crt, security::FileOp, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

mod io;
pub mod locale;
#[cfg(test)]
mod locale_tests;
mod process;
mod inherit;
#[cfg(test)]
mod inherit_tests;
mod stat;
pub mod runtime;
#[cfg(not(any(test, feature = "testing")))]
mod streambuf;
#[cfg(any(test, feature = "testing"))]
pub mod streambuf;
mod stream_scan;
mod textmode;
#[cfg(test)]
mod textmode_tests;
pub mod x86;
mod args;
mod callbacks;
#[cfg(test)]
mod callbacks_tests;
mod console_read;
mod dispatch;
pub mod fd;
mod format;
mod math;
mod native;
mod native_ctype;
// `malloc` and `free` of a small block in the program's own code (#3028).
mod heap_native;
#[cfg(all(test, feature = "std", target_arch = "x86_64", target_os = "linux"))]
mod native_tests;
mod parse;
pub mod stream;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod stream3007_tests;
// `_lock_file`, `_lock` and each stdio call's own (#2480).
mod stream_lock;
#[cfg(test)]
mod stream_lock_tests;
pub(crate) use stream_lock::msvcrt_lock;
#[cfg(any(test, feature = "testing"))]
pub use stream_lock::times_held;
// `_lock_locales` (#2981).
mod locale_lock;
#[cfg(test)]
mod locale_lock_tests;
// `fgetc` of a character that waits in the buffer (#2981).
mod stream_short;
pub(crate) use stream_short::waiting_character;
// `fgetc` and `ungetc` in a 64-bit program's own code (#3030).
pub(crate) mod getc_native;
pub(crate) mod getc_window;
#[cfg(test)]
mod getc_window_tests;
#[cfg(test)]
mod getc_native_emu_tests;
mod strings;
// A stream's buffer in the program's memory (#2987).
pub(crate) mod window;
#[cfg(test)]
mod window_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod time32_tests;
#[cfg(test)]
mod iswalnum_tests;
#[cfg(test)]
mod invalid_parameter_tests;
#[cfg(test)]
mod wcstod_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod high_round21_tests;
mod time;
// GIMP 3's calls (#2146).
mod cwd;
mod makepath;
// What the conformance tests of MSVCRT and the UCRT stopped at (#2256,
// #2257).
mod begin;
mod chars;
mod fcvt;
mod mbcs;
mod tempname;
mod time32;
#[cfg(test)]
mod conf2256_tests;
pub(crate) use chars::wcstok_static;
pub(crate) use mbcs::mbctype;
// The C++ classes and run-time functions MSVCRT and the UCRT export
// (#2327).
mod cxx_classes;
mod typeinfo;
#[cfg(test)]
mod cxx2327_tests;
pub(crate) use cxx_classes::{exported_vtable, member_arg_count, member_call, vtable as class_vtable, THISCALL};

/// Whether `name` is one of the C++ run-time's functions here that
/// 32-bit MSVCRT takes from the UCRT's side, not from the older C
/// library (`set_terminate` and the others of `cxx_classes`).
pub(crate) fn is_cxx(name: &str) -> bool {
    cxx_classes::arg_count(name).is_some() || typeinfo::arg_count(name).is_some()
}

// The counted multibyte copies, the bounded fills, `_logb`, MSVCRT's
// `__STRINGTOLD` and `tmpnam` (#2328).
mod bounded;
#[cfg(test)]
mod crt2328_tests;
pub(crate) use bounded::stringtold;
pub(crate) use tempname::msvcrt_tmpnam;
pub(crate) use cxx_classes::adopt as adopt_vtable;
pub(crate) use mbcs::adopt as adopt_mbctype;

/// Whether this is the first time `what` is asked of the process.
pub(crate) fn first_time(ctx: &ApiContext, what: &str) -> bool {
    state(ctx, |s| s.statics.insert(what.into(), 0).is_none())
}

// What MSVCRT's locale objects point at, and its `_Gettnames` (#2329).
mod locinfo;
pub(crate) use locinfo::{msvcrt_gettnames, msvcrt_object};
// Whose locale setlocale chooses, and what the locales hold (#2390, #2593).
mod localedata;
mod threadlocale;
pub(crate) use threadlocale::{msvcrt_gave, msvcrt_takes};
#[cfg(test)]
mod loc2390_tests;
#[cfg(test)]
mod locale2924_tests;
#[cfg(test)]
mod numtext2924_tests;
// The runtime's own environment (#2329).
mod environ;
#[cfg(test)]
mod crt2329_tests;
// MSVCRT's `__pioinfo` and `__badioinfo` (#2329).
mod ioinfo;
pub(crate) use ioinfo::{adopt_pioinfo, msvcrt_badioinfo, msvcrt_pioinfo, sync as sync_pioinfo};
// The floating-point control and status functions (#2385).
pub(crate) mod fpenv;
// An ARM64 program's: FPCR and FPSR (#2426).
mod fpenv_arm64;
#[cfg(test)]
mod fp2426_tests;
#[cfg(all(test, feature = "emulator"))]
mod fp2426_cpu_tests;
#[cfg(test)]
mod fp2385_tests;
#[cfg(test)]
mod fp2385_cpu_tests;
// The C++ exception helpers of managed code's catch blocks (#2386).
pub(crate) mod cxx_helpers;
pub(crate) use cxx_helpers::exchange_current_exception;
// The frame handlers and `throw` (#2585, #2588).
mod cxx_eh;
pub use cxx_eh::{arg_count64, call64};
#[cfg(test)]
mod cxx2386_tests;
// A thrown object's destructor that raises (#2427).
#[cfg(test)]
mod cxx2427_tests;
// C99's complex numbers (#2399).
mod complex;
#[cfg(test)]
mod complex2399_tests;
// _mbstok and its forms (#2401).
mod mbstok;
#[cfg(test)]
mod mbstok2401_tests;
// A 32-bit MSVCRT's _mbstok (#2425).
#[cfg(test)]
mod mbstok2425_tests;
// The invalid-parameter handler (#2424).
pub(crate) mod invalid;
mod invalid_rules;
#[cfg(test)]
mod invalid2424_tests;
#[cfg(test)]
mod nested_runtime_tests;
#[cfg(test)]
mod ctype2388_tests;

// The functions `inv2424.c` called that the UCRT lacked (#2480), and
// the calls it refuses otherwise than OTW did (#2479).
mod access;
mod bufprintf;
mod casing;
mod floattext;
mod heapmore;
mod mbstrings;
mod numbers;
mod program;
mod search;
mod stream_extra;
mod timetext;
#[cfg(test)]
mod crt2480_tests;

// The rest of MSVCRT's variables (#2256).
pub(crate) mod crtdata;
#[cfg(test)]
mod crtdata_tests;
// What a 32-bit compiler calls by itself (#2256).
pub(crate) mod intrinsics;
#[cfg(test)]
mod intrinsics_tests;
// More strings, numbers, characters and times (#2256, #2257).
pub(crate) mod chartypes;
mod convmore;
mod errtext;
mod integers;
mod locale_forms;
// Numbers in the locale's decimal point (#2924).
mod numtext;
mod mbclass;
mod mbtext;
mod textfill;
mod timemore;
#[cfg(test)]
mod crt2256_tests;
// NTDLL's printf and scanf functions, which are none of a runtime's.
pub(crate) mod ntdll_text;
pub(crate) use strings::{counted_units, scan_units};
#[cfg(test)]
mod ntcrt2489_tests;
// MSVCRT's printf and scanf functions by their parts, and more of the
// streams' (#2256, #2257).
pub(crate) mod msvcrtio;
mod stream_forms;
#[cfg(test)]
mod msvcrtio_tests;
// More of the maths, and what the runtime asks the system for.
mod maths_more;
#[cfg(test)]
mod maths_more_tests;
mod sysmore;

/// [`arg_count`] of what programs import that OTW still lacked (#2256,
/// #2257).
fn imported_arg_count(name: &str) -> Option<usize> {
    crtdata::arg_count(name)
        .or_else(|| chartypes::arg_count(name))
        .or_else(|| convmore::arg_count(name))
        .or_else(|| errtext::arg_count(name))
        .or_else(|| integers::arg_count(name))
        .or_else(|| mbclass::arg_count(name))
        .or_else(|| mbtext::arg_count(name))
        .or_else(|| textfill::arg_count(name))
        .or_else(|| timemore::arg_count(name))
        .or_else(|| locale_forms::arg_count(name))
        .or_else(|| msvcrtio::arg_count(name))
        .or_else(|| stream_forms::arg_count(name))
        .or_else(|| maths_more::arg_count(name))
        .or_else(|| sysmore::arg_count(name))
}

/// [`call`] of the same.
fn imported_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    crtdata::call(ctx, memory, name, a)
        .or_else(|| chartypes::call(ctx, memory, name, a))
        .or_else(|| convmore::call(ctx, memory, name, a))
        .or_else(|| errtext::call(ctx, memory, name, a))
        .or_else(|| integers::call(ctx, memory, name, a))
        .or_else(|| mbclass::call(ctx, name, a))
        .or_else(|| mbtext::call(ctx, memory, name, a))
        .or_else(|| textfill::call(ctx, memory, name, a))
        .or_else(|| timemore::call(ctx, memory, name, a))
        .or_else(|| locale_forms::call(ctx, memory, name, a))
        .or_else(|| msvcrtio::call(ctx, memory, name, a))
        .or_else(|| stream_forms::call(ctx, memory, name, a))
        .or_else(|| maths_more::call(ctx, memory, name, a))
        .or_else(|| sysmore::call(ctx, memory, name, a))
}

/// [`arg_count`] of the functions #2480 added.
fn added_arg_count(name: &str) -> Option<usize> {
    access::arg_count(name)
        .or_else(|| casing::arg_count(name))
        .or_else(|| heapmore::arg_count(name))
        .or_else(|| mbstrings::arg_count(name))
        .or_else(|| numbers::arg_count(name))
        .or_else(|| program::arg_count(name))
        .or_else(|| search::arg_count(name))
        .or_else(|| stream_extra::arg_count(name))
        .or_else(|| floattext::arg_count(name))
        .or_else(|| timetext::arg_count(name))
        .or_else(|| bufprintf::arg_count(name))
}

/// [`call`] of the functions #2480 added.
fn added_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    access::call(ctx, memory, name, a)
        .or_else(|| casing::call(ctx, memory, name, a))
        .or_else(|| heapmore::call(ctx, memory, name, a))
        .or_else(|| mbstrings::call(ctx, memory, name, a))
        .or_else(|| numbers::call(ctx, memory, name, a))
        .or_else(|| program::call(ctx, memory, name, a))
        .or_else(|| search::call(ctx, memory, name, a))
        .or_else(|| stream_extra::call(ctx, memory, name, a))
        .or_else(|| floattext::call(ctx, memory, name, a))
        .or_else(|| timetext::call(ctx, memory, name, a))
        .or_else(|| bufprintf::call(ctx, memory, name, a))
}

/// What another of the runtime's functions answers, called for one of
/// them (`_fread_nolock` is `fread`).
fn answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    call(ctx, memory, name, a).map_or(0, |outcome| outcome.wide.unwrap_or(u64::from(outcome.value)))
}

/// [`arg_count`] of the functions #2256 and #2257 added.
fn conformance_arg_count(name: &str) -> Option<usize> {
    added_arg_count(name)
        .or_else(|| cxx_classes::arg_count(name))
        .or_else(|| invalid::arg_count(name))
        .or_else(|| cxx_helpers::arg_count(name))
        .or_else(|| complex::arg_count(name))
        .or_else(|| mbstok::arg_count(name))
        .or_else(|| bounded::arg_count(name))
        .or_else(|| typeinfo::arg_count(name))
        .or_else(|| time32::arg_count(name))
        .or_else(|| chars::arg_count(name))
        .or_else(|| mbcs::arg_count(name))
        .or_else(|| tempname::arg_count(name))
        .or_else(|| fpenv::arg_count(name))
        .or_else(|| fcvt::arg_count(name))
        .or_else(|| begin::arg_count(name))
        .or_else(|| imported_arg_count(name))
}

/// [`call`] of the functions #2256 and #2257 added.
fn conformance_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    added_call(ctx, memory, name, a)
        .or_else(|| cxx_classes::call(ctx, memory, name, a))
        .or_else(|| cxx_helpers::call(ctx, memory, name, a))
        .or_else(|| complex::call(memory, name, a))
        .or_else(|| mbstok::call(ctx, memory, name, a))
        .or_else(|| bounded::call(ctx, memory, name, a))
        .or_else(|| typeinfo::call(ctx, memory, name, a))
        .or_else(|| time32::call(ctx, memory, name, a))
        .or_else(|| chars::call(ctx, memory, name, a))
        .or_else(|| mbcs::call(ctx, memory, name, a))
        .or_else(|| tempname::call(ctx, memory, name, a))
        .or_else(|| fpenv::call(ctx, memory, name, a))
        .or_else(|| fcvt::call(ctx, memory, name, a))
        .or_else(|| begin::call(ctx, memory, name, a))
        .or_else(|| imported_call(ctx, memory, name, a))
}

/// Whether `name` is one of the multibyte character functions that follow
/// `_setmbcp`'s code page (`mbcs`): 32-bit MSVCRT takes them from here,
/// not from the older C library.
pub(crate) fn is_mbcs(name: &str) -> bool {
    mbcs::arg_count(name).is_some()
        || name == "_getmbcp"
        || bounded::is_mbs(name)
        || mbstok::is(name)
        || mbtext::arg_count(name).is_some()
        || matches!(name, "_mbslwr" | "_mbsupr")
}
pub(crate) mod jump;
// #2165.
mod jump32;
// An ARM64 program's (#2733).
pub(crate) mod jump_arm64;
#[cfg(test)]
mod jump_arm64_tests;
#[cfg(all(test, feature = "emulator"))]
mod jump_arm64_cpu_tests;
mod mbstate;
#[cfg(test)]
mod gimp2162_tests;
mod secure;
pub mod wctype;
#[cfg(test)]
mod gimp2146_tests;
// GIMP 3's pluginrc (#2176).
mod frexp;
#[cfg(test)]
mod frexp_tests;
// GIMP 3's start (#2196).
#[cfg(test)]
mod scan_tests;

pub use args::*;
pub use callbacks::*;
pub use dispatch::*;
pub use fd::*;
use format::*;
use math::*;
pub use native::*;
pub(in crate::win32) use parse::*;
pub use stream::*;
use strings::*;
use time::*;

pub(crate) use io::msvcrt_iob;
pub(crate) use runtime::{release_scratch, scratch, static_slot, static_text};

/// OTW_TRACE_PRINTF: log what the printf family formats. Read once (#173).
fn trace_printf() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_PRINTF").is_some())
}

pub(crate) const EINVAL: u32 = 22;
pub(crate) const ERANGE: u32 = 34;
const ENOENT: u32 = 2;
const ENOMEM: u32 = 12;
const EACCES: u32 = 13;
const EBADF: u32 = 9;
const STRUNCATE: u32 = 80;
const TRUNCATE: u64 = u64::MAX;

/// Whether a count is `_TRUNCATE` (`(size_t)-1`: all 32 bits set when a
/// 32-bit program passes it).
fn truncating(count: u64) -> bool {
    count == TRUNCATE || count == u64::from(u32::MAX)
}

/// A stream (`FILE`): a descriptor plus the C library's read-ahead.
#[derive(Clone, Debug, Default)]
struct Stream {
    fd: i32,
    eof: bool,
    error: bool,
    pushed: Vec<u8>,
    /// One of MSVCRT.DLL's standard streams (`__iob_func`), whose stderr
    /// on a file or pipe is buffered as its stdout is (#1019).
    msvcrt: bool,
    /// One of the standard three, by its index: whichever runtime's it
    /// is, they have one lock (`stream_lock`).
    standard: Option<u32>,
}

/// What a descriptor's reads and writes do to its bytes (#942): its
/// translation mode, and what a text-mode read left.
#[derive(Clone, Copy, Debug, Default)]
struct FdText {
    mode: textmode::Mode,
    /// A Ctrl+Z ended a read: the file ends there until it is positioned.
    ended: bool,
    /// The byte read after a CR that a pipe could not take back.
    ahead: Option<u8>,
    /// What the C runtime notes of the descriptor besides its mode and
    /// hands a child with it (`inherit`, #2145): `inherit::FAPPEND`
    /// (`_O_APPEND`) and `inherit::FNOINHERIT` (`_O_NOINHERIT`).
    flags: u8,
}

/// A file descriptor: a host file handle, or one of the standard three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fd {
    Std(u32),
    File(u32),
}

#[derive(Debug, Default)]
pub struct State {
    statics: HashMap<String, u32>,
    /// The functions to run at the process's end, each with the C run-time
    /// it was given to.
    atexit: Vec<(u64, Runtime)>,
    /// MSVCRT runs its own no more as the process ends.
    msvcrt_done: bool,
    streams: HashMap<u32, Stream>,
    /// The streams' buffers (#999), by stream; one not here is empty.
    buffers: HashMap<u32, streambuf::StreamBuffer>,
    /// Those shown in the program's memory (`window`).
    windows: HashMap<u32, window::Window>,
    /// The fills a 64-bit program's own `fgetc` reads (`getc_window`).
    getc: getc_window::Windows,
    fds: HashMap<i32, Fd>,
    /// The descriptors' translation modes (#942); one not here is text.
    fd_text: HashMap<i32, FdText>,
    /// A read or write of a descriptor that failed during the call, by its
    /// Win32 error: one a byte-range lock refused (#1179), a console read
    /// that was cancelled (#2633). The call ends with that _doserrno and
    /// its errno ([`call`]).
    io_failed: Option<u32>,
    seed: u32,
    started: Option<std::time::Instant>,
    strings: HashMap<String, u32>,
    /// Native functions placed in this process at run time
    /// (`native::address`): by name, and the page they are written to
    /// (address, bytes used).
    pub(crate) native: HashMap<String, u32>,
    pub(crate) native_page: Option<(u32, u32)>,
    /// `signal`'s handlers, by signal: the process's (SIGINT, SIGBREAK,
    /// SIGABRT, SIGTERM).
    signals: HashMap<u32, u64>,
    /// The handlers of the signals a CPU exception raises (SIGSEGV,
    /// SIGILL, SIGFPE), by (thread, signal): each thread has its own, as
    /// in Windows' C runtimes (#332).
    thread_signals: HashMap<(u32, u32), u64>,
    /// The invalid-parameter handlers, the process's and the threads'
    /// (`invalid`, #2424).
    invalid: invalid::Invalid,
    /// `_umask`'s mask.
    umask: u32,
    /// `_setmaxstdio`'s limit of streams (#1885); 0: the default, 512.
    max_streams: u32,
    /// The streams `_popen` made and the process handle of each (`process`).
    popen: HashMap<u32, u32>,
    /// setlocale's locales (`locale`): LC_CTYPE converts wide text to
    /// narrow (#782). A thread may have its own (`threadlocale`, #2390).
    locales: threadlocale::Chosen,
    /// The locales `_create_locale` and `_get_current_locale` made and
    /// `_free_locale` has not freed, by their address (#796, #2390).
    created: HashMap<u32, localedata::Made>,
    /// The descriptors the process's parent handed it (STARTUPINFO's
    /// lpReserved2) are in the table (`inherit::adopt`, #2145).
    adopted: bool,
    /// The multibyte code page `_setmbcp` set: 0 for none (`mbcs`, #2256).
    mbcp: u32,
    /// The floating-point control and status of the threads whose calls
    /// do not come with the processor's own (`fpenv`, #2385), and how
    /// many names `tmpnam` and `_tempnam` gave.
    fp_words: HashMap<u32, fpenv::Words>,
    temp_names: u32,
    /// The streams `tmpfile` made and their files, for `_rmtmp` (#2256).
    temporary: Vec<(u64, Vec<u8>)>,
}

/// The maths functions and how many arguments each takes: their
/// floating-point arguments and results are in XMM registers.
fn math_args(name: &str) -> Option<usize> {
    Some(match name {
        "fabs" | "sqrt" | "sqrtf" | "sin" | "sinf" | "cos" | "cosf" | "tan" | "tanf" | "asin" | "asinf" | "acos"
        | "acosf" | "atan" | "atanf" | "sinh" | "sinhf" | "cosh" | "coshf" | "tanh" | "tanhf" | "asinh" | "asinhf"
        | "acosh" | "acoshf" | "atanh" | "atanhf" | "exp" | "expf" | "exp2" | "exp2f" | "expm1" | "expm1f" | "log"
        | "logf" | "log10" | "log10f" | "log2" | "log2f" | "log1p" | "log1pf" | "cbrt" | "cbrtf" | "ceil" | "ceilf"
        | "floor" | "floorf" | "trunc" | "truncf" | "round" | "roundf" | "rint" | "rintf" | "nearbyint"
        | "nearbyintf" | "lrint" | "lrintf" | "llrint" | "llrintf" | "lround" | "lroundf" | "llround" | "llroundf"
        | "llroundl" | "ilogb" | "ilogbf" | "erff" | "erf" | "erfc" | "erfcf" | "lgamma" | "lgammaf" | "lgammal" | "_dclass"
        | "_fdclass" | "_ldclass" | "_dsign" | "_fdsign" | "_ldsign" | "_isnan" | "_isnanf" | "_finite" | "_fpclass" => 1,
        "atan2" | "atan2f" | "pow" | "powf" | "fmod" | "fmodf" | "hypot" | "_hypot" | "_hypotf" | "copysign" | "_copysign"
        | "copysignf" | "_copysignf" | "fmax" | "fmaxf" | "fmin" | "fminf" | "remainder" | "remainderf" | "nextafter"
        | "nextafterf" | "nexttoward" => 2,
        "fma" | "fmaf" => 3,
        _ => return None,
    })
}

/// What the maths function `name` answers, None for any other function:
/// it needs the floating-point registers and nothing of the process
/// (`crt_math64`).
pub(crate) fn maths_alone(memory: &mut dyn GuestMemory, name: &str) -> Option<ApiOutcome> {
    let count = math_args(name)?;
    math(memory, name).map(|result| ApiOutcome::wide(result.unwrap_or(0), count))
}

/// Whether `name` is one of the maths functions.
pub fn is_math(name: &str) -> bool {
    math_args(name.strip_prefix("_o_").unwrap_or(name)).is_some()
}

/// What the UCRT exports under a second name.
fn alias(name: &str) -> &str {
    match name {
        "_strtoi64" => "strtoll",
        "_wcstoi64" => "wcstoll",
        // A `long double` is a `double` to Microsoft's compiler (#2257).
        "acoshl" => "acosh",
        "asinhl" => "asinh",
        "atanhl" => "atanh",
        "cbrtl" => "cbrt",
        "copysignl" => "copysign",
        "erfl" => "erf",
        "erfcl" => "erfc",
        "exp2l" => "exp2",
        "expm1l" => "expm1",
        "fdiml" => "fdim",
        "fmal" => "fma",
        "fmaxl" => "fmax",
        "fminl" => "fmin",
        "ilogbl" => "ilogb",
        "llrintl" => "llrint",
        "log1pl" => "log1p",
        "log2l" => "log2",
        "logbl" => "logb",
        "lrintl" => "lrint",
        "lroundl" => "lround",
        "nanl" => "nan",
        "nearbyintl" => "nearbyint",
        "nextafterl" => "nextafter",
        "nexttowardl" => "nexttoward",
        "remainderl" => "remainder",
        "remquol" => "remquo",
        "rintl" => "rint",
        "roundl" => "round",
        "scalblnl" => "scalbln",
        "scalbnl" => "scalbn",
        "tgammal" => "tgamma",
        "truncl" => "trunc",
        "_nextafter" => "nextafter",
        "_nextafterf" => "nextafterf",
        // C++'s, which end the program as `terminate` does (#2256).
        "unexpected" | "?unexpected@@YAXXZ" | "?_inconsistency@@YAXXZ" | "__std_terminate" => "terminate",
        "_Exit" => "_exit",
        _ => name,
    }
}

/// The functions implemented here and how many arguments each takes.
pub fn arg_count(name: &str) -> Option<usize> {
    let name = alias(name.strip_prefix("_o_").unwrap_or(name));
    if let Some(count) = math_args(name) {
        return Some(count);
    }
    // The console's (conio.h).
    if let Some(count) = crate::win32::dlls::registry::ucrt_conio_arg_count(name) {
        return Some(count);
    }
    Some(match name {
        "_get_initial_narrow_environment" | "_get_initial_wide_environment" | "__p___argc" | "__p___argv"
        | "__p___wargv" | "__p__environ" | "__p__wenviron" | "__p__commode" | "__p__fmode"
        | "_get_wide_winmain_command_line" | "__p__acmdln" | "__p__wcmdln" | "__p__pgmptr" | "__p__wpgmptr"
        | "_get_narrow_winmain_command_line" | "_initialize_narrow_environment" | "_initialize_wide_environment"
        | "_cexit" | "_c_exit" | "abort" | "terminate" | "_errno" | "__doserrno" | "_invalid_parameter_noinfo"
        | "_invalid_parameter_noinfo_noreturn" | "_purecall" | "localeconv" | "__pctype_func" | "___lc_codepage_func"
        | "___lc_collate_cp_func" | "___lc_locale_name_func" | "___mb_cur_max_func" | "_lock_locales"
        | "_unlock_locales" | "rand" | "clock" | "_tzset" | "__timezone" | "__tzname" | "__daylight" | "__dstbias" | "_getpid"
        | "_getdrives" | "_resetstkoflw" | "_Getdays" | "_Getmonths" | "_Gettnames"
        | "_W_Getdays" | "_W_Getmonths" | "_W_Gettnames" | "_endthreadex" | "_get_invalid_parameter_handler"
        | "__acrt_iob_func" | "_set_app_type" | "_configure_narrow_argv" | "_configure_wide_argv" | "_set_fmode"
        | "_configthreadlocale" | "_set_new_mode" | "__setusermatherr" | "_set_invalid_parameter_handler"
        | "_register_thread_local_exe_atexit_callback" | "_callnewh" | "_set_new_handler" | "_initialize_onexit_table"
        | "_execute_onexit_table" | "_crt_atexit" | "exit" | "_exit" | "malloc" | "_malloc_base" | "free"
        | "_free_base" | "_aligned_free" | "strlen" | "wcslen" | "_strdup" | "_wcsdup" | "strerror" | "atoi" | "atol"
        | "_atoi64" | "atof" | "_wtoi" | "tolower" | "toupper" | "towlower" | "towupper" | "isalnum" | "isalpha"
        | "isdigit" | "islower" | "isupper" | "isprint" | "isspace" | "isxdigit" | "iswdigit" | "iswspace"
        | "iscntrl" | "isgraph" | "ispunct"
        | "iswalpha" | "iswalnum" | "srand" | "rand_s" | "abs" | "llabs" | "_time64" | "_time32" | "_gmtime64" | "_localtime64" | "_mktime64"
        | "_mkgmtime64" | "_get_timezone" | "_get_daylight" | "_get_dstbias"
        | "asctime" | "_ftime64" | "getenv" | "_wgetenv" | "_putenv" | "_wputenv" | "_free_locale" | "_close" | "_isatty"
        | "_dup" | "_get_osfhandle" | "puts" | "putchar" | "fclose" | "fflush" | "fgetc" | "fgetwc" | "feof"
        | "ferror" | "clearerr" | "rewind" | "_fileno" | "_lock_file" | "_unlock_file" | "perror" | "remove" | "_wremove"
        | "_wrmdir" | "_chdir" | "_wchdir" | "_mkdir" | "nan" | "nanf"
        | "_dtest" | "_fdtest" | "_ldtest" | "__std_exception_destroy" | "_msize" | "_ctime64" => 1,
        "_set_abort_behavior" | "_register_onexit_function" | "_initterm" | "_initterm_e"
        | "calloc" | "_calloc_base" | "realloc" | "_aligned_malloc" | "strcmp" | "wcscmp" | "_stricmp" | "strcoll" | "wcscoll"
        | "_stricoll" | "_wcsicoll" | "_wcsicmp" | "strnlen" | "wcsnlen" | "__strncnt" | "strcpy" | "wcscpy" | "strcat" | "wcscat" | "strcspn" | "strspn" | "wcscspn" | "wcsspn"
        | "strpbrk" | "wcspbrk" | "_towlower_l" | "_towupper_l" | "_gmtime64_s" | "_localtime64_s" | "setlocale"
        | "_wsetlocale" | "_create_locale" | "_putenv_s" | "_wputenv_s" | "fopen" | "_wfopen"
        | "fputc" | "fputs" | "fputwc" | "fgetpos" | "fsetpos" | "ungetc" | "ungetwc" | "setbuf" | "ftell"
        | "_ftelli64" | "_access" | "_waccess" | "_wrename" | "_wchmod" | "_setmode" | "_open_osfhandle"
        | "_fdopen" | "_wgetcwd" | "_mktemp_s" | "_wmktemp_s"
        | "__std_exception_copy" | "_rotl" | "div"
        | "_difftime64" | "ldexp" | "scalbn" | "scalbnf" | "frexp" | "modf" | "modff"
        | "strchr" | "strrchr" | "wcschr" | "wcsrchr" | "strstr" | "wcsstr" => 2,
        "_set_errno" | "_set_doserrno" => 1,
        "_aligned_realloc" | "_aligned_offset_malloc"
        | "_recalloc" | "strcpy_s" | "wcscpy_s" | "strcat_s" | "wcscat_s" | "strncmp" | "wcsncmp" | "_strnicmp"
        | "_wcsnicmp" | "strncpy" | "wcsncpy" | "strncat" | "wcsncat" | "strtol" | "strtoul" | "strtoll" | "strtoull"
        | "_strtoui64" | "wcstol" | "wcstoul" | "wcstoll" | "wcstoull" | "_wcstoui64" | "_i64toa" | "_ui64toa" | "wcstombs"
        | "wcstok_s" | "_wcsicmp_l" | "_strcoll_l" | "_wcscoll_l" | "_stricoll_l" | "_wcsicoll_l" | "strerror_s" | "_wfullpath" | "_fullpath" | "_read"
        | "memcpy" | "memmove" | "memset" | "memcmp" | "memchr" | "_swab"
        | "_write" | "_lseek" | "_wgetdcwd" | "_fsopen" | "_wfsopen" | "freopen" | "_wfreopen" | "fseek" | "_fseeki64" | "fgets"
        | "_wassert" | "lldiv" | "imaxdiv"
        | "_open" | "_wopen" => 3,
        "_sopen" | "_wsopen" => 4,
        "iswupper" | "iswlower" | "iswascii" => 1,
        // The .NET runtime's (coreclr.dll, hostfxr.dll).
        "strtok_s" | "_wcserror_s" => 3,
        "strncat_s" | "wcsncat_s" => 4,
        "_invoke_watson" => 5,
        "strtod" | "strtof" | "wcstod" | "wcstof" => 2,
        "_strtod_l" | "_strtof_l" | "_wcstod_l" | "_wcstof_l" => 3,
        "fwrite" | "fread" | "mbsrtowcs" | "setvbuf" | "_get_stream_buffer_pointers"
        | "qsort" | "strftime" | "wcsftime" => 4,
        "_sopen_s" | "_wsopen_s" | "bsearch" | "_Strftime" | "_Wcsftime"
        | "__stdio_common_vfprintf" | "__stdio_common_vfwprintf" | "__stdio_common_vfprintf_s"
        | "__stdio_common_vfwprintf_s" | "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => 5,
        "_beginthreadex" | "__stdio_common_vsprintf" | "__stdio_common_vswprintf" | "__stdio_common_vsprintf_s"
        | "__stdio_common_vswprintf_s" | "__stdio_common_vsscanf" | "__stdio_common_vswscanf"
        | "__stdio_common_vsprintf_p" | "__stdio_common_vswprintf_p" => 6,
        "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" => 7,
        "_splitpath_s" | "_wsplitpath_s" => 9,
        "_seh_filter_exe" | "_seh_filter_dll" => 2,
        "getenv_s" | "_wgetenv_s" | "memcpy_s" | "wmemcpy_s" | "strncpy_s" | "wcsncpy_s" => 4,
        "_makepath_s" | "_wsopen_dispatch" | "_sopen_dispatch" => 6,
        _ => return io::arg_count(name)
            .or_else(|| stat::arg_count(name)).or_else(|| runtime::arg_count(name)).or_else(|| process::arg_count(name))
            .or_else(|| wctype::arg_count(name)).or_else(|| mbstate::arg_count(name)).or_else(|| cwd::arg_count(name))
            .or_else(|| secure::arg_count(name)).or_else(|| jump::arg_count(name))
            .or_else(|| makepath::arg_count(name)).or_else(|| conformance_arg_count(name)),
    })
}

fn state<R>(ctx: &ApiContext, f: impl FnOnce(&mut State) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    // (Before the first look at its descriptors: those its parent gave.)
    if !shared.ucrt.adopted {
        inherit::adopt(&mut shared);
    }
    f(&mut shared.ucrt)
}

fn alloc(ctx: &ApiContext, size: u64) -> u32 {
    if size > u32::MAX as u64 {
        return 0;
    }
    ctx.shared.borrow_mut().heap.alloc(size as u32).unwrap_or(0)
}

/// A heap block a program asked for (malloc, calloc, realloc): the heap
/// grows for it when full (#157).
fn alloc_grow(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> u32 {
    if size > u32::MAX as u64 {
        return 0;
    }
    crate::win32::vmem::heap_alloc(ctx, memory, size as u32).unwrap_or(0)
}

/// `malloc`'s block: a small one of a 64-bit program from the lists its
/// own code takes from and frees to (`crt_pool`, #3028), else `alloc_grow`.
fn small_or_grow(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> u32 {
    match crate::win32::crt_pool::alloc(ctx, memory, size) {
        Some(block) => block,
        None => alloc_grow(ctx, memory, size),
    }
}

/// A program's pointer as one of the heap's blocks, which are all below
/// 4 GiB: `None` for one above, whose low half may be another block of
/// the heap's (#2028).
fn heap_block(va: u64) -> Option<u32> {
    u32::try_from(va).ok()
}

fn release(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

/// The calling thread's `errno` (at the address) and `_doserrno` (4 bytes
/// on), made on its first use: each thread has its own, as in Windows' C
/// runtimes (one thread's failed call does not change what another reads
/// back). Every C runtime of a process (MSVCRT's, the older ones', the
/// UCRT's) shares them. After them the thread's other C runtime
/// variables: the pointers of the exception a signal handler runs for
/// (`__pxcptinfoptrs`, 8 bytes on) and its floating-point code
/// (`__fpecode`, 16 bytes on; #332).
pub(crate) fn errno_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    // (Kept with the heap, where a 64-bit program's `_errno` finds it
    // without the process's lock: `lockless::heap_call`, #213.)
    let thread = memory.current_thread();
    let heap = ctx.shared.borrow().heap.same();
    if let Some(va) = heap.errno_of(thread) {
        return va;
    }
    let va = alloc(ctx, ERRNO_BLOCK);
    let _ = memory.write_bytes(va, &[0; ERRNO_BLOCK as usize]);
    heap.set_errno_of(thread, Some(va));
    va
}

/// The size of a thread's block of C runtime variables (`errno_block`).
const ERRNO_BLOCK: u64 = 32;

/// The calling thread's `errno` of NTDLL, which has its own: no C runtime
/// sets it, and NTDLL's functions set no runtime's (#2489).
pub(crate) fn ntdll_errno(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    errno_block(ctx, memory) + 24
}

/// `call` made as NTDLL makes it, which has no locale and sets no C
/// runtime's `errno`: in the "C" locale, the runtime's `errno` and
/// `_doserrno` as they were afterwards. Gives the `errno` the call set
/// too (0: none).
pub(crate) fn as_ntdll<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: impl FnOnce(&mut dyn GuestMemory) -> R) -> (R, u32) {
    let block = errno_block(ctx, memory);
    let before = memory.read_u64(block).unwrap_or(0);
    let _ = memory.write_u32(block, 0);
    let locales = (crt_ctype(ctx, memory) != locale::Ctype::C).then(|| state(ctx, |s| core::mem::take(&mut s.locales)));
    let result = call(memory);
    if let Some(locales) = locales {
        state(ctx, |s| s.locales = locales);
    }
    let error = memory.read_u32(block).unwrap_or(0);
    let _ = memory.write_u64(block, before);
    (result, error)
}

/// A thread has ended: its `errno` goes, and its signal handlers.
pub fn thread_exited(ctx: &ApiContext, thread: u32) {
    state(ctx, |s| {
        s.thread_signals.retain(|&(owner, _), _| owner != thread);
        s.fp_words.remove(&thread);
        s.invalid.thread_exited(thread);
        s.locales.thread_exited(thread);
    });
    let gone = ctx.shared.borrow().heap.set_errno_of(thread, None);
    if let Some(va) = gone {
        release(ctx, va);
    }
}

/// EILSEQ: a character the locale cannot convert.
pub(crate) const EILSEQ: u32 = 42;

/// How the C locale converts wide text to narrow now (setlocale's
/// LC_CTYPE, #782).
/// An option bit of OTW's own for `__stdio_common_vfwprintf`: the call
/// is MSVCRT.DLL's `fwprintf` (or `_fwprintf_l`), whose wide output to a
/// narrow stream is converted as MSVCRT converts it (#915).
pub(crate) const MSVCRT_STREAM: u64 = 1 << 62;

pub(crate) fn crt_ctype(ctx: &ApiContext, memory: &dyn GuestMemory) -> locale::Ctype {
    let thread = memory.current_thread();
    state(ctx, |s| s.locales.of(thread).ctype())
}

/// How the locale setlocale chose writes its numbers (localeconv, #2924).
pub(crate) fn crt_numeric(ctx: &ApiContext, memory: &dyn GuestMemory) -> locale::Numeric {
    let thread = memory.current_thread();
    state(ctx, |s| s.locales.of(thread).numeric())
}

pub(crate) use numtext::{point as decimal_point, read_as_c};

/// `tolower(c)` and `toupper(c)` in the locale setlocale chose.
pub(crate) fn changed_case(ctx: &ApiContext, memory: &dyn GuestMemory, c: u32, lower: bool) -> u32 {
    chartypes::changed_case(ctx, memory, c, lower)
}

/// The entry of `c` in the type table of the locale setlocale chose.
pub(crate) fn character_type(ctx: &ApiContext, memory: &dyn GuestMemory, c: u32) -> u32 {
    chartypes::types(ctx, memory, c, 0).into()
}

/// How a `_locale_t` given to an `_l` function converts (#796): NULL is
/// the current locale. (A locale is a block of OTW's heap: a pointer
/// above 4 GiB is none of them, whatever is at its low half, #2247.)
pub(crate) fn ctype_of(ctx: &ApiContext, memory: &dyn GuestMemory, locale: u64) -> locale::Ctype {
    localedata::ctype_at(ctx, locale).unwrap_or_else(|| crt_ctype(ctx, memory))
}

pub(crate) fn set_errno(ctx: &ApiContext, memory: &mut dyn GuestMemory, value: u32) {
    let block = errno_block(ctx, memory);
    let _ = memory.write_u32(block, value);
}

/// A call failed with Win32 error `error`: `_doserrno` is it, and `errno`
/// what the C runtime makes of it (`_dosmaperr`). Gives the errno.
pub(crate) fn set_dos_error(ctx: &ApiContext, memory: &mut dyn GuestMemory, error: u32) -> u32 {
    let errno = dosmaperr(error);
    let block = errno_block(ctx, memory);
    let _ = memory.write_u32(block, errno);
    let _ = memory.write_u32(block + 4, error);
    errno
}

/// The errno for a Win32 error, by the C runtime's own table
/// (`_dosmaperr`): EINVAL for an error it does not list.
pub(crate) fn dosmaperr(error: u32) -> u32 {
    const E2BIG: u32 = 7;
    const ENOEXEC: u32 = 8;
    const ECHILD: u32 = 10;
    const EAGAIN: u32 = 11;
    const ENOMEM: u32 = 12;
    const EEXIST: u32 = 17;
    const EXDEV: u32 = 18;
    const EMFILE: u32 = 24;
    const ENOSPC: u32 = 28;
    const EPIPE: u32 = 32;
    const ENOTEMPTY: u32 = 41;
    match error {
        // FILE_NOT_FOUND, PATH_NOT_FOUND, INVALID_DRIVE, NO_MORE_FILES,
        // BAD_NETPATH, BAD_NET_NAME, BAD_PATHNAME, FILENAME_EXCED_RANGE.
        2 | 3 | 15 | 18 | 53 | 67 | 161 | 206 => ENOENT,
        4 => EMFILE,
        // ACCESS_DENIED, CURRENT_DIRECTORY, NETWORK_ACCESS_DENIED,
        // CANNOT_MAKE, FAIL_I24, DRIVE_LOCKED, SEEK_ON_DEVICE, NOT_LOCKED,
        // LOCK_FAILED, and WRITE_PROTECT to SHARING_BUFFER_EXCEEDED
        // (sharing and lock violations among them).
        5 | 16 | 65 | 82 | 83 | 108 | 132 | 158 | 167 | 19..=36 => EACCES,
        // INVALID_HANDLE, INVALID_TARGET_HANDLE, DIRECT_ACCESS_HANDLE.
        6 | 114 | 130 => EBADF,
        // ARENA_TRASHED, NOT_ENOUGH_MEMORY, INVALID_BLOCK, NOT_ENOUGH_QUOTA.
        7 | 8 | 9 | 1816 => ENOMEM,
        10 => E2BIG,
        // BAD_FORMAT, and INVALID_STARTING_CODESEG to INFLOOP_IN_RELOC_CHAIN.
        11 | 188..=202 => ENOEXEC,
        17 => EXDEV,
        // FILE_EXISTS, ALREADY_EXISTS.
        80 | 183 => EEXIST,
        // NO_PROC_SLOTS, MAX_THRDS_REACHED, NESTING_NOT_ALLOWED.
        89 | 164 | 215 => EAGAIN,
        109 => EPIPE,
        112 => ENOSPC,
        // WAIT_NO_CHILDREN, CHILD_NOT_COMPLETE.
        128 | 129 => ECHILD,
        145 => ENOTEMPTY,
        _ => EINVAL,
    }
}

/// The Win32 error for a failed host file operation.
pub(crate) fn win32_error_of(error: &std::io::Error) -> u32 {
    match error.kind() {
        std::io::ErrorKind::NotFound => 2,
        std::io::ErrorKind::PermissionDenied => 5,
        std::io::ErrorKind::AlreadyExists => 183,
        // An in-memory file grown past what OTW can give.
        std::io::ErrorKind::OutOfMemory => 112, // ERROR_DISK_FULL
        _ => 31, // ERROR_GEN_FAILURE
    }
}

/// A zeroed block made once and kept for the process's life.
fn static_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: &str, size: u32) -> u32 {
    if let Some(&va) = state(ctx, |s| s.statics.get(key).copied()).as_ref() {
        return va;
    }
    let va = alloc(ctx, size as u64);
    let _ = memory.write_bytes(va, &vec![0; size as usize]);
    state(ctx, |s| s.statics.insert(key.into(), va));
    va
}

/// A string made once and kept (static results such as `strerror`'s).
fn static_cstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u8]) -> u32 {
    // (By its bytes: two texts in the code page are not one, #783.)
    let key = format!("a:{text:?}");
    if let Some(va) = state(ctx, |s| s.strings.get(&key).copied()) {
        return va;
    }
    let va = alloc(ctx, text.len() as u64 + 1);
    put_c(memory, va, text);
    state(ctx, |s| s.strings.insert(key, va));
    va
}

fn static_wstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u16]) -> u32 {
    let key = format!("w:{}", String::from_utf16_lossy(text));
    if let Some(va) = state(ctx, |s| s.strings.get(&key).copied()) {
        return va;
    }
    let va = alloc(ctx, text.len() as u64 * 2 + 2);
    put_w(memory, va, text);
    state(ctx, |s| s.strings.insert(key, va));
    va
}

/// A NUL-terminated string of `unit`-byte characters at a 64-bit address,
/// read a page at a time so that neither its length nor the end of its
/// mapping cuts it short.
fn units_until_nul(memory: &mut dyn GuestMemory, va: u64, unit: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    if va == 0 {
        return bytes;
    }
    let mut at = va;
    while bytes.len() < 1 << 26 {
        let length = (0x1000 - (at & 0xFFF)) as usize;
        let length = if length < unit { unit } else { length - length % unit };
        // A mapping smaller than a page: fall back to short reads.
        let Some(chunk) = [length, 64.min(length), unit].into_iter().find_map(|n| memory.read_bytes_at(at, n)) else {
            break;
        };
        let length = chunk.len();
        if let Some(end) = chunk.chunks_exact(unit).position(|c| c.iter().all(|&b| b == 0)) {
            bytes.extend_from_slice(&chunk[..end * unit]);
            return bytes;
        }
        bytes.extend_from_slice(&chunk);
        at += length as u64;
    }
    bytes
}

pub fn cstr(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    units_until_nul(memory, va, 1)
}

pub(crate) fn wstr(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    units_until_nul(memory, va, 2).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// (`va` whole: a 64-bit program's buffer may be above 4 GiB, #2028.)
fn put_c(memory: &mut dyn GuestMemory, va: impl Into<u64>, text: &[u8]) {
    let mut bytes = text.to_vec();
    bytes.push(0);
    let _ = memory.write_bytes_at(va.into(), &bytes);
}

fn put_w(memory: &mut dyn GuestMemory, va: impl Into<u64>, text: &[u16]) {
    unicode::write_wide_at(memory, va.into(), text, true);
}

fn units_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

fn read_units(memory: &mut dyn GuestMemory, va: u64, count: usize, wide: bool) -> Vec<u16> {
    if wide {
        let bytes = memory.read_bytes_at(va, count * 2).unwrap_or_default();
        bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    } else {
        memory.read_bytes_at(va, count).unwrap_or_default().into_iter().map(u16::from).collect()
    }
}

/// Floating-point argument `fp_ordinal` (`XMM` slot on x64, `D0..D7` on ARM64).
fn f64_arg(memory: &mut dyn GuestMemory, fp_ordinal: usize) -> f64 {
    f64::from_bits(memory.xmm(fp_ordinal))
}

/// Single-precision argument `fp_ordinal` (`XMM` slot on x64, `S0..S7` on ARM64).
fn f32_arg(memory: &mut dyn GuestMemory, fp_ordinal: usize) -> f32 {
    f32::from_bits(memory.xmm(fp_ordinal) as u32)
}

const ERRORS: &[&str] = &[
    "No error", "Operation not permitted", "No such file or directory", "No such process", "Interrupted function call",
    "Input/output error", "No such device or address", "Arg list too long", "Exec format error", "Bad file descriptor",
    "No child processes", "Resource temporarily unavailable", "Not enough space", "Permission denied", "Bad address",
    "Unknown error", "Resource device", "File exists", "Improper link", "No such device", "Not a directory",
    "Is a directory", "Invalid argument", "Too many open files in system", "Too many open files",
    "Inappropriate I/O control operation", "Unknown error", "File too large", "No space left on device",
    "Invalid seek", "Read-only file system", "Too many links", "Broken pipe", "Domain error", "Result too large",
    "Unknown error", "Resource deadlock avoided", "Unknown error", "Filename too long", "No locks available",
    "Function not implemented", "Directory not empty", "Illegal byte sequence",
];

/// The C library's error messages by errno, as MSVCRT exports them
/// (`_sys_errlist`, `_sys_nerr` long).
pub const ERROR_MESSAGES: &[&str] = ERRORS;

fn error_text(code: u32) -> &'static str {
    ERRORS.get(code as usize).copied().unwrap_or("Unknown error")
}
