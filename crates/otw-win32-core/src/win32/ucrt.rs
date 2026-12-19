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
    win32::{crt, security::FileOp, unicode, ApiContext, ApiOutcome, GuestMemory},
};

mod io;
pub mod locale;
#[cfg(test)]
mod locale_tests;
mod process;
mod stat;
pub mod runtime;
mod streambuf;
#[cfg(test)]
mod streambuf_tests;
mod textmode;
#[cfg(test)]
mod textmode_tests;
pub mod x86;

pub(crate) use io::msvcrt_iob;
pub(crate) use runtime::{release_scratch, scratch, static_slot, static_text};

/// OTW_TRACE_PRINTF: log what the printf family formats. Read once (#173).
fn trace_printf() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_PRINTF").is_some())
}

const EINVAL: u32 = 22;
const ERANGE: u32 = 34;
const ENOENT: u32 = 2;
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
    atexit: Vec<u64>,
    streams: HashMap<u32, Stream>,
    /// The streams' buffers (#999), by stream; one not here is empty.
    buffers: HashMap<u32, streambuf::StreamBuffer>,
    fds: HashMap<i32, Fd>,
    /// The descriptors' translation modes (#942); one not here is text.
    fd_text: HashMap<i32, FdText>,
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
    /// `_set_thread_local_invalid_parameter_handler`'s handler.
    thread_parameter_handler: u64,
    /// `_umask`'s mask.
    umask: u32,
    /// The streams `_popen` made and the process handle of each (`process`).
    popen: HashMap<u32, u32>,
    /// setlocale's locales (`locale`): LC_CTYPE converts wide text to
    /// narrow (#782).
    pub(crate) locales: locale::Locales,
    /// The locales `_create_locale` and `_get_current_locale` made and
    /// `_free_locale` has not freed, by their address: how each converts
    /// (#796).
    created: HashMap<u32, locale::Ctype>,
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

/// Whether `name` is one of the maths functions.
pub fn is_math(name: &str) -> bool {
    math_args(name.strip_prefix("_o_").unwrap_or(name)).is_some()
}

/// What the UCRT exports under a second name.
fn alias(name: &str) -> &str {
    match name {
        "_strtoi64" => "strtoll",
        "_wcstoi64" => "wcstoll",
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
    if let Some(count) = crate::win32::console::conio::arg_count(name) {
        return Some(count);
    }
    Some(match name {
        "_get_initial_narrow_environment" | "_get_initial_wide_environment" | "__p___argc" | "__p___argv"
        | "__p___wargv" | "__p__environ" | "__p__wenviron" | "__p__commode" | "__p__fmode" | "_fpreset"
        | "_get_wide_winmain_command_line" | "__p__acmdln" | "__p__wcmdln"
        | "_get_narrow_winmain_command_line" | "_initialize_narrow_environment" | "_initialize_wide_environment"
        | "_cexit" | "_c_exit" | "abort" | "terminate" | "_errno" | "__doserrno" | "_invalid_parameter_noinfo"
        | "_invalid_parameter_noinfo_noreturn" | "_purecall" | "localeconv" | "__pctype_func" | "___lc_codepage_func"
        | "___lc_collate_cp_func" | "___lc_locale_name_func" | "___mb_cur_max_func" | "_lock_locales"
        | "_unlock_locales" | "rand" | "clock" | "_tzset" | "__timezone" | "__tzname" | "__daylight" | "__dstbias" | "_getpid"
        | "_clearfp" | "_getdrives" | "_resetstkoflw" | "fegetround" | "_Getdays" | "_Getmonths" | "_Gettnames"
        | "_W_Getdays" | "_W_Getmonths" | "_W_Gettnames" | "_endthreadex" | "_get_invalid_parameter_handler"
        | "__acrt_iob_func" | "_set_app_type" | "_configure_narrow_argv" | "_configure_wide_argv" | "_set_fmode"
        | "_configthreadlocale" | "_set_new_mode" | "__setusermatherr" | "_set_invalid_parameter_handler"
        | "_register_thread_local_exe_atexit_callback" | "_callnewh" | "_set_new_handler" | "_initialize_onexit_table"
        | "_execute_onexit_table" | "_crt_atexit" | "exit" | "_exit" | "malloc" | "_malloc_base" | "free"
        | "_free_base" | "_aligned_free" | "strlen" | "wcslen" | "_strdup" | "_wcsdup" | "strerror" | "atoi" | "atol"
        | "_atoi64" | "atof" | "_wtoi" | "tolower" | "toupper" | "towlower" | "towupper" | "isalnum" | "isalpha"
        | "isdigit" | "islower" | "isupper" | "isprint" | "isspace" | "isxdigit" | "iswdigit" | "iswspace"
        | "iscntrl" | "isgraph" | "ispunct"
        | "iswalpha" | "srand" | "rand_s" | "abs" | "llabs" | "_time64" | "_gmtime64" | "_localtime64" | "_mktime64"
        | "_mkgmtime64" | "_get_timezone" | "_get_daylight" | "_get_dstbias"
        | "asctime" | "_ftime64" | "getenv" | "_wgetenv" | "_putenv" | "_wputenv" | "_free_locale" | "_close" | "_isatty"
        | "_dup" | "_get_osfhandle" | "puts" | "putchar" | "fclose" | "fflush" | "fgetc" | "fgetwc" | "feof"
        | "ferror" | "clearerr" | "rewind" | "_fileno" | "_lock_file" | "_unlock_file" | "perror" | "remove" | "_wremove"
        | "_wrmdir" | "_chdir" | "_wchdir" | "_mkdir" | "fesetround" | "_wcslwr" | "nan" | "nanf"
        | "_dtest" | "_fdtest" | "_ldtest" | "__std_exception_destroy" | "_msize" | "_ctime64" => 1,
        "_set_abort_behavior" | "_register_onexit_function" | "_initterm" | "_initterm_e"
        | "calloc" | "_calloc_base" | "realloc" | "_aligned_malloc" | "strcmp" | "wcscmp" | "_stricmp" | "strcoll" | "wcscoll"
        | "_stricoll" | "_wcsicoll" | "_wcsicmp" | "strnlen" | "wcsnlen" | "__strncnt" | "strcpy" | "wcscpy" | "strcat" | "strcspn" | "strspn"
        | "strpbrk" | "wcspbrk" | "_towlower_l" | "_towupper_l" | "_gmtime64_s" | "_localtime64_s" | "setlocale"
        | "_wsetlocale" | "_create_locale" | "_putenv_s" | "_wputenv_s" | "fopen" | "_wfopen"
        | "fputc" | "fputs" | "fputwc" | "fgetpos" | "fsetpos" | "ungetc" | "ungetwc" | "setbuf" | "ftell"
        | "_ftelli64" | "_access" | "_waccess" | "_wrename" | "_wchmod" | "_setmode" | "_open_osfhandle"
        | "_fdopen" | "_wgetcwd" | "_mktemp_s" | "_wmktemp_s"
        | "_chsize" | "__std_exception_copy" | "_rotl" | "div"
        | "_difftime64" | "_wcsupr_s" | "ldexp" | "scalbn" | "scalbnf" | "frexp" | "modf" | "modff"
        | "_control87" | "strchr" | "strrchr" | "wcschr" | "wcsrchr" | "strstr" | "wcsstr" => 2,
        "_set_errno" | "_set_doserrno" => 1,
        "_aligned_realloc" | "_aligned_offset_malloc"
        | "_recalloc" | "strcpy_s" | "wcscpy_s" | "strcat_s" | "wcscat_s" | "strncmp" | "wcsncmp" | "_strnicmp"
        | "_wcsnicmp" | "strncpy" | "wcsncpy" | "strncat" | "strtol" | "strtoul" | "strtoll" | "strtoull"
        | "_strtoui64" | "wcstol" | "wcstoul" | "wcstoll" | "wcstoull" | "_wcstoui64" | "_i64toa" | "_ui64toa" | "wcstombs"
        | "wcstok_s" | "_wcsicmp_l" | "_strcoll_l" | "_wcscoll_l" | "_stricoll_l" | "_wcsicoll_l" | "strerror_s" | "_wfullpath" | "_fullpath" | "_read"
        | "memcpy" | "memmove" | "memset" | "memcmp" | "memchr" | "_swab"
        | "_write" | "_lseek" | "_wgetdcwd" | "_fsopen" | "_wfsopen" | "freopen" | "_wfreopen" | "fseek" | "_fseeki64" | "fgets"
        | "_wassert" | "_controlfp_s" | "lldiv" | "imaxdiv" | "_mbsdec"
        | "_open" | "_wopen" => 3,
        "_mbsinc" | "iswupper" | "iswlower" | "iswascii" => 1,
        // The .NET runtime's (coreclr.dll, hostfxr.dll).
        "strtok_s" | "_wcserror_s" => 3,
        "strncat_s" | "wcsncat_s" | "_ltow_s" | "_itow_s" | "_itoa_s" | "_ultow_s" | "_ui64tow_s" => 4,
        "_invoke_watson" => 5,
        "strtod" | "strtof" | "wcstod" | "wcstof" => 2,
        "fwrite" | "fread" | "_ltoa_s" | "_i64tow_s" | "mbsrtowcs" | "setvbuf" | "_get_stream_buffer_pointers"
        | "qsort" | "strftime" | "wcsftime" => 4,
        "_sopen_s" | "_wsopen_s" | "bsearch" | "_Strftime" | "_Wcsftime"
        | "__stdio_common_vfprintf" | "__stdio_common_vfwprintf" | "__stdio_common_vfprintf_s"
        | "__stdio_common_vfwprintf_s" | "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => 5,
        "_beginthreadex" | "__stdio_common_vsprintf" | "__stdio_common_vswprintf" | "__stdio_common_vsprintf_s"
        | "__stdio_common_vswprintf_s" | "__stdio_common_vsscanf" | "__stdio_common_vswscanf" => 6,
        "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" => 7,
        "_splitpath_s" | "_wsplitpath_s" => 9,
        "_seh_filter_exe" | "_seh_filter_dll" => 2,
        "getenv_s" | "_wgetenv_s" | "memcpy_s" | "wmemcpy_s" | "strncpy_s" | "wcsncpy_s" => 4,
        "_makepath_s" | "_wsopen_dispatch" | "_sopen_dispatch" => 6,
        _ => return io::arg_count(name)
            .or_else(|| stat::arg_count(name)).or_else(|| runtime::arg_count(name)).or_else(|| process::arg_count(name)),
    })
}

fn state<R>(ctx: &ApiContext, f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut ctx.shared.borrow_mut().ucrt)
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
const ERRNO_BLOCK: u64 = 24;

/// A thread has ended: its `errno` goes, and its signal handlers.
pub fn thread_exited(ctx: &ApiContext, thread: u32) {
    state(ctx, |s| s.thread_signals.retain(|&(owner, _), _| owner != thread));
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

pub(crate) fn crt_ctype(ctx: &ApiContext) -> locale::Ctype {
    state(ctx, |s| s.locales.ctype())
}

/// How a `_locale_t` given to an `_l` function converts (#796): NULL is
/// the current locale.
pub(crate) fn ctype_of(ctx: &ApiContext, locale: u64) -> locale::Ctype {
    state(ctx, |s| s.created.get(&(locale as u32)).copied().unwrap_or_else(|| s.locales.ctype()))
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

fn cstr(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    units_until_nul(memory, va, 1)
}

fn wstr(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    units_until_nul(memory, va, 2).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn put_c(memory: &mut dyn GuestMemory, va: u32, text: &[u8]) {
    let mut bytes = text.to_vec();
    bytes.push(0);
    let _ = memory.write_bytes(va, &bytes);
}

fn put_w(memory: &mut dyn GuestMemory, va: u32, text: &[u16]) {
    unicode::write_wide(memory, va, text, true);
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

// ── Character classes of the "C" locale ──────────────────────────────────

const UPPER: u16 = 0x1;
const LOWER: u16 = 0x2;
const DIGIT: u16 = 0x4;
const SPACE: u16 = 0x8;
const PUNCT: u16 = 0x10;
const CONTROL: u16 = 0x20;
const BLANK: u16 = 0x40;
const HEX: u16 = 0x80;
const ALPHA: u16 = 0x100;

fn ctype(c: u32) -> u16 {
    let Ok(b) = u8::try_from(c) else { return 0 };
    let mut flags = 0;
    if b.is_ascii_uppercase() {
        flags |= UPPER | ALPHA;
    }
    if b.is_ascii_lowercase() {
        flags |= LOWER | ALPHA;
    }
    if b.is_ascii_digit() {
        flags |= DIGIT;
    }
    if b.is_ascii_hexdigit() {
        flags |= HEX;
    }
    if matches!(b, b' ' | b'\t'..=b'\r') {
        flags |= SPACE;
    }
    if matches!(b, b' ' | b'\t') {
        flags |= BLANK;
    }
    if b < 0x20 || b == 0x7F {
        flags |= CONTROL;
    }
    if b.is_ascii_punctuation() {
        flags |= PUNCT;
    }
    flags
}

fn lower_unit(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut l = c.to_lowercase();
            if l.len() == 1 { l.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

fn upper_unit(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut u = c.to_uppercase();
            if u.len() == 1 { u.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

// ── Number parsing ───────────────────────────────────────────────────────

/// Parse an integer as strtol does: (magnitude, negative, consumed,
/// overflowed past u64).
fn parse_integer(text: &[u16], base: u32) -> (u64, bool, usize, bool) {
    let mut i = 0;
    while i < text.len() && is_space(text[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'-' as u16 || text[i] == b'+' as u16) {
        negative = text[i] == b'-' as u16;
        i += 1;
    }
    let mut base = base;
    let at = |k: usize| text.get(k).copied().unwrap_or(0);
    if (base == 0 || base == 16) && at(i) == b'0' as u16 && (at(i + 1) | 0x20) == b'x' as u16 && digit(at(i + 2), 16).is_some() {
        i += 2;
        base = 16;
    } else if base == 0 && at(i) == b'0' as u16 {
        base = 8;
    } else if base == 0 {
        base = 10;
    }
    if !(2..=36).contains(&base) {
        return (0, false, 0, false);
    }
    let start = i;
    let mut value: u64 = 0;
    let mut overflow = false;
    while let Some(d) = digit(at(i), base) {
        match value.checked_mul(base as u64).and_then(|v| v.checked_add(d as u64)) {
            Some(v) => value = v,
            None => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return (0, false, 0, false);
    }
    (value, negative, i, overflow)
}

fn digit(unit: u16, base: u32) -> Option<u32> {
    char::from_u32(unit as u32)?.to_digit(base)
}

fn is_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09..=0x0D)
}

/// Parse a floating-point number as strtod does: (value, consumed).
fn parse_float(text: &[u16]) -> (f64, usize) {
    let mut i = 0;
    while i < text.len() && is_space(text[i]) {
        i += 1;
    }
    let start = i;
    let mut s = String::new();
    let at = |k: usize| text.get(k).map(|&u| (u as u8 as char).to_ascii_lowercase()).unwrap_or('\0');
    if at(i) == '+' || at(i) == '-' {
        s.push(at(i));
        i += 1;
    }
    let word = |i: usize, w: &str| w.chars().enumerate().all(|(k, c)| at(i + k) == c);
    if word(i, "infinity") {
        return (if s == "-" { f64::NEG_INFINITY } else { f64::INFINITY }, i + 8);
    }
    if word(i, "inf") {
        return (if s == "-" { f64::NEG_INFINITY } else { f64::INFINITY }, i + 3);
    }
    if word(i, "nan") {
        return (f64::NAN, i + 3);
    }
    let mut digits = 0;
    while at(i).is_ascii_digit() {
        s.push(at(i));
        i += 1;
        digits += 1;
    }
    if at(i) == '.' {
        s.push('.');
        i += 1;
        while at(i).is_ascii_digit() {
            s.push(at(i));
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    if at(i) == 'e' {
        let mut j = i + 1;
        let mut exponent = String::from("e");
        if at(j) == '+' || at(j) == '-' {
            exponent.push(at(j));
            j += 1;
        }
        if at(j).is_ascii_digit() {
            while at(j).is_ascii_digit() {
                exponent.push(at(j));
                j += 1;
            }
            s.push_str(&exponent);
            i = j;
        }
    }
    let _ = start;
    (s.parse().unwrap_or(0.0), i)
}

// ── Formatted output ─────────────────────────────────────────────────────

/// Pointer-sized slots of a `va_list`.
struct VaList {
    at: u32,
    slot: u32,
}

impl VaList {
    fn next(&mut self, memory: &mut dyn GuestMemory, size: u32) -> u64 {
        let value = if size == 8 || self.slot == 8 {
            memory.read_u64(self.at).unwrap_or(0)
        } else {
            memory.read_u32(self.at).unwrap_or(0) as u64
        };
        self.at += size.max(self.slot);
        value
    }
}

fn pad(out: &mut Vec<u16>, body: &[u16], width: usize, left: bool, zero_after: Option<usize>) {
    let fill = width.saturating_sub(body.len());
    if left {
        out.extend_from_slice(body);
        out.extend(std::iter::repeat_n(b' ' as u16, fill));
    } else if let Some(prefix) = zero_after {
        out.extend_from_slice(&body[..prefix]);
        out.extend(std::iter::repeat_n(b'0' as u16, fill));
        out.extend_from_slice(&body[prefix..]);
    } else {
        out.extend(std::iter::repeat_n(b' ' as u16, fill));
        out.extend_from_slice(body);
    }
}

fn ascii(text: &str) -> Vec<u16> {
    text.bytes().map(u16::from).collect()
}

/// Format a floating-point number for %e, %f, %g, %a.
fn format_float(value: f64, conversion: u8, precision: Option<usize>, alternate: bool) -> String {
    // Rust's formatting takes a precision of at most 65535 (a larger one
    // panics); a double has 17 significant digits, the rest are zeros.
    let precision = precision.map(|p| p.min(FLOAT_PRECISION_LARGEST));
    let upper = conversion.is_ascii_uppercase();
    let lowered = conversion.to_ascii_lowercase();
    if value.is_nan() {
        let text = if value.is_sign_negative() { "-nan(ind)" } else { "nan" };
        return if upper { text.to_uppercase() } else { text.into() };
    }
    if value.is_infinite() {
        let text = if value < 0.0 { "-inf" } else { "inf" };
        return if upper { text.to_uppercase() } else { text.into() };
    }
    let exp_form = |v: f64, p: usize| {
        let text = format!("{:.*e}", p, v);
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        let mut mantissa = mantissa.to_string();
        if alternate && p == 0 {
            mantissa.push('.');
        }
        format!("{mantissa}e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs())
    };
    let text = match lowered {
        b'f' => {
            let mut text = format!("{:.*}", precision.unwrap_or(6), value);
            if alternate && precision == Some(0) {
                text.push('.');
            }
            text
        }
        b'e' => exp_form(value, precision.unwrap_or(6)),
        b'a' => {
            // Hexadecimal: 0x1.hhhp+d.
            let bits = value.to_bits();
            let negative = bits >> 63 != 0;
            let exponent = ((bits >> 52) & 0x7FF) as i32;
            let mantissa = bits & ((1 << 52) - 1);
            let (lead, exponent) = if exponent == 0 {
                (0, if mantissa == 0 { 0 } else { -1022 })
            } else {
                (1, exponent - 1023)
            };
            let mut hex = format!("{mantissa:013x}");
            match precision {
                Some(p) => hex.truncate(p),
                None => {
                    while hex.ends_with('0') {
                        hex.pop();
                    }
                }
            }
            let dot = if hex.is_empty() && !alternate { "" } else { "." };
            format!("{}0x{lead}{dot}{hex}p{}{}", if negative { "-" } else { "" }, if exponent < 0 { '-' } else { '+' }, exponent.abs())
        }
        _ => {
            // %g: %e or %f by the exponent, trailing zeros removed.
            let p = match precision {
                Some(0) => 1,
                Some(p) => p,
                None => 6,
            };
            if value == 0.0 {
                let mut text = format!("{:.*}", if alternate { p - 1 } else { 0 }, value);
                if alternate && p == 1 {
                    text.push('.');
                }
                return text;
            }
            let probe = format!("{:.*e}", p - 1, value);
            let exponent: i32 = probe.split_once('e').map(|(_, e)| e.parse().unwrap_or(0)).unwrap_or(0);
            let mut text = if exponent < -4 || exponent >= p as i32 {
                exp_form(value, p - 1)
            } else {
                format!("{:.*}", (p as i32 - 1 - exponent).max(0) as usize, value)
            };
            if !alternate {
                let (number, suffix) = match text.find('e') {
                    Some(e) => (text[..e].to_string(), text[e..].to_string()),
                    None => (text.clone(), String::new()),
                };
                let mut number = number;
                if number.contains('.') {
                    while number.ends_with('0') {
                        number.pop();
                    }
                    if number.ends_with('.') {
                        number.pop();
                    }
                }
                text = number + &suffix;
            }
            text
        }
    };
    if upper { text.to_uppercase() } else { text }
}

/// The widest field (`%*d`, `%.*f`) printf makes: a million characters.
/// Microsoft's takes up to INT_MAX and writes the padding as it goes; OTW
/// makes the text first, and a width a program got wrong (2^31) would be
/// gigabytes of it (#348).
const PRINTF_LARGEST: usize = 1 << 20;

/// The most digits after the point a float is formatted with.
const FLOAT_PRECISION_LARGEST: usize = u16::MAX as usize;

/// Format `format` (code units; `wide` says whether the output is wide)
/// with arguments from `va`. `legacy_wide` makes %s and %c mean wide in a
/// wide format, as in the Microsoft C library by default. Narrow output
/// has a wide string or character (`%ls`, `%lc`) in the C locale's
/// LC_CTYPE (`ctype`): one it cannot convert ends it, Err with what was
/// made until then (printf gives -1, #782). Wide output has a narrow
/// string or character (`%hs`, `%s` in a wide format) in the locale too,
/// bytes that are no character in it end it the same way (#785). The
/// narrow output's units are its bytes as `unicode::ansi_to_wide` gives
/// them.
#[cfg(test)]
fn format(memory: &mut dyn GuestMemory, fmt: &[u16], va: u32, wide: bool, legacy_wide: bool, ctype: locale::Ctype) -> Result<Vec<u16>, Vec<u16>> {
    format_noting(memory, fmt, va, wide, legacy_wide, ctype, &mut false)
}

/// `format`, telling in `lost` of a single character (`%lc`, `%hc`) the
/// locale cannot convert: it is left out and the output goes on; errno
/// alone (EILSEQ) says so (#796).
#[allow(clippy::too_many_arguments)]
fn format_noting(
    memory: &mut dyn GuestMemory,
    fmt: &[u16],
    va: u32,
    wide: bool,
    legacy_wide: bool,
    ctype: locale::Ctype,
    lost: &mut bool,
) -> Result<Vec<u16>, Vec<u16>> {
    let slot = memory.ptr_size();
    let mut args = VaList { at: va, slot };
    let mut out: Vec<u16> = Vec::new();
    let mut i = 0;
    let at = |k: usize| fmt.get(k).copied().unwrap_or(0);
    while i < fmt.len() {
        let unit = fmt[i];
        if unit != b'%' as u16 {
            out.push(unit);
            i += 1;
            continue;
        }
        i += 1;
        let (mut left, mut plus, mut space, mut alternate, mut zero) = (false, false, false, false, false);
        loop {
            match at(i) as u8 {
                b'-' => left = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'#' => alternate = true,
                b'0' => zero = true,
                _ => break,
            }
            i += 1;
        }
        let mut width = 0usize;
        if at(i) == b'*' as u16 {
            let w = args.next(memory, 4) as u32 as i32;
            if w < 0 {
                left = true;
            }
            width = w.unsigned_abs() as usize;
            i += 1;
        } else {
            while (at(i) as u8).is_ascii_digit() && at(i) < 0x80 {
                width = width.saturating_mul(10).saturating_add((at(i) - b'0' as u16) as usize);
                i += 1;
            }
        }
        let mut precision: Option<usize> = None;
        if at(i) == b'.' as u16 {
            i += 1;
            if at(i) == b'*' as u16 {
                let p = args.next(memory, 4) as u32 as i32;
                precision = if p < 0 { None } else { Some(p as usize) };
                i += 1;
            } else {
                let mut p = 0usize;
                while (at(i) as u8).is_ascii_digit() && at(i) < 0x80 {
                    p = p.saturating_mul(10).saturating_add((at(i) - b'0' as u16) as usize);
                    i += 1;
                }
                precision = Some(p);
            }
        }
        // A width or precision is the program's, from its format or its
        // arguments: no more than PRINTF_LARGEST characters of padding or
        // digits are made for it (#348).
        width = width.min(PRINTF_LARGEST);
        precision = precision.map(|p| p.min(PRINTF_LARGEST));
        // Length: size in bytes of an integer argument; `w`ide/`h`narrow
        // for characters and strings.
        let mut size: u32 = 4;
        let mut char_width: Option<bool> = None;
        loop {
            match at(i) as u8 {
                b'h' if at(i) < 0x80 => {
                    if at(i + 1) == b'h' as u16 {
                        size = 1;
                        i += 1;
                    } else {
                        size = 2;
                    }
                    char_width = Some(false);
                }
                b'l' if at(i) < 0x80 => {
                    if at(i + 1) == b'l' as u16 {
                        size = 8;
                        i += 1;
                    } else {
                        size = 4;
                        char_width = Some(true);
                    }
                }
                b'w' => char_width = Some(true),
                b'L' | b'q' => size = 8,
                b'j' => size = 8,
                b'z' | b't' => size = slot,
                b'I' => {
                    if at(i + 1) == b'6' as u16 && at(i + 2) == b'4' as u16 {
                        size = 8;
                        i += 2;
                    } else if at(i + 1) == b'3' as u16 && at(i + 2) == b'2' as u16 {
                        size = 4;
                        i += 2;
                    } else {
                        size = slot;
                    }
                }
                _ => break,
            }
            i += 1;
        }
        let conversion = at(i) as u8;
        i += 1;
        let zero_ok = zero && !left;
        match conversion {
            b'%' => out.push(b'%' as u16),
            b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'p' => {
                let size = if conversion == b'p' { slot } else { size };
                let raw = args.next(memory, if size == 8 { 8 } else { 4 });
                let signed = matches!(conversion, b'd' | b'i');
                let (negative, magnitude) = if signed {
                    let v: i64 = match size {
                        1 => raw as i8 as i64,
                        2 => raw as i16 as i64,
                        8 => raw as i64,
                        _ => raw as u32 as i32 as i64,
                    };
                    (v < 0, v.unsigned_abs())
                } else {
                    let v: u64 = match size {
                        1 => raw as u8 as u64,
                        2 => raw as u16 as u64,
                        8 => raw,
                        _ => raw as u32 as u64,
                    };
                    (false, v)
                };
                let mut digits = match conversion {
                    b'o' => format!("{magnitude:o}"),
                    b'x' => format!("{magnitude:x}"),
                    b'X' => format!("{magnitude:X}"),
                    b'p' => format!("{:0width$X}", magnitude, width = slot as usize * 2),
                    _ => magnitude.to_string(),
                };
                if let Some(p) = precision {
                    if p == 0 && magnitude == 0 && conversion != b'p' {
                        digits.clear();
                    }
                    if digits.len() < p {
                        digits = "0".repeat(p - digits.len()) + &digits;
                    }
                }
                let mut prefix = String::new();
                if negative {
                    prefix.push('-');
                } else if signed && plus {
                    prefix.push('+');
                } else if signed && space {
                    prefix.push(' ');
                }
                if alternate && magnitude != 0 {
                    match conversion {
                        b'x' => prefix.push_str("0x"),
                        b'X' => prefix.push_str("0X"),
                        b'o' if !digits.starts_with('0') => prefix.push('0'),
                        _ => {}
                    }
                }
                let body = ascii(&(prefix.clone() + &digits));
                let zero_after = (zero_ok && precision.is_none()).then_some(prefix.len());
                pad(&mut out, &body, width, left, zero_after);
            }
            b'e' | b'E' | b'f' | b'F' | b'g' | b'G' | b'a' | b'A' => {
                let value = f64::from_bits(args.next(memory, 8));
                let mut text = format_float(value, conversion, precision, alternate);
                if !text.starts_with('-') {
                    if plus {
                        text.insert(0, '+');
                    } else if space {
                        text.insert(0, ' ');
                    }
                }
                let sign = usize::from(text.starts_with(['-', '+', ' ']));
                let finite = value.is_finite();
                pad(&mut out, &ascii(&text), width, left, (zero_ok && finite).then_some(sign));
            }
            b'c' | b'C' => {
                let value = args.next(memory, 4) as u32;
                let is_wide = match char_width {
                    Some(w) => w,
                    None => (conversion == b'C') != (wide && legacy_wide),
                };
                let units = if !is_wide && wide {
                    match ctype.widen(&[value as u8]) {
                        Ok(units) => units,
                        Err(_) => {
                            *lost = true;
                            continue;
                        }
                    }
                } else if !is_wide {
                    unicode::ansi_to_wide(&[value as u8])
                } else if wide {
                    vec![value as u16]
                } else {
                    match ctype.narrow(&[value as u16]) {
                        Ok(bytes) => unicode::ansi_to_wide(&bytes),
                        Err(_) => {
                            *lost = true;
                            continue;
                        }
                    }
                };
                pad(&mut out, &units, width, left, None);
            }
            b's' | b'S' | b'Z' => {
                let pointer = args.next(memory, slot);
                let is_wide = match char_width {
                    Some(w) => w,
                    None => (conversion == b'S') != (wide && legacy_wide),
                };
                let (mut width, mut precision) = (width, precision);
                let mut text: Vec<u16> = if pointer == 0 {
                    ascii("(null)")
                } else if is_wide && !wide {
                    // The precision and the width count the wide
                    // characters, not their bytes (".UTF8": `%.2ls` of
                    // "żżż" is four bytes, `%5ls` of "ż" four spaces and
                    // two bytes), and the padding is there before a
                    // character that does not convert ends it (#796).
                    let mut units = wstr(memory, pointer);
                    if let Some(p) = precision.take() {
                        units.truncate(p);
                    }
                    let fill = width.saturating_sub(units.len());
                    match ctype.narrow(&units) {
                        Ok(bytes) => {
                            width = fill + bytes.len();
                            unicode::ansi_to_wide(&bytes)
                        }
                        Err(before) => {
                            if !left {
                                out.extend(std::iter::repeat_n(b' ' as u16, fill));
                            }
                            out.extend(unicode::ansi_to_wide(&before));
                            return Err(out);
                        }
                    }
                } else if is_wide {
                    match precision {
                        Some(p) => {
                            let mut units = wstr(memory, pointer);
                            units.truncate(p);
                            units
                        }
                        None => wstr(memory, pointer),
                    }
                } else if wide {
                    // (The precision counts the wide characters.)
                    match ctype.widen(&cstr(memory, pointer)) {
                        Ok(units) => units,
                        Err(before) => {
                            out.extend(before);
                            return Err(out);
                        }
                    }
                } else {
                    let mut bytes = cstr(memory, pointer);
                    if let Some(p) = precision {
                        bytes.truncate(p);
                    }
                    unicode::ansi_to_wide(&bytes)
                };
                if let Some(p) = precision {
                    text.truncate(p);
                }
                pad(&mut out, &text, width, left, None);
            }
            b'n' => {
                let pointer = args.next(memory, slot);
                if pointer != 0 {
                    let _ = memory.write_u32(pointer as u32, out.len() as u32);
                }
            }
            0 => break,
            other => out.push(other as u16),
        }
    }
    Ok(out)
}

fn output_for(out: &[u16], wide: bool) -> Vec<u16> {
    if wide { out.to_vec() } else { unicode::wide_to_ansi(out).into_iter().map(u16::from).collect() }
}

fn write_units(memory: &mut dyn GuestMemory, va: u32, units: &[u16], wide: bool, terminate: bool) {
    if wide {
        let mut bytes = units_bytes(units);
        if terminate {
            bytes.extend_from_slice(&[0, 0]);
        }
        let _ = memory.write_bytes(va, &bytes);
    } else {
        let mut bytes: Vec<u8> = units.iter().map(|&u| u as u8).collect();
        if terminate {
            bytes.push(0);
        }
        let _ = memory.write_bytes(va, &bytes);
    }
}

fn read_format(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide { wstr(memory, va) } else { cstr(memory, va).into_iter().map(u16::from).collect() }
}

// ── Formatted input ──────────────────────────────────────────────────────

/// Scan `input` by `fmt`, storing through pointers from `va`. Returns
/// (fields assigned, units consumed), or None at end of input before any.
fn scan(memory: &mut dyn GuestMemory, input: &[u16], fmt: &[u16], va: u32, wide: bool) -> (i32, usize) {
    let slot = memory.ptr_size();
    let mut args = VaList { at: va, slot };
    let (mut i, mut k, mut assigned) = (0usize, 0usize, 0i32);
    let at = |k: usize| fmt.get(k).copied().unwrap_or(0);
    let mut any_input = false;
    while i < fmt.len() {
        let unit = fmt[i];
        if is_space(unit) {
            while k < input.len() && is_space(input[k]) {
                k += 1;
            }
            i += 1;
            continue;
        }
        if unit != b'%' as u16 || at(i + 1) == b'%' as u16 {
            let expected = if unit == b'%' as u16 { i += 1; b'%' as u16 } else { unit };
            if input.get(k) != Some(&expected) {
                break;
            }
            k += 1;
            i += 1;
            continue;
        }
        i += 1;
        let suppress = at(i) == b'*' as u16;
        if suppress {
            i += 1;
        }
        let mut width = 0usize;
        while (b'0' as u16..=b'9' as u16).contains(&at(i)) {
            width = width * 10 + (at(i) - b'0' as u16) as usize;
            i += 1;
        }
        let mut size = 4u32;
        let mut long = false;
        loop {
            match at(i) as u8 {
                b'h' => size = if at(i + 1) == b'h' as u16 { i += 1; 1 } else { 2 },
                b'l' => {
                    if at(i + 1) == b'l' as u16 {
                        i += 1;
                        size = 8;
                    } else {
                        long = true;
                    }
                }
                b'L' | b'j' => size = 8,
                b'z' | b't' => size = slot,
                b'I' => {
                    if at(i + 1) == b'6' as u16 {
                        i += 2;
                        size = 8;
                    } else {
                        size = slot;
                    }
                }
                b'w' => long = true,
                _ => break,
            }
            i += 1;
        }
        let conversion = at(i) as u8;
        i += 1;
        if conversion != b'c' && conversion != b'[' && conversion != b'n' {
            while k < input.len() && is_space(input[k]) {
                k += 1;
            }
        }
        if k >= input.len() && conversion != b'n' {
            if !any_input {
                return (-1, k);
            }
            break;
        }
        let limit = if width == 0 { usize::MAX } else { width };
        let rest = &input[k..input.len().min(k.saturating_add(limit))];
        match conversion {
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' | b'p' => {
                let base = match conversion {
                    b'd' | b'u' => 10,
                    b'x' | b'X' | b'p' => 16,
                    b'o' => 8,
                    _ => 0,
                };
                let (value, negative, used, _) = parse_integer(rest, base);
                if used == 0 {
                    break;
                }
                k += used;
                any_input = true;
                if !suppress {
                    let value = if negative { value.wrapping_neg() } else { value };
                    let target = args.next(memory, slot) as u32;
                    let size = if conversion == b'p' { slot } else { size };
                    let bytes = value.to_le_bytes();
                    let _ = memory.write_bytes(target, &bytes[..size as usize]);
                    assigned += 1;
                }
            }
            b'e' | b'E' | b'f' | b'g' | b'G' | b'a' => {
                let (value, used) = parse_float(rest);
                if used == 0 {
                    break;
                }
                k += used;
                any_input = true;
                if !suppress {
                    let target = args.next(memory, slot) as u32;
                    if long || size == 8 {
                        let _ = memory.write_u64(target, value.to_bits());
                    } else {
                        let _ = memory.write_u32(target, (value as f32).to_bits());
                    }
                    assigned += 1;
                }
            }
            b's' | b'c' | b'[' => {
                let mut set: Vec<u16> = Vec::new();
                let mut negate = false;
                if conversion == b'[' {
                    if at(i) == b'^' as u16 {
                        negate = true;
                        i += 1;
                    }
                    if at(i) == b']' as u16 {
                        set.push(b']' as u16);
                        i += 1;
                    }
                    while i < fmt.len() && at(i) != b']' as u16 {
                        if at(i + 1) == b'-' as u16 && at(i + 2) != b']' as u16 && at(i + 2) != 0 {
                            for c in at(i)..=at(i + 2) {
                                set.push(c);
                            }
                            i += 3;
                        } else {
                            set.push(at(i));
                            i += 1;
                        }
                    }
                    i += 1;
                }
                let count = match conversion {
                    b'c' => rest.len().min(if width == 0 { 1 } else { width }),
                    b's' => rest.iter().position(|&u| is_space(u)).unwrap_or(rest.len()),
                    _ => rest.iter().position(|u| set.contains(u) == negate).unwrap_or(rest.len()),
                };
                if count == 0 {
                    break;
                }
                let taken = &rest[..count];
                k += count;
                any_input = true;
                if !suppress {
                    let target = args.next(memory, slot) as u32;
                    // The secure forms pass a buffer size after each buffer.
                    let is_wide = long || (wide && !matches!(size, 1 | 2));
                    write_units(memory, target, &output_for(taken, is_wide), is_wide, conversion != b'c');
                    assigned += 1;
                }
            }
            b'n' => {
                if !suppress {
                    let target = args.next(memory, slot) as u32;
                    let _ = memory.write_u32(target, k as u32);
                }
            }
            _ => break,
        }
    }
    (assigned, k)
}

// ── Time ─────────────────────────────────────────────────────────────────

fn now() -> (i64, u32) {
    let us = crate::win32::clock::now_us();
    (us.div_euclid(1_000_000), (us.rem_euclid(1_000_000) / 1000) as u32)
}

/// struct tm of local time (the machine's zone), tm_isdst set.
fn local_broken_down(utc: i64) -> [i32; 9] {
    let (local, daylight) = crate::win32::clock::api::crt_local(utc);
    let mut tm = broken_down(local);
    tm[8] = i32::from(daylight);
    tm
}

/// The C runtime's zone variables (`_timezone`, `_daylight`, `_dstbias`,
/// `_tzname`), as the machine's zone has them now (`_tzset`).
fn set_zone_variables(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (timezone, daylight, dstbias, standard, summer) = crate::win32::clock::api::crt_zone();
    for (key, value) in [("__timezone", timezone), ("__daylight", daylight), ("__dstbias", dstbias)] {
        let va = static_block(ctx, memory, key, 8);
        let _ = memory.write_u32(va, value as u32);
    }
    let size = memory.ptr_size();
    let names = static_block(ctx, memory, "tzname", size * 2);
    for (index, name) in [standard, summer].iter().enumerate() {
        // Each name in a buffer of its own, kept (64 bytes, as the CRT's).
        let buffer = static_block(ctx, memory, if index == 0 { "tzname0" } else { "tzname1" }, 64);
        let mut bytes = crate::win32::unicode::string_to_cp(name);
        bytes.truncate(63);
        bytes.push(0);
        let _ = memory.write_bytes(buffer, &bytes);
        let _ = memory.write_ptr(names + index as u32 * size, buffer as u64);
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// struct tm fields for a Unix time (UTC): sec, min, hour, mday, mon,
/// year-1900, wday, yday, isdst.
fn broken_down(secs: i64) -> [i32; 9] {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let yday = days - days_from_civil(year, 1, 1);
    [
        (rem % 60) as i32,
        (rem / 60 % 60) as i32,
        (rem / 3600) as i32,
        d as i32,
        (m - 1) as i32,
        (year - 1900) as i32,
        (days + 4).rem_euclid(7) as i32,
        yday as i32,
        0,
    ]
}

/// `tm` as asctime and ctime write it: "Thu Jan  1 00:00:00 1970\n".
fn asctime_text(tm: &[i32; 9]) -> String {
    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}\n",
        &DAYS[tm[6].rem_euclid(7) as usize][..3],
        &MONTHS[tm[4].rem_euclid(12) as usize][..3],
        tm[3],
        tm[2],
        tm[1],
        tm[0],
        tm[5] + 1900
    )
}

fn read_tm(memory: &mut dyn GuestMemory, va: u32) -> [i32; 9] {
    let mut tm = [0i32; 9];
    for (index, field) in tm.iter_mut().enumerate() {
        *field = memory.read_u32(va + index as u32 * 4).unwrap_or(0) as i32;
    }
    tm
}

fn write_tm(memory: &mut dyn GuestMemory, va: u32, tm: &[i32; 9]) {
    let bytes: Vec<u8> = tm.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(va, &bytes);
}

fn time_of(tm: &[i32; 9]) -> i64 {
    let month = tm[4] as i64;
    let year = tm[5] as i64 + 1900 + month.div_euclid(12);
    let month = month.rem_euclid(12) + 1;
    days_from_civil(year, month, 1) * 86400
        + (tm[3] as i64 - 1) * 86400
        + tm[2] as i64 * 3600
        + tm[1] as i64 * 60
        + tm[0] as i64
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn strftime(fmt: &[u16], tm: &[i32; 9]) -> Vec<u16> {
    let mut out = String::new();
    let mut i = 0;
    let day = DAYS[tm[6].rem_euclid(7) as usize];
    let month = MONTHS[tm[4].rem_euclid(12) as usize];
    let year = tm[5] + 1900;
    let hour12 = if tm[2] % 12 == 0 { 12 } else { tm[2] % 12 };
    while i < fmt.len() {
        let unit = fmt[i];
        i += 1;
        if unit != b'%' as u16 {
            out.push(char::from_u32(unit as u32).unwrap_or('?'));
            continue;
        }
        if fmt.get(i) == Some(&(b'#' as u16)) {
            i += 1;
        }
        let Some(&code) = fmt.get(i) else { break };
        i += 1;
        let text = match code as u8 {
            b'a' => day[..3].to_string(),
            b'A' => day.to_string(),
            b'b' | b'h' => month[..3].to_string(),
            b'B' => month.to_string(),
            b'c' => format!("{:02}/{:02}/{:02} {:02}:{:02}:{:02}", tm[4] + 1, tm[3], year % 100, tm[2], tm[1], tm[0]),
            b'C' => format!("{:02}", year / 100),
            b'd' => format!("{:02}", tm[3]),
            b'D' | b'x' => format!("{:02}/{:02}/{:02}", tm[4] + 1, tm[3], year % 100),
            b'e' => format!("{:2}", tm[3]),
            b'F' => format!("{year:04}-{:02}-{:02}", tm[4] + 1, tm[3]),
            b'H' => format!("{:02}", tm[2]),
            b'I' => format!("{hour12:02}"),
            b'j' => format!("{:03}", tm[7] + 1),
            b'm' => format!("{:02}", tm[4] + 1),
            b'M' => format!("{:02}", tm[1]),
            b'n' => "\n".into(),
            b'p' => (if tm[2] < 12 { "AM" } else { "PM" }).into(),
            b'r' => format!("{hour12:02}:{:02}:{:02} {}", tm[1], tm[0], if tm[2] < 12 { "AM" } else { "PM" }),
            b'R' => format!("{:02}:{:02}", tm[2], tm[1]),
            b'S' => format!("{:02}", tm[0]),
            b't' => "\t".into(),
            b'T' | b'X' => format!("{:02}:{:02}:{:02}", tm[2], tm[1], tm[0]),
            b'u' => format!("{}", if tm[6] == 0 { 7 } else { tm[6] }),
            b'w' => format!("{}", tm[6]),
            b'U' => format!("{:02}", (tm[7] + 7 - tm[6]) / 7),
            b'W' => format!("{:02}", (tm[7] + 7 - (tm[6] + 6) % 7) / 7),
            b'y' => format!("{:02}", year % 100),
            b'Y' => format!("{year}"),
            b'z' => "+0000".into(),
            b'Z' => "UTC".into(),
            b'%' => "%".into(),
            _ => String::new(),
        };
        out.push_str(&text);
    }
    out.encode_utf16().collect()
}

// ── Files ────────────────────────────────────────────────────────────────

fn fd_of(ctx: &ApiContext, fd: i32) -> Option<Fd> {
    match fd {
        0..=2 => Some(state(ctx, |s| s.fds.get(&fd).copied()).unwrap_or_else(|| {
            // A pipe or file its parent gave it as a standard handle.
            match ctx.shared.borrow().std_handles[fd as usize] {
                0 => Fd::Std(fd as u32),
                handle => Fd::File(handle),
            }
        })),
        _ => state(ctx, |s| s.fds.get(&fd).copied()),
    }
}

fn new_fd(ctx: &ApiContext, fd: Fd) -> i32 {
    state(ctx, |s| {
        let mut n = 3;
        while s.fds.contains_key(&n) {
            n += 1;
        }
        s.fds.insert(n, fd);
        n
    })
}

/// A descriptor's translation mode (#942): text unless set.
fn fd_mode(ctx: &ApiContext, fd: i32) -> textmode::Mode {
    state(ctx, |s| s.fd_text.get(&fd).map(|t| t.mode).unwrap_or_default())
}

fn set_fd_mode(ctx: &ApiContext, fd: i32, mode: textmode::Mode) {
    state(ctx, |s| s.fd_text.entry(fd).or_default().mode = mode);
}

/// The mode a stream's descriptor is in.
fn stream_mode(ctx: &ApiContext, file: u64) -> textmode::Mode {
    stream(ctx, file).map(|s| fd_mode(ctx, s.fd)).unwrap_or_default()
}

/// The mode a file opened without one is in: `_fmode`'s (binary when a
/// program set it to `_O_BINARY`, by `_set_fmode` or through
/// `__p__fmode`).
fn default_mode(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> textmode::Mode {
    let at = static_block(ctx, memory, "fmode", 4);
    match memory.read_u32(at).unwrap_or(0) {
        textmode::O_BINARY => textmode::Mode::Binary,
        _ => textmode::Mode::Text,
    }
}

/// Write `bytes` to descriptor `fd` as its mode says (`textmode`):
/// how many of `bytes` went.
fn fd_write(ctx: &ApiContext, fd: i32, bytes: &[u8]) -> Option<usize> {
    let mode = fd_mode(ctx, fd);
    let translated = |bytes: &[u8]| textmode::written(mode, bytes);
    match fd_of(ctx, fd)? {
        // The console, when the process has one.
        Fd::Std(which @ (1 | 2)) if crate::win32::console::write_std(ctx, which, &translated(bytes)) => Some(bytes.len()),
        // Without a console they go to the log, a line at a time: on the
        // bare-metal kernel the serial port, about 3 ms a line. VLC's
        // stderr (a character a call, MinGW's putc through _flsbuf) held
        // vlc.exe's lock 1.5-2 ms a call that way: the writes that print
        // (stdout's each, stderr's that end a line) are made without the
        // process's lock (#203).
        Fd::Std(1) => {
            crate::win32::slow::blocking(ctx, || {
                let mut out = std::io::stdout();
                out.write_all(bytes).ok()?;
                let _ = out.flush();
                Some(())
            })?;
            Some(bytes.len())
        }
        Fd::Std(2) => {
            let write = || to_stderr(bytes);
            if bytes.contains(&b'\n') {
                crate::win32::slow::blocking(ctx, write)?;
            } else {
                write()?;
            }
            Some(bytes.len())
        }
        Fd::Std(_) => None,
        Fd::File(handle) => {
            let out = translated(bytes);
            let written = crt::write_file(ctx, handle, &out)?;
            Some(if written == out.len() { bytes.len() } else { written.min(bytes.len()) })
        }
    }
}

/// A program's stderr with no console, gathered into whole lines before
/// it reaches the runner's own stderr (`lockless`'s `fputc` too).
///
/// msvcrt's stderr is unbuffered: VLC writes its log a character a call
/// (#220). The runner's own diagnostics (`[gl frames]`, `[class]`) go to
/// the same stderr from other host threads, a whole line a write, and one
/// landed in the middle of VLC's "Decoder wait done" line: the log said
/// `main input debug: Dec[gl frames] draws are...` and then `oder wait
/// done in 2646 ms`, and vlc_play's test, which looks for the line, failed
/// as though VLC had stalled (#366). Written a line at a time, under
/// stderr's lock as a diagnostic is, neither cuts the other.
pub struct StderrLines(std::sync::Mutex<crate::platform::lines::Lines>);

impl StderrLines {
    pub const fn new() -> Self {
        Self(std::sync::Mutex::new(crate::platform::lines::Lines::new()))
    }

    /// Take `bytes`; `out` gets the lines they complete, each with its
    /// line break, all in one write (outside this gatherer's lock).
    pub fn write(&self, bytes: &[u8], out: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
        let mut whole = Vec::new();
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write(bytes, &mut |line| {
            whole.extend_from_slice(line);
            whole.push(b'\n');
        });
        if whole.is_empty() {
            return Some(());
        }
        out(&whole)
    }

    /// Hand out a line not ended yet (the program ends).
    pub fn flush(&self, out: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
        let mut rest = Vec::new();
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).flush(&mut |line| rest.extend_from_slice(line));
        if rest.is_empty() {
            return Some(());
        }
        rest.push(b'\n');
        out(&rest)
    }
}

impl Default for StderrLines {
    fn default() -> Self {
        Self::new()
    }
}

/// The programs' stderr ([`StderrLines`]).
static STDERR_LINES: StderrLines = StderrLines::new();

/// Write `bytes` of a program's stderr (no console) to the runner's
/// stderr, a whole line at a time ([`StderrLines`]).
pub(crate) fn to_stderr(bytes: &[u8]) -> Option<()> {
    STDERR_LINES.write(bytes, |lines| std::io::stderr().write_all(lines).ok())
}

/// A program ends: what it wrote to stderr after its last line break.
pub(crate) fn flush_stderr() {
    let _ = STDERR_LINES.flush(|rest| std::io::stderr().write_all(rest).ok());
}

/// Read up to `length` bytes from descriptor `fd`, as its mode says: a
/// text-mode one's CR LF a line feed, its Ctrl+Z the end (#942).
fn fd_read(ctx: &ApiContext, fd: i32, length: usize) -> Option<Vec<u8>> {
    match fd_mode(ctx, fd) {
        textmode::Mode::Text => fd_read_text(ctx, fd, length).map(|(text, _)| text),
        _ => fd_read_raw(ctx, fd, length),
    }
}

/// A text-mode read: the text and the bytes it was made of (`_read`
/// leaves those past the text in the buffer, as Windows' does).
fn fd_read_text(ctx: &ApiContext, fd: i32, length: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    if state(ctx, |s| s.fd_text.get(&fd).is_some_and(|t| t.ended)) {
        return Some((Vec::new(), Vec::new()));
    }
    let raw = fd_read_raw(ctx, fd, length)?;
    let next = || fd_read_raw(ctx, fd, 1).and_then(|b| b.first().copied());
    let unread = |byte: u8| {
        let back = match fd_of(ctx, fd) {
            Some(Fd::File(handle)) if !is_pipe(ctx, fd) => crt::seek_file(ctx, handle, -1, 1).is_some(),
            _ => false,
        };
        if !back {
            state(ctx, |s| s.fd_text.entry(fd).or_default().ahead = Some(byte));
        }
    };
    let (text, ended) = textmode::read_text(&raw, next, unread);
    if ended {
        state(ctx, |s| s.fd_text.entry(fd).or_default().ended = true);
    }
    Some((text, raw))
}

/// Read up to `length` bytes from descriptor `fd` as they are.
fn fd_read_raw(ctx: &ApiContext, fd: i32, length: usize) -> Option<Vec<u8>> {
    let ahead = state(ctx, |s| s.fd_text.get_mut(&fd).and_then(|t| t.ahead.take()));
    if let Some(byte) = ahead {
        let mut out = vec![byte];
        if length > 1 {
            out.extend(fd_read_raw(ctx, fd, length - 1).unwrap_or_default());
        }
        return Some(out);
    }
    match fd_of(ctx, fd)? {
        Fd::Std(0) => Some(crate::win32::console::read_std(ctx, length).unwrap_or_default()),
        Fd::Std(_) => Some(Vec::new()),
        Fd::File(handle) => crt::read_file(ctx, handle, length),
    }
}

/// A descriptor was positioned: what a text-mode read left is gone.
fn fd_positioned(ctx: &ApiContext, fd: i32) {
    state(ctx, |s| {
        if let Some(t) = s.fd_text.get_mut(&fd) {
            t.ended = false;
            t.ahead = None;
        }
    });
}

/// Open a file by C library flags (`_O_*`) in translation mode `mode`:
/// its descriptor, or the Win32 error (for `set_dos_error`).
fn open_path(ctx: &ApiContext, path: &[u8], flags: u32, mode: textmode::Mode) -> Result<i32, u32> {
    let access = flags & 3;
    let (read, write) = (access != 1, access != 0);
    let create = flags & 0x100 != 0;
    let truncate = flags & 0x200 != 0;
    let exclusive = flags & 0x400 != 0;
    // _O_APPEND: every write at the end, whatever _lseek did (#580).
    let append = flags & 8 != 0;
    match crt::open_file_with(ctx, path, read, write, create, truncate, exclusive && create, append) {
        Ok(handle) => {
            if flags & 8 != 0 {
                crt::seek_file(ctx, handle, 0, 2);
            }
            let fd = new_fd(ctx, Fd::File(handle));
            set_fd_mode(ctx, fd, mode);
            Ok(fd)
        }
        Err(error) => Err(error),
    }
}

/// A stream opened with a "ccs=" mode (#942): one for writing to an
/// empty file begins it with the byte order mark; one for reading takes
/// its mode from the mark the file begins with (and skips it), or from
/// the name when there is none (`textmode::Ccs::reading`).
fn unicode_start(ctx: &ApiContext, fd: i32, flags: u32, ccs: textmode::Ccs) {
    let Some(Fd::File(handle)) = fd_of(ctx, fd) else { return };
    let size = crt::file_size(ctx, handle).unwrap_or(0);
    if flags & 3 != 0 && size == 0 {
        let _ = crt::write_file(ctx, handle, ccs.mark());
        return;
    }
    if flags & 3 != 1 {
        let start = crt::read_file(ctx, handle, 3).unwrap_or_default();
        let (mode, skip) = ccs.reading(&start);
        crt::seek_file(ctx, handle, skip as i64, 0);
        set_fd_mode(ctx, fd, mode);
    }
}

/// The next UTF-16 unit of a stream that is not in text mode (#942):
/// binary, two bytes as they are; UTF-16, a unit with CR LF a line
/// feed; UTF-8, a character's bytes as its unit, CR LF a line feed.
/// None at the end (a byte short of a unit is the end too).
fn wide_unit(ctx: &ApiContext, file: u64, mode: textmode::Mode) -> Option<u16> {
    let unit = |ctx: &ApiContext| -> Option<u16> {
        let bytes = stream_read(ctx, file, 2);
        (bytes.len() == 2).then(|| u16::from_le_bytes([bytes[0], bytes[1]]))
    };
    let unread = |ctx: &ApiContext, bytes: &[u8]| {
        update_stream(ctx, file, |s| {
            s.pushed.extend(bytes.iter().rev());
            s.eof = false;
        })
    };
    match mode {
        textmode::Mode::Text | textmode::Mode::Binary => unit(ctx),
        textmode::Mode::Utf16 => match unit(ctx)? {
            0x0D => match unit(ctx) {
                Some(0x0A) => Some(0x0A),
                Some(other) => {
                    unread(ctx, &other.to_le_bytes());
                    Some(0x0D)
                }
                None => Some(0x0D),
            },
            other => Some(other),
        },
        textmode::Mode::Utf8 => {
            let first = *stream_read(ctx, file, 1).first()?;
            let more = match first {
                0xC2..=0xDF => 1,
                0xE0..=0xEF => 2,
                0xF0..=0xF4 => 3,
                _ => 0,
            };
            let mut bytes = vec![first];
            if more > 0 {
                bytes.extend(stream_read(ctx, file, more));
            }
            if bytes == [b'\r'] {
                match stream_read(ctx, file, 1).first() {
                    Some(b'\n') => return Some(0x0A),
                    Some(&other) => unread(ctx, &[other]),
                    None => {}
                }
            }
            let text = String::from_utf8_lossy(&bytes);
            text.encode_utf16().next()
        }
    }
}

/// Rename a file (guest paths): the Win32 error if it failed.
fn rename(ctx: &ApiContext, from: &[u8], to: &[u8]) -> Result<(), u32> {
    let from = crt::resolve(ctx, from, FileOp::Delete)?;
    let to = crt::replacing_whole(|| crt::resolve(ctx, to, FileOp::Write))?;
    crt::move_host(&from, &to).map_err(|error| win32_error_of(&error))?;
    crt::note_moved(&from, &to);
    Ok(())
}

/// C library flags for an `fopen` mode.
fn mode_flags(mode: &[u8]) -> Option<u32> {
    let mut flags = match mode.first()? {
        b'r' => 0,
        b'w' => 1 | 0x100 | 0x200,
        b'a' => 1 | 0x100 | 8,
        _ => return None,
    };
    if mode.contains(&b'+') {
        flags = (flags & !3) | 2;
    }
    Some(flags)
}

/// A stream on `fd` (its translation mode is the descriptor's).
fn new_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, fd: i32) -> u32 {
    let file = alloc(ctx, 0x60);
    let _ = memory.write_bytes(file, &[0u8; 0x60]);
    // _file at the C library's offset, for code that peeks.
    let _ = memory.write_u32(file + if memory.ptr_size() == 8 { 0x18 } else { 0x10 }, fd as u32);
    state(ctx, |s| {
        s.streams.insert(file, Stream { fd, ..Stream::default() });
        s.buffers.remove(&file);
    });
    file
}

/// A stream opened with `mode` ("r", "w+b", ...): its buffer knows
/// whether it is for reading alone (#999).
fn stream_opened(ctx: &ApiContext, file: u64, mode: &[u8]) {
    let read_only = mode.first() == Some(&b'r') && !mode.contains(&b'+');
    with_buffer(ctx, file, |b| *b = streambuf::StreamBuffer { read_only, ..Default::default() });
}

fn standard_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) -> u32 {
    let key = format!("iob{index}");
    if let Some(va) = state(ctx, |s| s.statics.get(&key).copied()) {
        return va;
    }
    let file = new_stream(ctx, memory, index as i32);
    state(ctx, |s| s.statics.insert(key, file));
    file
}

fn stream(ctx: &ApiContext, file: u64) -> Option<Stream> {
    state(ctx, |s| s.streams.get(&(file as u32)).cloned())
}

fn update_stream(ctx: &ApiContext, file: u64, f: impl FnOnce(&mut Stream)) {
    state(ctx, |s| {
        if let Some(stream) = s.streams.get_mut(&(file as u32)) {
            f(stream);
        }
    });
}

/// Whether what is written to stream `file` goes to the kernel's log as
/// it is: stderr, its descriptor and standard handle the process's own,
/// with no console (`fd_write`). `fputc` to it is then answered without
/// the process's lock (`lockless::heap_call`, #220) until one of those
/// changes (`forget_log_stream`).
fn writes_to_log(ctx: &ApiContext, file: u64) -> bool {
    stream(ctx, file).is_some_and(|s| s.fd == 2)
        && matches!(fd_of(ctx, 2), Some(Fd::Std(2)))
        && !crate::win32::console::is_console(ctx, crate::win32::console::STD_ERROR)
}

/// What decides where stderr goes changed (a stream or descriptor closed
/// or reopened, a standard handle set, a console attached): `fputc` takes
/// the lock again until it finds out anew.
pub(crate) fn forget_log_stream(ctx: &ApiContext) {
    ctx.shared.borrow().heap.set_log_stream(0);
}

/// Whether stream `file` has a buffer (#999): one on a file of the
/// process's own (not a pipe or the console, whose writes OTW passes on
/// as they come), and a standard stream as `streambuf::standard_buffered`
/// says by where its descriptor goes (#1019).
fn buffered(ctx: &ApiContext, file: u64, stream: &Stream) -> bool {
    if (0..=2).contains(&stream.fd) {
        let Some(target) = std_target(ctx, stream.fd) else { return false };
        return with_buffer(ctx, file, |b| streambuf::standard_buffered(stream.fd, target, stream.msvcrt, b));
    }
    matches!(fd_of(ctx, stream.fd), Some(Fd::File(handle)) if ctx.shared.borrow().files.contains_key(&handle))
}

/// Where standard descriptor `fd` goes (#1019): a file or a pipe, a
/// character device (the console, NUL), or OTW's log in place of a
/// console the process has not got.
fn std_target(ctx: &ApiContext, fd: i32) -> Option<streambuf::StdTarget> {
    use crate::win32::console;
    Some(match fd_of(ctx, fd)? {
        Fd::Std(n) => {
            let handle = [console::STD_INPUT, console::STD_OUTPUT, console::STD_ERROR][n.min(2) as usize];
            if console::is_console(ctx, handle) {
                streambuf::StdTarget::Console
            } else {
                streambuf::StdTarget::Log
            }
        }
        Fd::File(handle) if console::is_console(ctx, handle) || crt::is_null_handle(ctx, handle) => streambuf::StdTarget::Console,
        Fd::File(_) => streambuf::StdTarget::File,
    })
}

/// `_isatty`: whether descriptor `fd` is a character device, as the
/// run-time's answer (64, its `FDEV` bit; Windows Server 2025 and 2022,
/// probe999.c `std1019`): the console (OTW's log stands for one), NUL;
/// not a file or a pipe, whichever descriptor it is (#1019).
fn isatty(ctx: &ApiContext, fd: i32) -> u64 {
    let device = match fd_of(ctx, fd) {
        Some(Fd::Std(_)) => true,
        Some(Fd::File(handle)) => crate::win32::console::is_console(ctx, handle) || crt::is_null_handle(ctx, handle),
        None => false,
    };
    if device { 64 } else { 0 }
}

/// Stream `file`'s buffer, changed by `f`.
fn with_buffer<R>(ctx: &ApiContext, file: u64, f: impl FnOnce(&mut streambuf::StreamBuffer) -> R) -> R {
    state(ctx, |s| f(s.buffers.entry(file as u32).or_default()))
}

/// Write what waits in stream `file`'s buffer to its descriptor, in the
/// mode the descriptor has now (#999: Windows' `fputs("a\n")`,
/// `_setmode(_O_BINARY)`, `fputs("b\n")`, `_setmode(_O_TEXT)`,
/// `fclose` writes both with CR LF). Whether it all went.
fn flush_stream(ctx: &ApiContext, file: u64) -> bool {
    let waiting = with_buffer(ctx, file, |b| core::mem::take(&mut b.write));
    if waiting.is_empty() {
        return true;
    }
    let Some(stream) = stream(ctx, file) else { return false };
    if fd_write(ctx, stream.fd, &waiting) == Some(waiting.len()) {
        return true;
    }
    update_stream(ctx, file, |s| s.error = true);
    false
}

/// Write every stream's buffer (fflush(NULL), _flushall, and the
/// process's end: exit, _exit and ExitProcess write them on Windows,
/// TerminateProcess not, #999).
pub(crate) fn flush_streams(ctx: &ApiContext) {
    let mut files: Vec<u32> = state(ctx, |s| s.buffers.iter().filter(|(_, b)| !b.write.is_empty()).map(|(&va, _)| va).collect());
    files.sort_unstable();
    for file in files {
        flush_stream(ctx, u64::from(file));
    }
}

/// A write to a stream that has read ahead (one for update written to
/// without fseek): the descriptor back where the program is first.
fn drop_read_ahead(ctx: &ApiContext, file: u64) {
    if with_buffer(ctx, file, |b| b.left()) > 0 {
        stream_seek(ctx, file, 0, 1);
    }
}

fn stream_write(ctx: &ApiContext, file: u64, bytes: &[u8]) -> Option<usize> {
    let stream = stream(ctx, file)?;
    let direct = !buffered(ctx, file, &stream) || fd_mode(ctx, stream.fd).unicode() || with_buffer(ctx, file, |b| b.unbuffered);
    if direct {
        if !flush_stream(ctx, file) {
            return None;
        }
        drop_read_ahead(ctx, file);
        let written = fd_write(ctx, stream.fd, bytes);
        if written.is_none() {
            update_stream(ctx, file, |s| s.error = true);
        }
        return written;
    }
    drop_read_ahead(ctx, file);
    for out in with_buffer(ctx, file, |b| b.plan_write(bytes)) {
        let (streambuf::Out::Flush(part) | streambuf::Out::Direct(part)) = out;
        if fd_write(ctx, stream.fd, &part) != Some(part.len()) {
            update_stream(ctx, file, |s| s.error = true);
            return None;
        }
    }
    Some(bytes.len())
}

/// Fill stream `file`'s buffer from descriptor `fd`: whether any text
/// came. In text mode a Ctrl+Z ends the fill's text (the descriptor has
/// read past it all the same); the next fill goes on from there unless
/// the descriptor stopped there for good (a read that begins with one,
/// or one after the Ctrl+Z before the descriptor is positioned).
fn fill_buffer(ctx: &ApiContext, file: u64, fd: i32) -> bool {
    let size = with_buffer(ctx, file, |b| b.fill_size());
    let translated = fd_mode(ctx, fd) == textmode::Mode::Text;
    let (text, raw) = if translated {
        fd_read_text(ctx, fd, size).unwrap_or_default()
    } else {
        let raw = fd_read_raw(ctx, fd, size).unwrap_or_default();
        (raw.clone(), raw)
    };
    let ended = translated && state(ctx, |s| s.fd_text.get(&fd).is_some_and(|t| t.ended));
    let came = !text.is_empty();
    with_buffer(ctx, file, |b| b.filled(text, raw.last() == Some(&b'\r'), ended, translated));
    came
}

/// A read from a stream with a buffer (#999), as Windows' fread: what is
/// left of the last fill, then as many whole buffers as are asked
/// straight from the descriptor, then from a fill.
fn buffered_read(ctx: &ApiContext, file: u64, fd: i32, out: &mut Vec<u8>, length: usize) -> bool {
    flush_stream(ctx, file);
    while out.len() < length {
        let need = length - out.len();
        let (left, size) = with_buffer(ctx, file, |b| (b.left(), b.fill_size()));
        if left > 0 {
            out.extend_from_slice(with_buffer(ctx, file, |b| b.take(need).to_vec()).as_slice());
            continue;
        }
        if need >= size {
            let more = fd_read(ctx, fd, need - need % size).unwrap_or_default();
            if more.is_empty() {
                return false;
            }
            out.extend_from_slice(&more);
            continue;
        }
        if !fill_buffer(ctx, file, fd) {
            return false;
        }
    }
    true
}

fn stream_read(ctx: &ApiContext, file: u64, length: usize) -> Vec<u8> {
    let Some(stream) = stream(ctx, file) else { return Vec::new() };
    if buffered(ctx, file, &stream) {
        let mut pushed = stream.pushed.clone();
        let mut out: Vec<u8> = Vec::new();
        while out.len() < length {
            match pushed.pop() {
                Some(b) => out.push(b),
                None => break,
            }
        }
        let whole = buffered_read(ctx, file, stream.fd, &mut out, length);
        update_stream(ctx, file, |s| {
            s.pushed = pushed;
            if !whole {
                s.eof = true;
            }
        });
        return out;
    }
    let mut out: Vec<u8> = Vec::new();
    let mut pushed = stream.pushed.clone();
    while out.len() < length {
        match pushed.pop() {
            Some(b) => out.push(b),
            None => break,
        }
    }
    if out.len() < length {
        let more = fd_read(ctx, stream.fd, length - out.len()).unwrap_or_default();
        let mut more_came = !more.is_empty();
        out.extend_from_slice(&more);
        // A pipe gives what its writer has written so far: a short read of
        // it is not its end (a `_popen` stream, a standard input a parent
        // gave a pipe); only an empty one is. Nor is a text-mode read
        // made shorter by its CR LFs (#942).
        let text = fd_mode(ctx, stream.fd) == textmode::Mode::Text && matches!(fd_of(ctx, stream.fd), Some(Fd::File(_)));
        while more_came && out.len() < length && (text || is_pipe(ctx, stream.fd)) {
            let more = fd_read(ctx, stream.fd, length - out.len()).unwrap_or_default();
            more_came = !more.is_empty();
            out.extend_from_slice(&more);
        }
    }
    let eof = out.len() < length;
    update_stream(ctx, file, |s| {
        s.pushed = pushed;
        if eof {
            s.eof = true;
        }
    });
    out
}

/// Whether descriptor `fd` is an end of a pipe (a handle that is not one of
/// the process's own files).
fn is_pipe(ctx: &ApiContext, fd: i32) -> bool {
    match fd_of(ctx, fd) {
        Some(Fd::File(handle)) => handle != 0 && !ctx.shared.borrow().files.contains_key(&handle) && !crt::is_null_handle(ctx, handle),
        _ => false,
    }
}

fn stream_seek(ctx: &ApiContext, file: u64, offset: i64, whence: u32) -> Option<u64> {
    let stream = stream(ctx, file)?;
    let Fd::File(handle) = fd_of(ctx, stream.fd)? else { return None };
    // (What waits is written first; from where the program is, its
    // position as ftell works it out, #999.)
    flush_stream(ctx, file);
    let (offset, whence) = if whence != 1 {
        (offset, whence)
    } else if buffered(ctx, file, &stream) {
        (stream_tell(ctx, file)? as i64 + offset, 0)
    } else {
        (offset - stream.pushed.len() as i64, 1)
    };
    let position = crt::seek_file(ctx, handle, offset, whence)?;
    fd_positioned(ctx, stream.fd);
    with_buffer(ctx, file, |b| b.positioned());
    update_stream(ctx, file, |s| {
        s.pushed.clear();
        s.eof = false;
    });
    Some(position)
}

fn stream_tell(ctx: &ApiContext, file: u64) -> Option<u64> {
    let stream = stream(ctx, file)?;
    let Fd::File(handle) = fd_of(ctx, stream.fd)? else { return Some(0) };
    let position = crt::seek_file(ctx, handle, 0, 1)?;
    // (As the run-time's _lseek: a Ctrl+Z read no longer ends the file.)
    fd_positioned(ctx, stream.fd);
    if buffered(ctx, file, &stream) {
        let text = fd_mode(ctx, stream.fd) == textmode::Mode::Text;
        let buffer = state(ctx, |s| s.buffers.get(&(file as u32)).cloned()).unwrap_or_default();
        let position = if buffer.write.is_empty() {
            let end = crt::file_size(ctx, handle).unwrap_or(position);
            buffer.read_position(position, end, text)
        } else {
            buffer.write_position(position, text)
        };
        return Some(position.saturating_sub(stream.pushed.len() as u64));
    }
    Some(position.saturating_sub(stream.pushed.len() as u64))
}

fn close_fd(ctx: &ApiContext, fd: i32) -> bool {
    forget_log_stream(ctx);
    // (The handle, and whether another descriptor still has it.)
    let removed = state(ctx, |s| {
        s.fd_text.remove(&fd);
        s.fds.remove(&fd).map(|gone| (gone, s.fds.values().any(|other| *other == gone)))
    });
    match removed {
        // A descriptor `_dup` made shares the file with the one it was
        // made from (and its position, as the duplicated handle does on
        // Windows): the file stays open until the last is closed.
        // libxml2 opens a file, dups the descriptor and closes the first;
        // the file was closed under the second and every read of
        // LibreOffice's help files failed with EBADF (#482).
        Some((Fd::File(_), true)) => true,
        Some((Fd::File(handle), false)) => crt::close_file(ctx, handle),
        Some((Fd::Std(_), _)) => true,
        None => (0..=2).contains(&fd),
    }
}

/// A path (or other text the C library keeps as OTW does, in UTF-8): a
/// wide one whole, a narrow one from the code page (#706).
fn path_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u8> {
    if wide {
        crt::wide_path(&wstr(memory, va))
    } else {
        let bytes = cstr(memory, va);
        crt::path_in(ctx, memory, bytes)
    }
}

// ── Strings for the "C" locale's time names ──────────────────────────────

fn time_names() -> String {
    let mut text = String::new();
    for day in DAYS {
        text.push_str(&format!(":{}:{day}", &day[..3]));
    }
    text
}

fn month_names() -> String {
    let mut text = String::new();
    for month in MONTHS {
        text.push_str(&format!(":{}:{month}", &month[..3]));
    }
    text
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

// ── Program arguments ────────────────────────────────────────────────────

/// Split a command line as the C library does
/// ([`c_arguments`](crate::kernel::image::c_arguments)).
pub fn split_command_line(line: &[u16]) -> Vec<Vec<u16>> {
    crate::kernel::image::c_arguments(line)
}

/// The command line whole; the narrow `argv` is its code-page form (#726).
fn command_line(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    crate::win32::command_line_wide(ctx, memory)
}

/// argv (and argc) in guest memory, wide or narrow.
fn argv(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> (u32, u32) {
    let key = if wide { "wargv" } else { "argv" };
    if let Some(va) = state(ctx, |s| s.statics.get(key).copied()) {
        let count = state(ctx, |s| s.statics.get("argc").copied()).unwrap_or(0);
        return (va, count);
    }
    let line = command_line(ctx, memory);
    let args = split_command_line(&line);
    let size = memory.ptr_size();
    let table = alloc(ctx, (args.len() as u64 + 1) * size as u64);
    for (index, arg) in args.iter().enumerate() {
        let text = if wide {
            let va = alloc(ctx, arg.len() as u64 * 2 + 2);
            put_w(memory, va, arg);
            va
        } else {
            // (In the code page, best fits as GetCommandLineA's, #777.)
            let bytes = unicode::wide_to_cp(unicode::ACP, arg);
            let va = alloc(ctx, bytes.len() as u64 + 1);
            put_c(memory, va, &bytes);
            va
        };
        let _ = memory.write_ptr(table + index as u32 * size, text as u64);
    }
    let _ = memory.write_ptr(table + args.len() as u32 * size, 0);
    state(ctx, |s| {
        s.statics.insert(key.into(), table);
        s.statics.insert("argc".into(), args.len() as u32);
    });
    (table, args.len() as u32)
}

/// The environment as the C library hands it to `main` (`_environ`,
/// `__wgetmainargs`): `NAME=value` strings of the process's variables at
/// start-up, then NULL. MinGW programs (Git) take their whole environment
/// from it.
fn environment(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> u32 {
    let key = if wide { "wenviron" } else { "environ" };
    if let Some(table) = state(ctx, |s| s.statics.get(key).copied()) {
        return table;
    }
    let size = memory.ptr_size();
    let variables = crate::win32::env::block(ctx);
    let table = alloc(ctx, (variables.len() as u64 + 1) * size as u64);
    for (index, variable) in variables.iter().enumerate() {
        let units: Vec<u16> = variable.encode_utf16().collect();
        let text = if wide { static_wstr(ctx, memory, &units) } else { static_cstr(ctx, memory, &unicode::wide_to_cp(unicode::ACP, &units)) };
        let _ = memory.write_ptr(table + index as u32 * size, text as u64);
    }
    let _ = memory.write_ptr(table + variables.len() as u32 * size, 0);
    state(ctx, |s| s.statics.insert(key.into(), table));
    table
}

// ── Calls ────────────────────────────────────────────────────────────────

/// Call guest code with pointer-sized arguments (the whole 64-bit address:
/// an ARM64 program's comparison function may be above 4 GiB, #261).
fn guest(memory: &mut dyn GuestMemory, function: u64, args: &[u64]) -> u64 {
    memory.call_guest_at(function, args).unwrap_or(0)
}

/// Exchange the `width` bytes at `a` and at `b` (qsort's swap).
fn swap_bytes(memory: &mut dyn GuestMemory, a: u64, b: u64, width: u64) {
    let (Some(x), Some(y)) = (memory.read_bytes_at(a, width as usize), memory.read_bytes_at(b, width as usize)) else {
        return;
    };
    let _ = memory.write_bytes_at(a, &y);
    let _ = memory.write_bytes_at(b, &x);
}

/// The C runtime's bsearch over `count` elements of `width` bytes from
/// `base`, `compare(element)` giving the key's order against it: the
/// element found, if any. The elements are probed in the order Microsoft's
/// C runtime probes them (bsearch.cpp): of an even count the middle's lower
/// neighbour, and a last single element compared once. The order is what
/// a program can see: which of equal elements is found, and which
/// elements its comparison function is shown. The machine code a 64-bit
/// program runs (`native_x64("bsearch")`) does the same.
pub fn bsearch_probes(base: u64, count: u64, width: u64, mut compare: impl FnMut(u64) -> i32) -> Option<u64> {
    let (mut low, mut count) = (base, count);
    while count != 0 {
        let half = count / 2;
        if half == 0 {
            return (compare(low) == 0).then_some(low);
        }
        let lower = if count & 1 != 0 { half } else { half - 1 };
        let middle = low.wrapping_add(lower.wrapping_mul(width));
        match compare(middle) {
            0 => return Some(middle),
            order if order < 0 => count = lower,
            _ => {
                low = middle.wrapping_add(width);
                count = half;
            }
        }
    }
    None
}

fn run_atexit(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    while let Some(function) = state(ctx, |s| s.atexit.pop()) {
        guest(memory, function, &[]);
    }
}

fn execute_table(memory: &mut dyn GuestMemory, table: u32) {
    let size = memory.ptr_size();
    let first = memory.read_ptr(table).unwrap_or(0) as u32;
    let last = memory.read_ptr(table + size).unwrap_or(0) as u32;
    if first == 0 || last < first {
        return;
    }
    let mut at = last;
    while at > first {
        at -= size;
        let function = memory.read_ptr(at).unwrap_or(0);
        if function != 0 {
            guest(memory, function, &[]);
        }
    }
    let _ = memory.write_ptr(table + size, first as u64);
}

fn register_in_table(ctx: &ApiContext, memory: &mut dyn GuestMemory, table: u32, function: u64) {
    let size = memory.ptr_size();
    let mut first = memory.read_ptr(table).unwrap_or(0) as u32;
    let mut last = memory.read_ptr(table + size).unwrap_or(0) as u32;
    let mut end = memory.read_ptr(table + 2 * size).unwrap_or(0) as u32;
    if first == 0 || last >= end {
        let count = if first == 0 { 0 } else { (last - first) / size };
        let capacity = (count * 2).max(32);
        let block = alloc(ctx, (capacity * size) as u64);
        if first != 0 {
            let old = memory.read_bytes(first, (count * size) as usize).unwrap_or_default();
            let _ = memory.write_bytes(block, &old);
        }
        first = block;
        last = block + count * size;
        end = block + capacity * size;
    }
    let _ = memory.write_ptr(last, function);
    let _ = memory.write_ptr(table, first as u64);
    let _ = memory.write_ptr(table + size, (last + size) as u64);
    let _ = memory.write_ptr(table + 2 * size, end as u64);
}

/// One step of the C runtime's qsort (`qsort_steps`): compare two
/// elements (the comparison function's result), or exchange them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QsortStep {
    Compare(u64, u64),
    Swap(u64, u64),
}

/// The C runtime's qsort of `count` elements of `width` bytes from `base`,
/// as Microsoft's does it (the UCRT's qsort.cpp, which msvcrt.dll's is
/// too): a quicksort on the array in place, the median of the first,
/// middle and last elements as the partition element, the smaller part
/// sorted first and the larger kept on a stack, and parts of 8 elements or
/// fewer sorted by moving each largest element to the end. `step` compares
/// two elements (giving the comparison function's result) or exchanges
/// them. The order of the comparisons and exchanges is what a program can
/// see: it is not a stable sort, and which of equal elements ends where
/// depends on it, as do the elements its comparison function is shown. The
/// machine code a 64-bit program runs (`native_x64("qsort")`) does the
/// same.
pub fn qsort_steps(base: u64, count: u64, width: u64, mut step: impl FnMut(QsortStep) -> i32) {
    const CUTOFF: u64 = 8;
    if count < 2 || width == 0 {
        return;
    }
    let compare = |a: u64, b: u64, step: &mut dyn FnMut(QsortStep) -> i32| step(QsortStep::Compare(a, b));
    let swap = |a: u64, b: u64, step: &mut dyn FnMut(QsortStep) -> i32| {
        if a != b {
            step(QsortStep::Swap(a, b));
        }
    };
    let mut pending: Vec<(u64, u64)> = Vec::new();
    let (mut lo, mut hi) = (base, base.wrapping_add(width.wrapping_mul(count - 1)));
    loop {
        let size = (hi - lo) / width + 1;
        let mut next = None;
        if size <= CUTOFF {
            // shortsort: the largest to the end, then the rest.
            while hi > lo {
                let mut max = lo;
                let mut p = lo + width;
                while p <= hi {
                    if compare(p, max, &mut step) > 0 {
                        max = p;
                    }
                    p += width;
                }
                swap(max, hi, &mut step);
                hi -= width;
            }
        } else {
            let mut mid = lo + (size / 2) * width;
            if compare(lo, mid, &mut step) > 0 {
                swap(lo, mid, &mut step);
            }
            if compare(lo, hi, &mut step) > 0 {
                swap(lo, hi, &mut step);
            }
            if compare(mid, hi, &mut step) > 0 {
                swap(mid, hi, &mut step);
            }
            let (mut loguy, mut higuy) = (lo, hi);
            loop {
                // (Two loops, so that mid is never compared with itself.)
                if mid > loguy {
                    loop {
                        loguy += width;
                        if !(loguy < mid && compare(loguy, mid, &mut step) <= 0) {
                            break;
                        }
                    }
                }
                if mid <= loguy {
                    loop {
                        loguy += width;
                        if !(loguy <= hi && compare(loguy, mid, &mut step) <= 0) {
                            break;
                        }
                    }
                }
                loop {
                    higuy -= width;
                    if !(higuy > mid && compare(higuy, mid, &mut step) > 0) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                swap(loguy, higuy, &mut step);
                if mid == higuy {
                    mid = loguy;
                }
            }
            // The elements equal to the partition element, next to it.
            higuy += width;
            if mid < higuy {
                loop {
                    higuy -= width;
                    if !(higuy > mid && compare(higuy, mid, &mut step) == 0) {
                        break;
                    }
                }
            }
            if mid >= higuy {
                loop {
                    higuy -= width;
                    if !(higuy > lo && compare(higuy, mid, &mut step) == 0) {
                        break;
                    }
                }
            }
            // [lo, higuy] and [loguy, hi]: the smaller now, the larger later.
            if (higuy - lo) as i64 >= (hi as i64).wrapping_sub(loguy as i64) {
                if lo < higuy {
                    pending.push((lo, higuy));
                }
                if loguy < hi {
                    next = Some((loguy, hi));
                }
            } else {
                if loguy < hi {
                    pending.push((loguy, hi));
                }
                if lo < higuy {
                    next = Some((lo, higuy));
                }
            }
        }
        match next.or_else(|| pending.pop()) {
            Some((l, h)) => (lo, hi) = (l, h),
            None => return,
        }
    }
}

/// Copy at most `capacity` units of `text` plus a terminator; the secure
/// copy rules (`*_s`): 0, or ERANGE with an emptied destination.
fn secure_copy(memory: &mut dyn GuestMemory, dest: u32, capacity: u64, text: &[u16], wide: bool, truncate: bool) -> u32 {
    if dest == 0 || capacity == 0 {
        return EINVAL;
    }
    if (text.len() as u64) < capacity {
        write_units(memory, dest, text, wide, true);
        return 0;
    }
    if truncate {
        write_units(memory, dest, &text[..capacity as usize - 1], wide, true);
        return STRUNCATE;
    }
    write_units(memory, dest, &[], wide, true);
    ERANGE
}

fn units_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide { wstr(memory, va) } else { cstr(memory, va).into_iter().map(u16::from).collect() }
}

fn counted_units(memory: &mut dyn GuestMemory, va: u64, count: u64, wide: bool) -> Vec<u16> {
    let mut units = units_at(memory, va, wide);
    units.truncate(count.min(usize::MAX as u64) as usize);
    units
}

fn compare_units(a: &[u16], b: &[u16], fold: bool) -> i32 {
    let map = |u: u16| if fold { lower_unit(u) } else { u };
    for (x, y) in a.iter().map(|&u| map(u)).chain(std::iter::once(0)).zip(b.iter().map(|&u| map(u)).chain(std::iter::once(0))) {
        if x != y {
            return if x < y { -1 } else { 1 };
        }
        if x == 0 {
            break;
        }
    }
    0
}

fn to_radix(mut value: u64, radix: u32, negative: bool) -> Vec<u16> {
    let radix = radix.clamp(2, 36) as u64;
    let mut digits = Vec::new();
    loop {
        let d = (value % radix) as u32;
        digits.push(std::char::from_digit(d, radix as u32).unwrap_or('0') as u16);
        value /= radix;
        if value == 0 {
            break;
        }
    }
    if negative {
        digits.push(b'-' as u16);
    }
    digits.reverse();
    digits
}

/// The floating-point class codes of `_dclass`: FP_INFINITE 1, FP_NAN 2,
/// FP_NORMAL -1, FP_SUBNORMAL -2, FP_ZERO 0.
fn classify(value: f64) -> i32 {
    match value.classify() {
        std::num::FpCategory::Infinite => 1,
        std::num::FpCategory::Nan => 2,
        std::num::FpCategory::Normal => -1,
        std::num::FpCategory::Subnormal => -2,
        std::num::FpCategory::Zero => 0,
    }
}

fn erf(x: f64) -> f64 {
    let y = 1.0 - erfc(x.abs());
    if x < 0.0 { -y } else { y }
}

/// 1 - erf(x), computed directly so that it keeps its precision far out.
fn erfc(x: f64) -> f64 {
    // Abramowitz and Stegun 7.1.26.
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    if x < 0.0 { 2.0 - y } else { y }
}

fn lgamma(x: f64) -> f64 {
    // Lanczos approximation.
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin().abs()).ln() - lgamma(1.0 - x);
    }
    const G: [f64; 9] = [
        0.999_999_999_999_809_9, 676.5203681218851, -1259.1392167224028, 771.323_428_777_653_1, -176.615_029_162_140_6,
        12.507343278686905, -0.13857109526572012, 9.984_369_578_019_572e-6, 1.5056327351493116e-7,
    ];
    let x = x - 1.0;
    let mut a = G[0];
    let t = x + 7.5;
    for (i, g) in G.iter().enumerate().skip(1) {
        a += g / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

fn math(memory: &mut dyn GuestMemory, name: &str) -> Option<Option<u64>> {
    // Some(Some(int)) for integer results; Some(None) when XMM0 was set.
    let double = |memory: &mut dyn GuestMemory, f: fn(f64) -> f64| {
        let v = f(f64_arg(memory, 0));
        memory.set_xmm0(v.to_bits());
        Some(None)
    };
    let single = |memory: &mut dyn GuestMemory, f: fn(f32) -> f32| {
        let v = f(f32_arg(memory, 0));
        memory.set_xmm0(v.to_bits() as u64);
        Some(None)
    };
    let double2 = |memory: &mut dyn GuestMemory, f: fn(f64, f64) -> f64| {
        let v = f(f64_arg(memory, 0), f64_arg(memory, 1));
        memory.set_xmm0(v.to_bits());
        Some(None)
    };
    let single2 = |memory: &mut dyn GuestMemory, f: fn(f32, f32) -> f32| {
        let v = f(f32_arg(memory, 0), f32_arg(memory, 1));
        memory.set_xmm0(v.to_bits() as u64);
        Some(None)
    };
    let int = |v: i64| Some(Some(v as u64));
    match name {
        "fabs" => double(memory, f64::abs),
        "sqrt" => double(memory, f64::sqrt),
        "sqrtf" => single(memory, f32::sqrt),
        "sin" => double(memory, f64::sin),
        "sinf" => single(memory, f32::sin),
        "cos" => double(memory, f64::cos),
        "cosf" => single(memory, f32::cos),
        "tan" => double(memory, f64::tan),
        "tanf" => single(memory, f32::tan),
        "asin" => double(memory, f64::asin),
        "asinf" => single(memory, f32::asin),
        "acos" => double(memory, f64::acos),
        "acosf" => single(memory, f32::acos),
        "atan" => double(memory, f64::atan),
        "atanf" => single(memory, f32::atan),
        "sinh" => double(memory, f64::sinh),
        "sinhf" => single(memory, f32::sinh),
        "cosh" => double(memory, f64::cosh),
        "coshf" => single(memory, f32::cosh),
        "tanh" => double(memory, f64::tanh),
        "tanhf" => single(memory, f32::tanh),
        "asinh" => double(memory, f64::asinh),
        "asinhf" => single(memory, f32::asinh),
        "acosh" => double(memory, f64::acosh),
        "acoshf" => single(memory, f32::acosh),
        "atanh" => double(memory, f64::atanh),
        "atanhf" => single(memory, f32::atanh),
        "exp" => double(memory, f64::exp),
        "expf" => single(memory, f32::exp),
        "exp2" => double(memory, f64::exp2),
        "exp2f" => single(memory, f32::exp2),
        "expm1" => double(memory, f64::exp_m1),
        "expm1f" => single(memory, f32::exp_m1),
        "log" => double(memory, f64::ln),
        "logf" => single(memory, f32::ln),
        "log10" => double(memory, f64::log10),
        "log10f" => single(memory, f32::log10),
        "log2" => double(memory, f64::log2),
        "log2f" => single(memory, f32::log2),
        "log1p" => double(memory, f64::ln_1p),
        "log1pf" => single(memory, f32::ln_1p),
        "cbrt" => double(memory, f64::cbrt),
        "cbrtf" => single(memory, f32::cbrt),
        "ceil" => double(memory, f64::ceil),
        "ceilf" => single(memory, f32::ceil),
        "floor" => double(memory, f64::floor),
        "floorf" => single(memory, f32::floor),
        "trunc" => double(memory, f64::trunc),
        "truncf" => single(memory, f32::trunc),
        "round" => double(memory, f64::round),
        "roundf" => single(memory, f32::round),
        "rint" | "nearbyint" => double(memory, f64::round_ties_even),
        "rintf" | "nearbyintf" => single(memory, f32::round_ties_even),
        "erf" => double(memory, erf),
        "erff" => single(memory, |x| erf(x as f64) as f32),
        "erfc" => double(memory, erfc),
        "erfcf" => single(memory, |x| erfc(x as f64) as f32),
        "lgamma" | "lgammal" => double(memory, lgamma),
        "lgammaf" => single(memory, |x| lgamma(x as f64) as f32),
        "atan2" => double2(memory, f64::atan2),
        "atan2f" => single2(memory, f32::atan2),
        "pow" => double2(memory, f64::powf),
        "powf" => single2(memory, f32::powf),
        "fmod" => double2(memory, |a, b| a % b),
        "fmodf" => single2(memory, |a, b| a % b),
        "hypot" | "_hypot" => double2(memory, f64::hypot),
        "_hypotf" => single2(memory, f32::hypot),
        "copysign" | "_copysign" => double2(memory, f64::copysign),
        "copysignf" | "_copysignf" => single2(memory, f32::copysign),
        "fmax" => double2(memory, f64::max),
        "fmaxf" => single2(memory, f32::max),
        "fmin" => double2(memory, f64::min),
        "fminf" => single2(memory, f32::min),
        "remainder" => double2(memory, |a, b| a - (a / b).round_ties_even() * b),
        "remainderf" => single2(memory, |a, b| a - (a / b).round_ties_even() * b),
        "nextafter" | "nexttoward" => double2(memory, |a, b| {
            if a.is_nan() || b.is_nan() {
                return f64::NAN;
            }
            if a == b {
                return b;
            }
            if a == 0.0 {
                return f64::from_bits(1).copysign(b);
            }
            let bits = a.to_bits();
            f64::from_bits(if (b > a) == (a > 0.0) { bits + 1 } else { bits - 1 })
        }),
        "nextafterf" => single2(memory, |a, b| {
            if a.is_nan() || b.is_nan() {
                return f32::NAN;
            }
            if a == b {
                return b;
            }
            if a == 0.0 {
                return f32::from_bits(1).copysign(b);
            }
            let bits = a.to_bits();
            f32::from_bits(if (b > a) == (a > 0.0) { bits + 1 } else { bits - 1 })
        }),
        "fma" => {
            let v = f64_arg(memory, 0).mul_add(f64_arg(memory, 1), f64_arg(memory, 2));
            memory.set_xmm0(v.to_bits());
            Some(None)
        }
        "fmaf" => {
            let v = f32_arg(memory, 0).mul_add(f32_arg(memory, 1), f32_arg(memory, 2));
            memory.set_xmm0(v.to_bits() as u64);
            Some(None)
        }
        "lrint" | "llrint" => int(f64_arg(memory, 0).round_ties_even() as i64),
        "lrintf" | "llrintf" => int(f32_arg(memory, 0).round_ties_even() as i64),
        "lround" | "llround" | "llroundl" => int(f64_arg(memory, 0).round() as i64),
        "lroundf" | "llroundf" => int(f32_arg(memory, 0).round() as i64),
        "ilogb" => {
            let v = f64_arg(memory, 0);
            int(if v == 0.0 { i32::MIN as i64 } else if v.is_finite() { v.abs().log2().floor() as i64 } else { i32::MAX as i64 })
        }
        "ilogbf" => {
            let v = f32_arg(memory, 0) as f64;
            int(if v == 0.0 { i32::MIN as i64 } else if v.is_finite() { v.abs().log2().floor() as i64 } else { i32::MAX as i64 })
        }
        "_dclass" | "_ldclass" => int(classify(f64_arg(memory, 0)) as i64),
        "_fdclass" => int(classify(f32_arg(memory, 0) as f64) as i64),
        "_dsign" | "_ldsign" => int(i64::from(f64_arg(memory, 0).is_sign_negative()) * 0x8000),
        "_fdsign" => int(i64::from(f32_arg(memory, 0).is_sign_negative()) * 0x8000),
        "_isnan" => int(i64::from(f64_arg(memory, 0).is_nan())),
        "_isnanf" => int(i64::from(f32_arg(memory, 0).is_nan())),
        "_finite" => int(i64::from(f64_arg(memory, 0).is_finite())),
        "_fpclass" => {
            let v = f64_arg(memory, 0);
            let negative = v.is_sign_negative();
            int(match v.classify() {
                std::num::FpCategory::Nan => 2,
                std::num::FpCategory::Infinite => if negative { 4 } else { 0x200 },
                std::num::FpCategory::Normal => if negative { 8 } else { 0x100 },
                std::num::FpCategory::Subnormal => if negative { 0x10 } else { 0x80 },
                std::num::FpCategory::Zero => if negative { 0x20 } else { 0x40 },
            })
        }
        _ => None,
    }
}

/// Perform a C library call.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let name = alias(name.strip_prefix("_o_").unwrap_or(name));
    let count = arg_count(name)?;
    if let Some(outcome) = crate::win32::console::conio::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let signed = |value: i64| Some(ApiOutcome::wide(value as u64, count));
    let size = memory.ptr_size();
    if let Some(result) = math(memory, name) {
        return ok(result.unwrap_or(0));
    }
    match name {
        // ── Start-up and exit ──
        // _O_TEXT or _O_BINARY for the files opened after (#942).
        "_set_fmode" => {
            if p(0) != textmode::O_TEXT && p(0) != textmode::O_BINARY {
                set_errno(ctx, memory, EINVAL);
                return ok(EINVAL as u64);
            }
            let at = static_block(ctx, memory, "fmode", 4);
            let _ = memory.write_u32(at, p(0));
            ok(0)
        }
        "_set_app_type" | "__setusermatherr" | "_register_thread_local_exe_atexit_callback"
        | "_invalid_parameter_noinfo" | "_lock_locales" | "_unlock_locales" | "_tzset" | "_lock_file"
        | "_unlock_file" | "srand" | "_c_exit" | "_set_abort_behavior" | "_resetstkoflw" => {
            if name == "srand" {
                state(ctx, |s| s.seed = p(0));
            }
            if name == "_tzset" {
                set_zone_variables(ctx, memory);
            }
            ok(0)
        }
        "_configure_narrow_argv" | "_configure_wide_argv" | "_initialize_narrow_environment"
        | "_initialize_wide_environment" | "_configthreadlocale" | "_set_new_mode" | "_callnewh" | "fegetround"
        | "fesetround" | "_seh_filter_dll" | "___lc_codepage_func" | "___lc_collate_cp_func"
        | "_set_new_handler" | "_set_invalid_parameter_handler" | "_get_invalid_parameter_handler" | "_clearfp" => ok(0),
        // The UCRT's filter round `main` (`__scrt_common_main_seh`): a
        // signal handler for the exception, else EXCEPTION_CONTINUE_SEARCH
        // (the top-level filter is the dispatcher's to call; #332).
        // `_seh_filter_dll` filters only C++ exceptions, which raise no
        // signal: it always searches on.
        "_seh_filter_exe" => ok(runtime::exception_filter(ctx, memory, p(0), arg(1)).unwrap_or(0) as u32 as u64),
        "___mb_cur_max_func" => ok(u64::from(crt_ctype(ctx).max_bytes())),
        "__p___argc" => {
            let (_, argc) = argv(ctx, memory, false);
            let block = static_block(ctx, memory, "argc_slot", 4);
            let _ = memory.write_u32(block, argc);
            ok(block as u64)
        }
        "__p___argv" | "__p___wargv" => {
            let (table, _) = argv(ctx, memory, name == "__p___wargv");
            let slot = static_block(ctx, memory, name, size);
            let _ = memory.write_ptr(slot, table as u64);
            ok(slot as u64)
        }
        "_get_initial_narrow_environment" | "_get_initial_wide_environment" => {
            ok(environment(ctx, memory, name.contains("wide")) as u64)
        }
        "__p__environ" | "__p__wenviron" => {
            let table = environment(ctx, memory, name == "__p__wenviron");
            let slot = static_block(ctx, memory, name, size);
            let _ = memory.write_ptr(slot, table as u64);
            ok(slot as u64)
        }
        // The whole command line (MinGW's WinMain start-up reads it to
        // find what follows the program's name).
        "__p__acmdln" | "__p__wcmdln" => {
            let wide = name == "__p__wcmdln";
            let line = command_line(ctx, memory);
            let text = runtime::static_text(ctx, memory, &line, wide);
            ok(runtime::static_slot(ctx, memory, if wide { "wcmdln" } else { "acmdln" }, text as u64) as u64)
        }
        "__p__commode" => ok(static_block(ctx, memory, "commode", 4) as u64),
        // The default file mode (0: text), which MinGW's start-up sets.
        "__p__fmode" => ok(static_block(ctx, memory, "fmode", 4) as u64),
        // The x87 unit is as programs start with it.
        "_fpreset" => ok(0),
        "_get_wide_winmain_command_line" | "_get_narrow_winmain_command_line" => {
            // The command line after the program's name.
            let line = command_line(ctx, memory);
            let mut i = 0;
            let mut quoted = false;
            while i < line.len() && (quoted || (line[i] != b' ' as u16 && line[i] != b'\t' as u16)) {
                if line[i] == b'"' as u16 {
                    quoted = !quoted;
                }
                i += 1;
            }
            while i < line.len() && (line[i] == b' ' as u16 || line[i] == b'\t' as u16) {
                i += 1;
            }
            let rest = &line[i..];
            ok(if name.contains("wide") {
                static_wstr(ctx, memory, rest)
            } else {
                static_cstr(ctx, memory, &unicode::wide_to_cp(unicode::ACP, rest))
            } as u64)
        }
        "_initterm" | "_initterm_e" => {
            let (mut at, end) = (p(0), p(1));
            while at < end {
                let function = memory.read_ptr(at).unwrap_or(0);
                if function != 0 {
                    let result = guest(memory, function, &[]) as u32;
                    if name == "_initterm_e" && result != 0 {
                        return ok(result as u64);
                    }
                }
                at += size;
            }
            ok(0)
        }
        "_initialize_onexit_table" => {
            let _ = memory.write_bytes(p(0), &vec![0u8; size as usize * 3]);
            ok(0)
        }
        "_register_onexit_function" => {
            register_in_table(ctx, memory, p(0), arg(1));
            ok(0)
        }
        "_execute_onexit_table" => {
            execute_table(memory, p(0));
            ok(0)
        }
        "_crt_atexit" => {
            state(ctx, |s| s.atexit.push(arg(0)));
            ok(0)
        }
        "_cexit" => {
            run_atexit(ctx, memory);
            flush_streams(ctx);
            ok(0)
        }
        "exit" | "_exit" => {
            if name == "exit" {
                run_atexit(ctx, memory);
            }
            // (The streams' buffers too, for _exit as well: on Windows
            // the run-time's DLL writes them as the process ends, #999.)
            flush_streams(ctx);
            flush_stderr();
            Some(ApiOutcome { value: p(0), wide: None, arg_count: count, exit_code: Some(p(0)) })
        }
        "abort" | "terminate" | "_purecall" | "_invalid_parameter_noinfo_noreturn" | "_wassert"
        | "_invoke_watson" => {
            if name == "abort" {
                // SIGABRT's handler first, as raise(SIGABRT) (#332); the
                // process ends with 3 all the same.
                runtime::abort_signal(ctx, memory);
                if memory.resume_pending() || memory.stopping() {
                    return ok(0);
                }
            }
            if name == "_wassert" {
                let message = String::from_utf16_lossy(&wstr(memory, arg(0)));
                let file = String::from_utf16_lossy(&wstr(memory, arg(1)));
                eprintln!("[ucrt] assertion failed: {message} ({file}:{})", p(2));
            } else {
                eprintln!("[ucrt] {name}()");
            }
            Some(ApiOutcome { value: 3, wide: None, arg_count: count, exit_code: Some(3) })
        }
        "_errno" => ok(errno_block(ctx, memory) as u64),
        "__doserrno" => ok(errno_block(ctx, memory) as u64 + 4),
        "_set_errno" | "_set_doserrno" => {
            let block = errno_block(ctx, memory) + if name == "_set_errno" { 0 } else { 4 };
            let _ = memory.write_u32(block, p(0));
            ok(0)
        }
        // ── Heap ──
        "malloc" | "_malloc_base" => ok(alloc_grow(ctx, memory, arg(0)) as u64),
        "calloc" | "_calloc_base" => {
            let bytes = arg(0).saturating_mul(arg(1));
            let block = alloc_grow(ctx, memory, bytes);
            if block != 0 {
                let _ = memory.fill_bytes(block, 0, bytes as usize);
            }
            ok(block as u64)
        }
        "free" | "_free_base" => {
            release(ctx, p(0));
            ok(0)
        }
        "realloc" | "_recalloc" => {
            let (old, bytes) = if name == "realloc" { (p(0), arg(1)) } else { (p(0), arg(1).saturating_mul(arg(2))) };
            if old == 0 {
                let block = alloc_grow(ctx, memory, bytes);
                if name == "_recalloc" && block != 0 {
                    let _ = memory.fill_bytes(block, 0, bytes as usize);
                }
                return ok(block as u64);
            }
            if bytes == 0 && name == "realloc" {
                release(ctx, old);
                return ok(0);
            }
            let old_size = ctx.shared.borrow().heap.size_of(old).unwrap_or(0) as u64;
            // (In place while it fits in what the block takes, #656.)
            if u32::try_from(bytes).is_ok_and(|bytes| ctx.shared.borrow().heap.resize_in_place(old, bytes)) {
                if name == "_recalloc" && bytes > old_size {
                    let _ = memory.fill_bytes(old + old_size as u32, 0, (bytes - old_size) as usize);
                }
                return ok(old as u64);
            }
            let block = alloc_grow(ctx, memory, bytes);
            if block == 0 {
                return ok(0);
            }
            let contents = memory.read_bytes(old, old_size as usize).unwrap_or_default();
            let _ = memory.write_bytes(block, &contents);
            if name == "_recalloc" {
                let _ = memory.fill_bytes(block + old_size as u32, 0, (bytes - old_size) as usize);
            }
            release(ctx, old);
            ok(block as u64)
        }
        "_aligned_malloc" | "_aligned_offset_malloc" | "_aligned_realloc" => {
            let (bytes, alignment, offset, old) = match name {
                "_aligned_malloc" => (arg(0), arg(1), 0, 0),
                "_aligned_offset_malloc" => (arg(0), arg(1), arg(2), 0),
                _ => (arg(1), arg(2), 0, p(0)),
            };
            // (The heap keeps which block each came from: a 64-bit
            // program's `_aligned_malloc` and `_aligned_free` are answered
            // without the process's lock, `lockless::heap_call`, #213.)
            let heap = ctx.shared.borrow().heap.same();
            let (Ok(bytes), Ok(alignment), Ok(offset)) = (u32::try_from(bytes), u32::try_from(alignment), u32::try_from(offset)) else {
                return ok(0);
            };
            let Some(aligned) = heap.aligned_alloc(bytes, alignment, offset) else {
                return ok(0);
            };
            if old != 0 {
                let old_size = heap.aligned_block(old).map_or(0, |(_, left)| left);
                let contents = memory.read_bytes(old, old_size.min(bytes) as usize).unwrap_or_default();
                let _ = memory.write_bytes(aligned, &contents);
                heap.aligned_free(old);
            }
            ok(aligned as u64)
        }
        "_aligned_free" => {
            ctx.shared.borrow().heap.aligned_free(p(0));
            ok(0)
        }
        "_strdup" | "_wcsdup" => {
            if arg(0) == 0 {
                return ok(0);
            }
            let wide = name == "_wcsdup";
            let text = units_at(memory, arg(0), wide);
            let block = alloc(ctx, (text.len() as u64 + 1) * if wide { 2 } else { 1 });
            write_units(memory, block, &text, wide, true);
            ok(block as u64)
        }
        // ── Strings ──
        "strlen" | "wcslen" => ok(units_at(memory, arg(0), name == "wcslen").len() as u64),
        "strnlen" | "wcsnlen" | "__strncnt" => {
            let wide = name == "wcsnlen";
            // Read page by page: a large limit must not run past the end of
            // the string's mapping (a string at the top of the stack).
            let limit = arg(1).min(1 << 30) as usize;
            let unit = if wide { 2 } else { 1 };
            let mut length = 0usize;
            while length < limit {
                let va = arg(0) + (length * unit) as u64;
                let chunk = ((0x1000 - (va & 0xFFF)) as usize / unit).clamp(1, limit - length);
                let units = read_units(memory, va, chunk, wide);
                if units.len() < chunk {
                    break;
                }
                if let Some(end) = units.iter().position(|&u| u == 0) {
                    length += end;
                    break;
                }
                length += chunk;
            }
            ok(length as u64)
        }
        // strcoll and wcscoll compare as strcmp does in the "C" locale
        // (Lua's table.sort with Notepad Next's language list), and
        // _stricoll and _wcsicoll as _stricmp (#700): the C runtime's
        // locale stays "C" here, whose collation is code units, not
        // CompareString's order.
        "strcmp" | "wcscmp" | "_stricmp" | "_wcsicmp" | "_wcsicmp_l" | "strcoll" | "wcscoll" | "_stricoll" | "_wcsicoll"
        | "_strcoll_l" | "_wcscoll_l" | "_stricoll_l" | "_wcsicoll_l" => {
            let wide = name.starts_with('w') || name.starts_with("_w");
            let (x, y) = (units_at(memory, arg(0), wide), units_at(memory, arg(1), wide));
            signed(compare_units(&x, &y, name.contains("icmp") || name.contains("icoll")) as i64)
        }
        "strncmp" | "wcsncmp" | "_strnicmp" | "_wcsnicmp" => {
            let wide = name.starts_with('w') || name.starts_with("_w");
            let (x, y) = (counted_units(memory, arg(0), arg(2), wide), counted_units(memory, arg(1), arg(2), wide));
            signed(compare_units(&x, &y, name.contains("icmp")) as i64)
        }
        // The memory functions (vcruntime's; MinGW's UCRT programs import
        // them through api-ms-win-crt-private).
        "memcpy" | "memmove" => {
            let length = arg(2).min(1 << 30) as usize;
            if let Some(bytes) = memory.read_bytes(p(1), length) {
                let _ = memory.write_bytes(p(0), &bytes);
            }
            ok(arg(0))
        }
        // (source, destination, count): each pair of bytes swapped (VLC's
        // ES demuxer reads byte-swapped DTS and AC-3 with it); an odd
        // last byte is left out.
        "_swab" => {
            let length = (arg(2) as i32).clamp(0, 1 << 30) as usize & !1;
            if let Some(mut bytes) = memory.read_bytes(p(0), length) {
                for pair in bytes.chunks_exact_mut(2) {
                    pair.swap(0, 1);
                }
                let _ = memory.write_bytes(p(1), &bytes);
            }
            ok(0)
        }
        "memset" => {
            let _ = memory.fill_bytes(p(0), arg(1) as u8, arg(2).min(usize::MAX as u64) as usize);
            ok(arg(0))
        }
        "memcmp" => {
            let length = arg(2).min(1 << 30) as usize;
            let a = memory.read_bytes(p(0), length).unwrap_or_default();
            let b = memory.read_bytes(p(1), length).unwrap_or_default();
            let order = a.iter().zip(&b).find(|(x, y)| x != y).map_or(0i64, |(x, y)| i64::from(*x) - i64::from(*y));
            signed(order)
        }
        "memchr" => {
            let length = arg(2).min(1 << 30) as usize;
            let bytes = memory.read_bytes(p(0), length).unwrap_or_default();
            ok(bytes.iter().position(|&b| b == arg(1) as u8).map_or(0, |i| arg(0) + i as u64))
        }
        // The terminator counts as part of the string: looking for 0 finds it.
        "strchr" | "strrchr" | "wcschr" | "wcsrchr" => {
            let wide = name.starts_with('w');
            let text = units_at(memory, arg(0), wide);
            let unit = if wide { arg(1) as u16 } else { u16::from(arg(1) as u8) };
            let found = if unit == 0 {
                Some(text.len())
            } else if name == "strrchr" || name == "wcsrchr" {
                text.iter().rposition(|&u| u == unit)
            } else {
                text.iter().position(|&u| u == unit)
            };
            ok(found.map_or(0, |i| arg(0) + (i as u64) * if wide { 2 } else { 1 }))
        }
        "strstr" | "wcsstr" => {
            let wide = name == "wcsstr";
            let (hay, needle) = (units_at(memory, arg(0), wide), units_at(memory, arg(1), wide));
            let found = if needle.is_empty() { Some(0) } else { hay.windows(needle.len()).position(|w| w == needle.as_slice()) };
            ok(found.map_or(0, |i| arg(0) + (i as u64) * if wide { 2 } else { 1 }))
        }
        "strcpy" | "wcscpy" => {
            let wide = name == "wcscpy";
            let text = units_at(memory, arg(1), wide);
            write_units(memory, p(0), &text, wide, true);
            ok(arg(0))
        }
        "strncpy" | "wcsncpy" => {
            let wide = name == "wcsncpy";
            // The text, then zeros up to the count, written in place: a
            // count the program got wrong makes no buffer that big (#348).
            let text = counted_units(memory, arg(1), arg(2), wide);
            write_units(memory, p(0), &text, wide, false);
            let unit = if wide { 2 } else { 1 };
            let rest = arg(2).saturating_sub(text.len() as u64).saturating_mul(unit);
            let _ = memory.fill_bytes_at(arg(0).wrapping_add(text.len() as u64 * unit), 0, rest.min(usize::MAX as u64) as usize);
            ok(arg(0))
        }
        "strcat" => {
            let mut text = units_at(memory, arg(0), false);
            text.extend(units_at(memory, arg(1), false));
            write_units(memory, p(0), &text, false, true);
            ok(arg(0))
        }
        "strncat" => {
            let mut text = units_at(memory, arg(0), false);
            text.extend(counted_units(memory, arg(1), arg(2), false));
            write_units(memory, p(0), &text, false, true);
            ok(arg(0))
        }
        "strcpy_s" | "wcscpy_s" => {
            let wide = name == "wcscpy_s";
            let text = units_at(memory, arg(2), wide);
            ok(secure_copy(memory, p(0), arg(1), &text, wide, false) as u64)
        }
        "strncpy_s" | "wcsncpy_s" => {
            let wide = name == "wcsncpy_s";
            let text = counted_units(memory, arg(2), arg(3), wide);
            ok(secure_copy(memory, p(0), arg(1), &text, wide, truncating(arg(3))) as u64)
        }
        "strcat_s" | "wcscat_s" => {
            let wide = name == "wcscat_s";
            let mut text = units_at(memory, arg(0), wide);
            text.extend(units_at(memory, arg(2), wide));
            ok(secure_copy(memory, p(0), arg(1), &text, wide, false) as u64)
        }
        "memcpy_s" | "wmemcpy_s" => {
            let unit = if name == "wmemcpy_s" { 2 } else { 1 };
            let (capacity, length) = (arg(1) * unit, arg(3) * unit);
            if length == 0 {
                return ok(0);
            }
            if p(0) == 0 {
                return ok(EINVAL as u64);
            }
            if length > capacity || p(2) == 0 {
                let _ = memory.fill_bytes(p(0), 0, capacity.min(usize::MAX as u64) as usize);
                return ok(if p(2) == 0 { EINVAL } else { ERANGE } as u64);
            }
            let bytes = memory.read_bytes(p(2), length as usize).unwrap_or_default();
            let _ = memory.write_bytes(p(0), &bytes);
            ok(0)
        }
        "strcspn" | "strspn" | "strpbrk" | "wcspbrk" => {
            let wide = name == "wcspbrk";
            let (text, set) = (units_at(memory, arg(0), wide), units_at(memory, arg(1), wide));
            let position = match name {
                "strspn" => text.iter().position(|u| !set.contains(u)).unwrap_or(text.len()),
                _ => text.iter().position(|u| set.contains(u)).unwrap_or(text.len()),
            };
            match name {
                "strcspn" | "strspn" => ok(position as u64),
                _ => ok(if position < text.len() { arg(0) + position as u64 * if wide { 2 } else { 1 } } else { 0 }),
            }
        }
        "wcstok_s" => {
            // wcstok_s(string, delimiters, &context)
            let start = if arg(0) != 0 { arg(0) } else { memory.read_ptr(p(2)).unwrap_or(0) };
            if start == 0 {
                return ok(0);
            }
            let set = wstr(memory, arg(1));
            let text = wstr(memory, start);
            let Some(first) = text.iter().position(|u| !set.contains(u)) else {
                let _ = memory.write_ptr(p(2), start + text.len() as u64 * 2);
                return ok(0);
            };
            let end = text[first..].iter().position(|u| set.contains(u)).map(|e| e + first);
            let token = start + first as u64 * 2;
            match end {
                Some(e) => {
                    let _ = memory.write_bytes((start + e as u64 * 2) as u32, &[0, 0]);
                    let _ = memory.write_ptr(p(2), start + (e as u64 + 1) * 2);
                }
                None => {
                    let _ = memory.write_ptr(p(2), start + text.len() as u64 * 2);
                }
            }
            ok(token)
        }
        "_wcslwr" | "_wcsupr_s" => {
            let text: Vec<u16> = wstr(memory, arg(0))
                .into_iter()
                .map(|u| if name == "_wcslwr" { lower_unit(u) } else { upper_unit(u) })
                .collect();
            put_w(memory, p(0), &text);
            ok(if name == "_wcslwr" { arg(0) } else { 0 })
        }
        "strerror" => ok(static_cstr(ctx, memory, error_text(p(0)).as_bytes()) as u64),
        "_wcserror_s" => {
            // (buffer, size, errnum)
            let text: Vec<u16> = ascii(error_text(p(2)));
            ok(secure_copy(memory, p(0), arg(1), &text, true, true).min(1) as u64 * 0)
        }
        "strncat_s" | "wcsncat_s" => {
            // (dest, size, source, count): count may be _TRUNCATE.
            let wide = name == "wcsncat_s";
            let mut text = units_at(memory, arg(0), wide);
            text.extend(counted_units(memory, arg(2), arg(3), wide));
            ok(secure_copy(memory, p(0), arg(1), &text, wide, truncating(arg(3))) as u64)
        }
        "strtok_s" => {
            // strtok_s(string, delimiters, &context)
            let start = if arg(0) != 0 { arg(0) } else { memory.read_ptr(p(2)).unwrap_or(0) };
            if start == 0 {
                return ok(0);
            }
            let set = cstr(memory, arg(1));
            let text = cstr(memory, start);
            let Some(first) = text.iter().position(|u| !set.contains(u)) else {
                let _ = memory.write_ptr(p(2), start + text.len() as u64);
                return ok(0);
            };
            let end = text[first..].iter().position(|u| set.contains(u)).map(|e| e + first);
            match end {
                Some(e) => {
                    let _ = memory.write_bytes((start + e as u64) as u32, &[0]);
                    let _ = memory.write_ptr(p(2), start + e as u64 + 1);
                }
                None => {
                    let _ = memory.write_ptr(p(2), start + text.len() as u64);
                }
            }
            ok(start + first as u64)
        }
        "strerror_s" => {
            let text: Vec<u16> = ascii(error_text(p(2)));
            ok(secure_copy(memory, p(0), arg(1), &text, false, true).min(1) as u64 * 0)
        }
        "_mbsinc" => ok(arg(0) + 1),
        "_mbsdec" => ok(if arg(1) > arg(0) { arg(1) - 1 } else { 0 }),
        "wcstombs" | "_wcstombs_l" => {
            // (destination or NULL, source, most bytes[, locale]): in the
            // locale's LC_CTYPE (the current one's: #782; one given:
            // #796). A character it cannot say among those it gets to:
            // -1 and EILSEQ, with what `narrowed` wrote until then.
            let ctype = if name == "wcstombs" { crt_ctype(ctx) } else { ctype_of(ctx, arg(3)) };
            let most = if p(0) == 0 { usize::MAX } else { arg(2) as usize };
            let made = ctype.narrowed(&wstr(memory, arg(1)), most);
            if p(0) != 0 {
                let mut bytes = made.bytes.clone();
                if made.terminated {
                    bytes.push(0);
                }
                let _ = memory.write_bytes(p(0), &bytes);
            }
            if made.failed {
                set_errno(ctx, memory, EILSEQ);
                return signed(-1);
            }
            ok(made.bytes.len() as u64)
        }
        "mbsrtowcs" => {
            // mbsrtowcs(dest, &source, count, state)
            // In the C locale (#785); what is no character: -1, EILSEQ.
            let source = memory.read_ptr(p(1)).unwrap_or(0);
            let Ok(text) = crt_ctype(ctx).widen(&cstr(memory, source)) else {
                set_errno(ctx, memory, EILSEQ);
                return signed(-1);
            };
            if p(0) == 0 {
                return ok(text.len() as u64);
            }
            let n = text.len().min(arg(2) as usize);
            let complete = n == text.len() && n < arg(2) as usize;
            write_units(memory, p(0), &text[..n], true, complete);
            let _ = memory.write_ptr(p(1), if complete { 0 } else { source + n as u64 });
            ok(n as u64)
        }
        // ── Characters ──
        "tolower" | "toupper" => {
            let c = p(0) as i32;
            if !(0..256).contains(&c) {
                return signed(c as i64);
            }
            let b = c as u8;
            ok(if name == "tolower" { b.to_ascii_lowercase() } else { b.to_ascii_uppercase() } as u64)
        }
        "towlower" | "_towlower_l" => ok(lower_unit(p(0) as u16) as u64),
        "towupper" | "_towupper_l" => ok(upper_unit(p(0) as u16) as u64),
        "iscntrl" | "isgraph" | "ispunct" => ok(u64::from(ascii_class(name, p(0)))),
        "isalnum" | "isalpha" | "isdigit" | "islower" | "isupper" | "isprint" | "isspace" | "isxdigit" => {
            let flags = ctype(p(0));
            let set = match name {
                "isalnum" => ALPHA | DIGIT,
                "isalpha" => ALPHA,
                "isdigit" => DIGIT,
                "islower" => LOWER,
                "isupper" => UPPER,
                "isspace" => SPACE,
                "isxdigit" => HEX,
                _ => {
                    return ok(u64::from((0x20..0x7F).contains(&p(0))));
                }
            };
            ok((flags & set) as u64)
        }
        "iswupper" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_uppercase))),
        "iswlower" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_lowercase))),
        "iswascii" => ok(u64::from(p(0) & 0xFFFF < 0x80)),
        "iswdigit" => ok(u64::from((b'0' as u32..=b'9' as u32).contains(&(p(0) & 0xFFFF)))),
        "iswspace" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_whitespace))),
        "iswalpha" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_alphabetic))),
        "__pctype_func" => {
            let key = "pctype";
            if let Some(va) = state(ctx, |s| s.statics.get(key).copied()) {
                return ok(va as u64 + 2);
            }
            let table = alloc(ctx, 258 * 2);
            let mut bytes = vec![0u8; 2];
            for c in 0..256u32 {
                bytes.extend_from_slice(&ctype(c).to_le_bytes());
            }
            bytes.extend_from_slice(&[0, 0]);
            let _ = memory.write_bytes(table, &bytes);
            state(ctx, |s| s.statics.insert(key.into(), table));
            ok(table as u64 + 2)
        }
        // ── Numbers ──
        "strtol" | "strtoul" | "strtoll" | "strtoull" | "_strtoui64" | "wcstol" | "wcstoul" | "wcstoll" | "wcstoull"
        | "_wcstoui64" | "atoi" | "atol" | "_atoi64" | "_wtoi" => {
            let wide = name.starts_with('w') || name.starts_with("_w");
            let text = units_at(memory, arg(0), wide);
            let base = if name.contains("ato") || name == "_wtoi" { 10 } else { p(2) };
            let (value, negative, used, overflow) = parse_integer(&text, base);
            if !name.contains("ato") && name != "_wtoi" && arg(1) != 0 {
                let _ = memory.write_ptr(p(1), if used == 0 { arg(0) } else { arg(0) + used as u64 * if wide { 2 } else { 1 } });
            }
            let bits = match name {
                "strtoll" | "strtoull" | "_strtoui64" | "wcstoll" | "wcstoull" | "_wcstoui64" | "_atoi64" => 64,
                _ => 32,
            };
            let unsigned = name.contains("toul") || name.contains("toui");
            let result: u64 = if unsigned {
                let max = if bits == 64 { u64::MAX } else { u32::MAX as u64 };
                if overflow || value > max {
                    set_errno(ctx, memory, ERANGE);
                    max
                } else if negative {
                    value.wrapping_neg() & max
                } else {
                    value
                }
            } else {
                let (min, max) = if bits == 64 { (i64::MIN as i128, i64::MAX as i128) } else { (i32::MIN as i128, i32::MAX as i128) };
                let v = if negative { -(value as i128) } else { value as i128 };
                let clamped = if overflow { if negative { min } else { max } } else { v.clamp(min, max) };
                if clamped != v || overflow {
                    set_errno(ctx, memory, ERANGE);
                }
                clamped as i64 as u64
            };
            ok(if bits == 32 && !unsigned { result as i32 as i64 as u64 } else { result })
        }
        "strtod" | "strtof" | "wcstod" | "wcstof" | "atof" => {
            let wide = name.starts_with('w');
            let text = units_at(memory, arg(0), wide);
            let (value, used) = parse_float(&text);
            if name != "atof" && arg(1) != 0 {
                let _ = memory.write_ptr(p(1), arg(0) + used as u64 * if wide { 2 } else { 1 });
            }
            if name.ends_with('f') && name != "atof" {
                memory.set_xmm0((value as f32).to_bits() as u64);
            } else {
                memory.set_xmm0(value.to_bits());
            }
            ok(0)
        }
        "_i64toa" | "_ui64toa" => {
            let negative = name == "_i64toa" && (arg(0) as i64) < 0 && p(2) == 10;
            let magnitude = if negative { (arg(0) as i64).unsigned_abs() } else { arg(0) };
            write_units(memory, p(1), &to_radix(magnitude, p(2), negative), false, true);
            ok(arg(1))
        }
        "_ltoa_s" | "_i64tow_s" | "_ltow_s" | "_itow_s" | "_itoa_s" | "_ultow_s" | "_ui64tow_s" => {
            // (value, buffer, size, radix): only base 10 shows a sign.
            let wide = name.contains('w');
            let full = matches!(name, "_i64tow_s" | "_ui64tow_s");
            let unsigned = name.starts_with("_u");
            let value = if full { arg(0) as i64 } else if unsigned { p(0) as i64 } else { p(0) as i32 as i64 };
            let negative = !unsigned && value < 0 && p(3) == 10;
            let magnitude = if negative { value.unsigned_abs() } else if full { value as u64 } else { value as u32 as u64 };
            let text = to_radix(magnitude, p(3), negative);
            ok(secure_copy(memory, p(1), arg(2), &text, wide, false) as u64)
        }
        "abs" => signed((p(0) as i32).unsigned_abs() as i64),
        "llabs" => signed((arg(0) as i64).unsigned_abs() as i64),
        "div" => {
            let (n, d) = (p(0) as i32, p(1) as i32);
            if d == 0 {
                return ok(0);
            }
            ok(((n / d) as u32 as u64) | (((n % d) as u32 as u64) << 32))
        }
        "lldiv" | "imaxdiv" => {
            // A 16-byte structure: returned through the hidden first argument.
            let (n, d) = (arg(1) as i64, arg(2) as i64);
            if d != 0 {
                let _ = memory.write_u64(p(0), (n / d) as u64);
                let _ = memory.write_u64(p(0) + 8, (n % d) as u64);
            }
            ok(arg(0))
        }
        "_rotl" => ok((p(0).rotate_left(p(1) & 31)) as u64),
        "rand" => {
            let next = state(ctx, |s| {
                s.seed = s.seed.wrapping_mul(214013).wrapping_add(2531011);
                (s.seed >> 16) & 0x7FFF
            });
            ok(next as u64)
        }
        "rand_s" => {
            let mut value = [0u8; 4];
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos();
            let mixed = seed.wrapping_mul(0x9E37_79B9) ^ state(ctx, |s| {
                s.seed = s.seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                s.seed
            });
            value.copy_from_slice(&mixed.to_le_bytes());
            let _ = memory.write_bytes(p(0), &value);
            ok(0)
        }
        "qsort" => {
            // qsort(base, count, width, compare). A 64-bit program runs it
            // as machine code (`native_x64`), which comes here only for the
            // arguments the C runtime refuses; a 32-bit one here. The
            // comparison function is shown the elements in place.
            let (base, count, width, compare) = (arg(0), arg(1), arg(2), arg(3));
            if (base == 0 && count != 0) || width == 0 || compare == 0 {
                // (_VALIDATE_RETURN_VOID: errno EINVAL.)
                set_errno(ctx, memory, EINVAL);
                return ok(0);
            }
            qsort_steps(base, count, width, |step| match step {
                QsortStep::Compare(a, b) => guest(memory, compare, &[a, b]) as u32 as i32,
                QsortStep::Swap(a, b) => {
                    swap_bytes(memory, a, b, width);
                    0
                }
            });
            ok(0)
        }
        "bsearch" => {
            // bsearch(key, base, count, width, compare). A 64-bit program
            // runs it as machine code (`native_x64`), which comes here only
            // for the arguments the C runtime refuses; a 32-bit one here.
            let (key, base, count, width, compare) = (arg(0), arg(1), arg(2), arg(3), arg(4));
            if width == 0 || compare == 0 || (base == 0 && count != 0) {
                // (_VALIDATE_RETURN: errno EINVAL, no element.)
                set_errno(ctx, memory, EINVAL);
                return ok(0);
            }
            let found = bsearch_probes(base, count, width, |element| guest(memory, compare, &[key, element]) as u32 as i32);
            ok(found.unwrap_or(0))
        }
        "nan" | "nanf" => {
            if name == "nan" {
                memory.set_xmm0(f64::NAN.to_bits());
            } else {
                memory.set_xmm0(f32::NAN.to_bits() as u64);
            }
            ok(0)
        }
        "ldexp" | "scalbn" => {
            let exp = p(usize::from(!memory.is_arm64())) as i32;
            let v = f64_arg(memory, 0) * 2f64.powi(exp);
            memory.set_xmm0(v.to_bits());
            ok(0)
        }
        "scalbnf" => {
            let exp = p(usize::from(!memory.is_arm64())) as i32;
            let v = f32_arg(memory, 0) * 2f32.powi(exp);
            memory.set_xmm0(v.to_bits() as u64);
            ok(0)
        }
        "frexp" => {
            let out = p(usize::from(!memory.is_arm64()));
            let v = f64_arg(memory, 0);
            let (mantissa, exponent) = if v == 0.0 || !v.is_finite() {
                (v, 0)
            } else {
                let e = v.abs().log2().floor() as i32 + 1;
                let m = v / 2f64.powi(e);
                if m.abs() >= 1.0 { (m / 2.0, e + 1) } else if m.abs() < 0.5 { (m * 2.0, e - 1) } else { (m, e) }
            };
            let _ = memory.write_u32(out, exponent as u32);
            memory.set_xmm0(mantissa.to_bits());
            ok(0)
        }
        "modf" => {
            let out = p(usize::from(!memory.is_arm64()));
            let v = f64_arg(memory, 0);
            let whole = v.trunc();
            let _ = memory.write_u64(out, whole.to_bits());
            memory.set_xmm0(if v.is_infinite() { 0.0f64.copysign(v) } else { v - whole }.to_bits());
            ok(0)
        }
        "modff" => {
            let out = p(usize::from(!memory.is_arm64()));
            let v = f32_arg(memory, 0);
            let whole = v.trunc();
            let _ = memory.write_u32(out, whole.to_bits());
            memory.set_xmm0((v - whole).to_bits() as u64);
            ok(0)
        }
        "_dtest" | "_ldtest" => {
            let v = f64::from_bits(memory.read_u64(p(0)).unwrap_or(0));
            signed(classify(v) as i64)
        }
        "_fdtest" => {
            let v = f32::from_bits(memory.read_u32(p(0)).unwrap_or(0));
            signed(classify(v as f64) as i64)
        }
        "_control87" => ok(0x0009_001F),
        "_controlfp_s" => {
            if p(0) != 0 {
                let _ = memory.write_u32(p(0), 0x0009_001F);
            }
            ok(0)
        }
        // ── Locale: "C" until the program sets another (`locale`, #782) ──
        "setlocale" | "_wsetlocale" => {
            let wide = name == "_wsetlocale";
            let asked = (p(1) != 0).then(|| if wide { String::from_utf16_lossy(&wstr(memory, arg(1))) } else { String::from_utf8_lossy(&cstr(memory, arg(1))).into_owned() });
            match state(ctx, |s| s.locales.set(p(0), asked.as_deref())) {
                Some(text) if wide => ok(static_wstr(ctx, memory, &ascii(&text)) as u64),
                Some(text) => ok(static_cstr(ctx, memory, text.as_bytes()) as u64),
                None => ok(0),
            }
        }
        // A locale of the program's own (#796): the `_l` functions
        // convert in it, whatever setlocale's is then. NULL for a
        // category or a name setlocale would not take, and for no name.
        "_create_locale" | "_wcreate_locale" | "_get_current_locale" => {
            let ctype = match name {
                "_get_current_locale" => Some(crt_ctype(ctx)),
                _ if p(1) == 0 => None,
                "_wcreate_locale" => locale::create(p(0), &String::from_utf16_lossy(&wstr(memory, arg(1)))),
                _ => locale::create(p(0), &String::from_utf8_lossy(&cstr(memory, arg(1)))),
            };
            let Some(ctype) = ctype else { return ok(0) };
            let block = alloc(ctx, 64);
            let _ = memory.write_bytes(block, &[0u8; 64]);
            state(ctx, |s| s.created.insert(block, ctype));
            ok(block as u64)
        }
        "_free_locale" => {
            // (NULL: nothing.)
            state(ctx, |s| s.created.remove(&p(0)));
            release(ctx, p(0));
            ok(0)
        }
        "___mb_cur_max_l_func" => ok(u64::from(ctype_of(ctx, arg(0)).max_bytes())),
        "___lc_locale_name_func" => ok(static_block(ctx, memory, "lc_names", size * 6) as u64),
        "localeconv" => {
            if let Some(va) = state(ctx, |s| s.statics.get("lconv").copied()) {
                return ok(va as u64);
            }
            // lconv: 10 char*, 8 chars, 4 more chars, 6 wchar_t*.
            let block = alloc(ctx, size as u64 * 18 + 16);
            let _ = memory.write_bytes(block, &vec![0u8; size as usize * 18 + 16]);
            let empty = static_cstr(ctx, memory, b"");
            let dot = static_cstr(ctx, memory, b".");
            for index in 0..10 {
                let _ = memory.write_ptr(block + index * size, if index == 0 { dot } else { empty } as u64);
            }
            let _ = memory.write_bytes(block + 10 * size, &[127u8; 8]);
            let wide_at = block + 10 * size + 8 + (size - 8 % size) % size;
            let wempty = static_wstr(ctx, memory, &[]);
            let wdot = static_wstr(ctx, memory, &ascii("."));
            for index in 0..6 {
                let _ = memory.write_ptr(wide_at + index * size, if index == 0 { wdot } else { wempty } as u64);
            }
            state(ctx, |s| s.statics.insert("lconv".into(), block));
            ok(block as u64)
        }
        "_Getdays" | "_Getmonths" => {
            let text = if name == "_Getdays" { time_names() } else { month_names() };
            let block = alloc(ctx, text.len() as u64 + 1);
            put_c(memory, block, text.as_bytes());
            ok(block as u64)
        }
        "_W_Getdays" | "_W_Getmonths" => {
            let text = if name == "_W_Getdays" { time_names() } else { month_names() };
            let units: Vec<u16> = text.encode_utf16().collect();
            let block = alloc(ctx, units.len() as u64 * 2 + 2);
            put_w(memory, block, &units);
            ok(block as u64)
        }
        "_Gettnames" | "_W_Gettnames" => {
            let block = alloc(ctx, 0x400);
            let _ = memory.write_bytes(block, &[0u8; 0x400]);
            ok(block as u64)
        }
        // ── Environment ──
        "getenv" | "_wgetenv" => {
            let wide = name == "_wgetenv";
            // The name in UTF-8 (`path_arg`: a narrow one from the code
            // page); the value to `_wgetenv` whole, to `getenv` in the code
            // page with best fits, as the C runtime's narrow environment
            // has it (#783).
            let key = path_arg(ctx, memory, arg(0), wide);
            let value = crate::win32::env::get(ctx, &String::from_utf8_lossy(&key));
            let answer = match value {
                Some(value) if wide => static_wstr(ctx, memory, &value.encode_utf16().collect::<Vec<_>>()),
                Some(value) => static_cstr(ctx, memory, &unicode::string_to_cp(&value)),
                None => 0,
            };
            // The same answer, until the environment changes, for a
            // 64-bit program's next getenv of the name without the
            // process's lock (`lockless::heap_call`, #213): the string is
            // the value's for good (`static_cstr`).
            if !wide {
                ctx.shared.borrow().heap.note_getenv(key.to_ascii_uppercase(), answer);
            }
            ok(answer as u64)
        }
        "getenv_s" | "_wgetenv_s" => {
            // getenv_s(&required, buffer, size, name): the value and its
            // size in characters (with its zero; 0 when not set), or ERANGE
            // (34) when the buffer is too small.
            let wide = name == "_wgetenv_s";
            let key = String::from_utf8_lossy(&path_arg(ctx, memory, arg(3), wide)).into_owned();
            let value = crate::win32::env::get(ctx, &key);
            let (required, result) = getenv_s_result(value.as_deref(), arg(2) as usize, wide);
            let _ = memory.write_ptr(p(0), required as u64);
            if p(1) != 0 && arg(2) > 0 {
                let _ = memory.write_bytes(p(1), &result);
            }
            ok(if result.is_empty() && required > arg(2) as usize { 34 } else { 0 })
        }
        "_putenv" | "_wputenv" => {
            // "NAME=value"; an empty value removes the variable.
            let text = String::from_utf8_lossy(&path_arg(ctx, memory, arg(0), name == "_wputenv")).into_owned();
            let Some((key, value)) = text.split_once('=') else {
                return ok(u32::MAX as u64);
            };
            crate::win32::env::set(ctx, key, (!value.is_empty()).then_some(value));
            ok(0)
        }
        "_putenv_s" | "_wputenv_s" => {
            let wide = name == "_wputenv_s";
            let key = String::from_utf8_lossy(&path_arg(ctx, memory, arg(0), wide)).into_owned();
            let value = String::from_utf8_lossy(&path_arg(ctx, memory, arg(1), wide)).into_owned();
            crate::win32::env::set(ctx, &key, (!value.is_empty()).then_some(value.as_str()));
            ok(0)
        }
        // ── Time ──
        "_time64" => {
            let (secs, _) = now();
            if p(0) != 0 {
                let _ = memory.write_u64(p(0), secs as u64);
            }
            ok(secs as u64)
        }
        "clock" => {
            let started = state(ctx, |s| *s.started.get_or_insert_with(std::time::Instant::now));
            ok(started.elapsed().as_millis() as u64)
        }
        "_ftime64" => {
            let (secs, millis) = now();
            let mut bytes = secs.to_le_bytes().to_vec();
            bytes.extend_from_slice(&(millis as u16).to_le_bytes());
            bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
            let _ = memory.write_bytes(p(0), &bytes);
            ok(0)
        }
        "_gmtime64" | "_localtime64" => {
            let secs = memory.read_u64(p(0)).unwrap_or(0) as i64;
            let block = static_block(ctx, memory, "tm", 36);
            write_tm(memory, block, &if name == "_gmtime64" { broken_down(secs) } else { local_broken_down(secs) });
            ok(block as u64)
        }
        "_gmtime64_s" | "_localtime64_s" => {
            let secs = memory.read_u64(p(1)).unwrap_or(0) as i64;
            write_tm(memory, p(0), &if name == "_gmtime64_s" { broken_down(secs) } else { local_broken_down(secs) });
            ok(0)
        }
        // A local time, as localtime gives them.
        "_mktime64" => {
            let tm = read_tm(memory, p(0));
            let secs = crate::win32::clock::api::crt_utc(time_of(&tm), tm[8]);
            // (Out of range: -1, and the structure as it was.)
            if secs >= 0 {
                write_tm(memory, p(0), &local_broken_down(secs));
            }
            ok(secs as u64)
        }
        "_mkgmtime64" => {
            let tm = read_tm(memory, p(0));
            let secs = time_of(&tm);
            write_tm(memory, p(0), &broken_down(secs));
            ok(secs as u64)
        }
        "_difftime64" => {
            let v = (arg(0) as i64 - arg(1) as i64) as f64;
            memory.set_xmm0(v.to_bits());
            ok(0)
        }
        "asctime" => {
            let text = asctime_text(&read_tm(memory, p(0)));
            let block = static_block(ctx, memory, "asctime", 32);
            put_c(memory, block, text.as_bytes());
            ok(block as u64)
        }
        // (&time): the local time as asctime writes it, in the same
        // buffer. LibreOffice 26.8 calls it as it starts; stubbed, it got
        // a null pointer (#482).
        "_ctime64" => {
            let Some(secs) = memory.read_u64(p(0)).map(|t| t as i64).filter(|t| *t >= 0) else {
                return ok(0);
            };
            let text = asctime_text(&local_broken_down(secs));
            let block = static_block(ctx, memory, "asctime", 32);
            put_c(memory, block, text.as_bytes());
            ok(block as u64)
        }
        // A heap block's size; -1 for what is not one.
        "_msize" => ok(ctx.shared.borrow().heap.size_of(p(0)).map_or(u64::MAX >> (64 - 8 * size), u64::from)),
        "strftime" | "_Strftime" | "wcsftime" | "_Wcsftime" => {
            let wide = name.contains("cs");
            let fmt = units_at(memory, arg(2), wide);
            let tm = read_tm(memory, p(3));
            let text = output_for(&strftime(&fmt, &tm), wide);
            if (text.len() as u64) < arg(1) {
                write_units(memory, p(0), &text, wide, true);
                ok(text.len() as u64)
            } else {
                ok(0)
            }
        }
        "__timezone" | "__daylight" | "__dstbias" | "__tzname" => {
            set_zone_variables(ctx, memory);
            ok(static_block(ctx, memory, if name == "__tzname" { "tzname" } else { name }, 8) as u64)
        }
        // (&value): 0 when given somewhere to put it.
        "_get_timezone" | "_get_daylight" | "_get_dstbias" => {
            if p(0) == 0 {
                return ok(22); // EINVAL
            }
            set_zone_variables(ctx, memory);
            let key = format!("__{}", &name[5..]);
            let va = static_block(ctx, memory, &key, 8);
            let value = memory.read_u32(va).unwrap_or(0);
            let _ = memory.write_u32(p(0), value);
            ok(0)
        }
        // ── Threads and processes ──
        "_beginthreadex" => {
            // _beginthreadex(security, stack, start, argument, flags, &id)
            // A start above 4 GiB runs through a thunk (#280).
            let start = crate::win32::x64::code(ctx, memory, arg(2));
            // Its argument whole (#283).
            let handle = crate::win32::x64::with_whole(ctx, &[arg(3)], || {
                win32(ctx, memory, "KERNEL32.dll", "CreateThread", &[p(0), p(1), start, p(3), p(4), p(5)])
            });
            ok(handle as u64)
        }
        "_endthreadex" => {
            let outcome = crate::win32::dispatch_with_memory(
                ctx,
                memory,
                "KERNEL32.dll",
                &ImportName::ByName("ExitThread".into()),
                &[p(0)],
                0,
            );
            outcome.map(|o| ApiOutcome { arg_count: count, ..o })
        }
        "_getpid" => ok(1),
        "_getdrives" => ok(crt::drive_letters() as u64),
        // ── Files and descriptors ──
        "__acrt_iob_func" => ok(standard_stream(ctx, memory, p(0).min(2)) as u64),
        // (_sopen_dispatch is what an inlined _sopen_s calls: LibreOffice
        // 26.8's, #482.)
        "_open" | "_wopen" | "_sopen_s" | "_wsopen_s" | "_wsopen_dispatch" | "_sopen_dispatch" => {
            let (path, flags, out) = match name {
                "_open" | "_wopen" => (arg(0), p(1), 0),
                "_wsopen_dispatch" | "_sopen_dispatch" => (arg(0), p(1), p(4)),
                _ => (arg(1), p(2), p(0)),
            };
            let path = path_arg(ctx, memory, path, name.contains('w'));
            // _O_TEXT, _O_BINARY or a Unicode mode; else `_fmode`'s (#942).
            let mode = textmode::Mode::of_open_flags(flags).unwrap_or_else(|| default_mode(ctx, memory));
            let result = open_path(ctx, &path, flags, mode);
            match (result, out) {
                (Ok(fd), 0) => ok(fd as u64),
                (Ok(fd), out) => {
                    let _ = memory.write_u32(out, fd as u32);
                    ok(0)
                }
                (Err(error), 0) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
                (Err(error), out) => {
                    let _ = memory.write_u32(out, u32::MAX);
                    ok(set_dos_error(ctx, memory, error) as u64)
                }
            }
        }
        "_close" => {
            if close_fd(ctx, p(0) as i32) {
                ok(0)
            } else {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        }
        "_read" => {
            let (fd, length) = (p(0) as i32, p(2) as usize);
            // A text-mode read leaves what it read past its text in the
            // buffer, as Windows' does (it translates in place, #942).
            let read = match fd_mode(ctx, fd) {
                textmode::Mode::Text => fd_read_text(ctx, fd, length),
                _ => fd_read_raw(ctx, fd, length).map(|raw| (raw.clone(), raw)),
            };
            match read {
                Some((text, raw)) => {
                    let _ = memory.write_bytes(p(1), &raw[..raw.len().min(length)]);
                    let _ = memory.write_bytes(p(1), &text);
                    ok(text.len() as u64)
                }
                None => signed(-1),
            }
        }
        "_write" => {
            let bytes = memory.read_bytes(p(1), p(2) as usize).unwrap_or_default();
            match fd_write(ctx, p(0) as i32, &bytes) {
                Some(n) => ok(n as u64),
                None => signed(-1),
            }
        }
        "_lseek" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => match crt::seek_file(ctx, handle, p(1) as i32 as i64, p(2)) {
                Some(position) => {
                    fd_positioned(ctx, p(0) as i32);
                    ok(position)
                }
                None => signed(-1),
            },
            _ => signed(-1),
        },
        "_chsize" => ok(0),
        "_isatty" => ok(isatty(ctx, p(0) as i32)),
        "_dup" => match fd_of(ctx, p(0) as i32) {
            Some(fd) => {
                let copy = new_fd(ctx, fd);
                set_fd_mode(ctx, copy, fd_mode(ctx, p(0) as i32));
                ok(copy as u64)
            }
            None => signed(-1),
        },
        // The mode it was in (Unicode ones as _O_WTEXT but UTF-8's, which
        // is _O_U8TEXT); -1 and EINVAL for no mode, EBADF for no
        // descriptor (#942).
        "_setmode" => {
            let Some(mode) = textmode::Mode::of_flag(p(1)) else {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            };
            if fd_of(ctx, p(0) as i32).is_none() {
                set_errno(ctx, memory, EBADF);
                return signed(-1);
            }
            let before = fd_mode(ctx, p(0) as i32);
            set_fd_mode(ctx, p(0) as i32, mode);
            ok(u64::from(before.flag(false)))
        }
        "_get_osfhandle" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => ok(handle as u64),
            Some(Fd::Std(index)) => {
                let handle = win32(ctx, memory, "KERNEL32.dll", "GetStdHandle", &[(-10i32 - index as i32) as u32]);
                ok(crate::kernel::syscall::widen(handle))
            }
            None => signed(-1),
        },
        "_open_osfhandle" => {
            let fd = new_fd(ctx, Fd::File(p(0)));
            set_fd_mode(ctx, fd, textmode::Mode::of_open_flags(p(1)).unwrap_or_default());
            ok(fd as u64)
        }
        "_access" | "_waccess" => {
            let path = path_arg(ctx, memory, arg(0), name == "_waccess");
            if crt::host_path_in(ctx, &path).is_some_and(|host| host.exists()) {
                ok(0)
            } else {
                set_dos_error(ctx, memory, 2); // ERROR_FILE_NOT_FOUND
                signed(-1)
            }
        }
        "_mkdir" | "_wrmdir" | "remove" | "_wremove" => {
            let path = path_arg(ctx, memory, arg(0), name.starts_with("_w"));
            let op = if name == "_mkdir" { FileOp::CreateFolder } else { FileOp::Delete };
            // A read-only file is not removed (EACCES, #773).
            let result = crt::resolve(ctx, &path, op).and_then(|host| if op == FileOp::Delete && crate::win32::fileattr::read_only(&host) { Err(5) } else { Ok(host) }).map(|host| {
                let result = match name {
                    "_mkdir" => std::fs::create_dir(&host),
                    "_wrmdir" => std::fs::remove_dir(&host),
                    _ => std::fs::remove_file(&host),
                };
                if result.is_ok() && name != "_mkdir" {
                    crt::note_deleted(&host);
                }
                result
            });
            match result {
                Ok(Ok(())) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
                Ok(Err(error)) => {
                    set_dos_error(ctx, memory, win32_error_of(&error));
                    signed(-1)
                }
            }
        }
        "_wrename" => {
            let (from, to) = (path_arg(ctx, memory, arg(0), true), path_arg(ctx, memory, arg(1), true));
            match rename(ctx, &from, &to) {
                Ok(()) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        // (path, mode): without _S_IWRITE (0x80) the file is read-only
        // (#773).
        "_wchmod" => {
            let path = crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr(memory, p(0)));
            let attributes = crate::win32::crt::resolve_existing(ctx, &path, crate::win32::security::FileOp::Write)
                .and_then(|host| crate::win32::fileattr::of_path(&host).map(|a| (host, a)).ok_or(2));
            match attributes.and_then(|(host, a)| {
                let read_only = if p(1) & 0x80 == 0 { crate::win32::fileattr::READONLY } else { 0 };
                crate::win32::fileattr::set(&host, (a & !crate::win32::fileattr::READONLY) | read_only)
            }) {
                Ok(()) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        "_chdir" | "_wchdir" => {
            // (The program's own path, passed on as it takes it, #706.)
            let function = if name == "_chdir" { "SetCurrentDirectoryA" } else { "SetCurrentDirectoryW" };
            let done = crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &ImportName::ByName(function.into()), &[p(0)], 0).map_or(0, |o| o.value);
            if done != 0 {
                ok(0)
            } else {
                let error = ctx.shared.borrow().last_error;
                set_dos_error(ctx, memory, error);
                signed(-1)
            }
        }
        "_wgetcwd" | "_wgetdcwd" => {
            let (buffer, capacity) = if name == "_wgetcwd" { (p(0), p(1)) } else { (p(1), p(2)) };
            let scratch = alloc(ctx, 1024);
            let length = win32(ctx, memory, "KERNEL32.dll", "GetCurrentDirectoryW", &[512, scratch]);
            let text = read_units(memory, scratch as u64, length as usize, true);
            release(ctx, scratch);
            let target = if buffer == 0 { alloc(ctx, (text.len() as u64 + 1).max(capacity as u64) * 2) } else { buffer };
            if buffer != 0 && text.len() as u32 >= capacity {
                set_errno(ctx, memory, ERANGE);
                return ok(0);
            }
            put_w(memory, target, &text);
            ok(target as u64)
        }
        "_fullpath" | "_wfullpath" => {
            let wide = name == "_wfullpath";
            let relative = path_arg(ctx, memory, arg(1), wide);
            let absolute = crt::absolute(ctx, &relative);
            let text: Vec<u16> = if wide { crt::path_wide(&absolute) } else { crt::path_out(ctx, memory, &absolute).into_iter().map(u16::from).collect() };
            let target = if p(0) == 0 { alloc(ctx, (text.len() as u64 + 1) * 2) } else { p(0) };
            if p(0) != 0 && text.len() as u64 >= arg(2) {
                return ok(0);
            }
            write_units(memory, target, &text, wide, true);
            ok(target as u64)
        }
        "_splitpath_s" | "_wsplitpath_s" => {
            // (path, drive, size, dir, size, name, size, ext, size)
            let wide = name == "_wsplitpath_s";
            let path = units_at(memory, arg(0), wide);
            let drive_end = if path.get(1) == Some(&(b':' as u16)) { 2 } else { 0 };
            let dir_end = path.iter().rposition(|&u| u == b'\\' as u16 || u == b'/' as u16).map(|i| i + 1).unwrap_or(drive_end).max(drive_end);
            let ext_start = path[dir_end..].iter().rposition(|&u| u == b'.' as u16).map(|i| i + dir_end).unwrap_or(path.len());
            for (index, part) in [&path[..drive_end], &path[drive_end..dir_end], &path[dir_end..ext_start], &path[ext_start..]]
                .into_iter()
                .enumerate()
            {
                let (target, capacity) = (p(1 + index * 2), arg(2 + index * 2));
                if target != 0 {
                    secure_copy(memory, target, capacity, part, wide, false);
                }
            }
            ok(0)
        }
        "_makepath_s" => {
            // (path, size, drive, dir, name, ext)
            let mut text = Vec::new();
            for index in 2..6 {
                let part = units_at(memory, arg(index), false);
                if part.is_empty() {
                    continue;
                }
                if index == 5 && part[0] != b'.' as u16 {
                    text.push(b'.' as u16);
                }
                text.extend_from_slice(&part);
                if index == 3 && !matches!(part.last(), Some(&0x5C) | Some(&0x2F)) {
                    text.push(b'\\' as u16);
                }
            }
            ok(secure_copy(memory, p(0), arg(1), &text, false, false) as u64)
        }
        "_mktemp_s" | "_wmktemp_s" => {
            let wide = name == "_wmktemp_s";
            let mut text = units_at(memory, arg(0), wide);
            let stamp = format!("{:06}", now().1 * 1000 + (state(ctx, |s| { s.seed = s.seed.wrapping_add(1); s.seed }) % 1000));
            let length = text.len();
            if length >= 6 {
                for (k, c) in stamp.bytes().rev().take(6).enumerate() {
                    if text[length - 1 - k] == b'X' as u16 {
                        text[length - 1 - k] = c as u16;
                    }
                }
            }
            write_units(memory, p(0), &text, wide, true);
            ok(0)
        }
        // ── Streams ──
        "fopen" | "_wfopen" | "_fsopen" | "_wfsopen" | "freopen" | "_wfreopen" => {
            let wide = name.starts_with("_w");
            let path = path_arg(ctx, memory, arg(0), wide);
            let mode = path_arg(ctx, memory, arg(1), wide);
            // "b", "t" or `_fmode`'s; a "ccs=" part: a Unicode mode
            // (#942).
            let (Some(flags), Some(asked)) = (mode_flags(&mode), textmode::open_mode(&mode)) else {
                set_errno(ctx, memory, EINVAL);
                return ok(0);
            };
            if name.ends_with("freopen") {
                forget_log_stream(ctx);
                if let Some(old) = stream(ctx, arg(2)) {
                    flush_stream(ctx, arg(2));
                    close_fd(ctx, old.fd);
                }
            }
            let translation = asked.mode.unwrap_or_else(|| default_mode(ctx, memory));
            match open_path(ctx, &path, flags, translation) {
                Ok(fd) => {
                    if let Some(ccs) = asked.ccs {
                        unicode_start(ctx, fd, flags, ccs);
                    }
                    let file = if name.ends_with("freopen") {
                        update_stream(ctx, arg(2), |s| *s = Stream { fd, ..Stream::default() });
                        arg(2)
                    } else {
                        u64::from(new_stream(ctx, memory, fd))
                    };
                    stream_opened(ctx, file, &mode);
                    ok(file)
                }
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    ok(0)
                }
            }
        }
        "_fdopen" => {
            let fd = p(0) as i32;
            let mode = cstr(memory, arg(1));
            if let Some(mode) = textmode::open_mode(&mode).and_then(|asked| asked.mode) {
                set_fd_mode(ctx, fd, mode);
            }
            let file = u64::from(new_stream(ctx, memory, fd));
            stream_opened(ctx, file, &mode);
            ok(file)
        }
        "fclose" => {
            // (What waits is written first, #999.)
            let written = state(ctx, |s| s.streams.contains_key(&p(0))) && flush_stream(ctx, arg(0));
            match state(ctx, |s| {
                s.buffers.remove(&p(0));
                s.streams.remove(&p(0))
            }) {
                Some(stream) => {
                    forget_log_stream(ctx);
                    if stream.fd > 2 {
                        close_fd(ctx, stream.fd);
                    }
                    release(ctx, p(0));
                    if written {
                        ok(0)
                    } else {
                        signed(-1)
                    }
                }
                None => signed(-1),
            }
        }
        "fflush" => {
            if arg(0) == 0 {
                flush_streams(ctx);
                return ok(0);
            }
            if flush_stream(ctx, arg(0)) {
                ok(0)
            } else {
                signed(-1)
            }
        }
        // setvbuf(stream, buffer, mode, size): OTW keeps the buffer itself
        // whatever the program gives (#999).
        "setvbuf" | "setbuf" => {
            let asked = if name == "setbuf" {
                Some(if arg(1) == 0 { (true, 0) } else { (false, 512) })
            } else {
                streambuf::setvbuf_mode(p(2), arg(3))
            };
            let Some((unbuffered, size)) = asked else {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            };
            // (Windows writes what waits first.)
            flush_stream(ctx, arg(0));
            with_buffer(ctx, arg(0), |b| {
                b.unbuffered = unbuffered;
                b.size = (!unbuffered).then_some(size);
            });
            ok(0)
        }
        "fwrite" => {
            let length = arg(1).saturating_mul(arg(2)) as usize;
            if length == 0 {
                return ok(0);
            }
            let bytes = memory.read_bytes(p(0), length).unwrap_or_default();
            match stream_write(ctx, arg(3), &bytes) {
                Some(_) => ok(arg(2)),
                None => ok(0),
            }
        }
        "fread" => {
            let (unit, items) = (arg(1), arg(2));
            if unit == 0 || items == 0 {
                return ok(0);
            }
            let bytes = stream_read(ctx, arg(3), (unit * items) as usize);
            let _ = memory.write_bytes(p(0), &bytes);
            ok(bytes.len() as u64 / unit)
        }
        "fgetwc" => {
            // A stream in another mode than text: its units (#942).
            let mode = stream_mode(ctx, arg(0));
            if mode != textmode::Mode::Text {
                return ok(wide_unit(ctx, arg(0), mode).map_or(0xFFFF, u64::from));
            }
            // A character of a narrow stream in the C locale (#785): a
            // UTF-8 one's bytes all read; what is no character is WEOF
            // and EILSEQ.
            let ctype = crt_ctype(ctx);
            let mut bytes = stream_read(ctx, arg(0), 1);
            let Some(&first) = bytes.first() else { return ok(0xFFFF) };
            let more = match (ctype, first) {
                (locale::Ctype::Utf8, 0xC2..=0xDF) => 1,
                (locale::Ctype::Utf8, 0xE0..=0xEF) => 2,
                (locale::Ctype::Utf8, 0xF0..=0xF4) => 3,
                _ => 0,
            };
            if more > 0 {
                bytes.extend(stream_read(ctx, arg(0), more));
            }
            // In a double-byte locale a lead byte and the byte after it,
            // whatever it is: two that are no character are the code
            // page's default one (".932": "92 0a" is U+30FB, ".936":
            // `?`), a lead byte at the end WEOF with errno alone
            // (testdata/crtlocale-dbcs-*.txt, #963).
            if let locale::Ctype::CodePage(cp) = ctype {
                if let Some(table) = crate::win32::unicode::dbcs(cp).filter(|table| table.is_lead(first)) {
                    bytes.extend(stream_read(ctx, arg(0), 1));
                    if bytes.len() < 2 {
                        return ok(0xFFFF);
                    }
                    return ok(u64::from(table.next(&bytes).unit));
                }
            }
            match ctype.character(&bytes) {
                // (A character past U+FFFF: its first half.)
                Some((c, _)) => ok(u64::from(c.encode_utf16(&mut [0; 2])[0])),
                None => {
                    set_errno(ctx, memory, EILSEQ);
                    ok(0xFFFF)
                }
            }
        }
        "fgetc" => {
            let bytes = stream_read(ctx, arg(0), 1);
            match bytes.first() {
                Some(&b) => ok(b as u64),
                None => ok(u32::MAX as u64),
            }
        }
        "fgets" => {
            // fgets(buffer, size, stream)
            let mut line = Vec::new();
            while (line.len() as u64) + 1 < arg(1) {
                let byte = stream_read(ctx, arg(2), 1);
                let Some(&b) = byte.first() else { break };
                line.push(b);
                if b == b'\n' {
                    break;
                }
            }
            if line.is_empty() {
                return ok(0);
            }
            put_c(memory, p(0), &line);
            ok(arg(0))
        }
        "ungetc" | "ungetwc" => {
            let c = p(0);
            if c == u32::MAX || (name == "ungetwc" && c == 0xFFFF) {
                return ok(c as u64);
            }
            update_stream(ctx, arg(1), |s| {
                s.pushed.push(c as u8);
                s.eof = false;
            });
            ok(c as u64)
        }
        "fputc" | "fputwc" => {
            // A wide character in the C locale; one it cannot convert:
            // WEOF and EILSEQ (#782). To a stream in another mode than
            // text, its UTF-16 unit; a narrow one to a Unicode stream
            // fails (#942).
            let mode = stream_mode(ctx, arg(1));
            if name == "fputc" && mode.unicode() {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            }
            let bytes = if name == "fputwc" && mode != textmode::Mode::Text {
                (p(0) as u16).to_le_bytes().to_vec()
            } else if name == "fputwc" {
                match crt_ctype(ctx).narrow(&[p(0) as u16]) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        set_errno(ctx, memory, EILSEQ);
                        return ok(0xFFFF);
                    }
                }
            } else {
                vec![p(0) as u8]
            };
            match stream_write(ctx, arg(1), &bytes) {
                Some(_) => {
                    // The next ones to this stream may go without the lock.
                    if name == "fputc" && writes_to_log(ctx, arg(1)) {
                        ctx.shared.borrow().heap.set_log_stream(arg(1) as u32);
                    }
                    ok(p(0) as u64)
                }
                None => ok(if name == "fputwc" { 0xFFFF } else { u32::MAX as u64 }),
            }
        }
        "fputs" => {
            if stream_mode(ctx, arg(1)).unicode() {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            }
            let text = cstr(memory, arg(0));
            match stream_write(ctx, arg(1), &text) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "puts" => {
            let mut text = cstr(memory, arg(0));
            text.push(b'\n');
            fd_write(ctx, 1, &text);
            ok(0)
        }
        "putchar" => {
            fd_write(ctx, 1, &[p(0) as u8]);
            ok(p(0) as u64)
        }
        "perror" => {
            let prefix = cstr(memory, arg(0));
            let errno = errno_block(ctx, memory);
            let code = memory.read_u32(errno).unwrap_or(0);
            eprintln!("{}: {}", String::from_utf8_lossy(&prefix), error_text(code));
            ok(0)
        }
        "fseek" | "_fseeki64" => {
            let offset = if name == "fseek" { p(1) as i32 as i64 } else { arg(1) as i64 };
            match stream_seek(ctx, arg(0), offset, p(2)) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "ftell" | "_ftelli64" => match stream_tell(ctx, arg(0)) {
            Some(position) => ok(position),
            None => signed(-1),
        },
        "fgetpos" => match stream_tell(ctx, arg(0)) {
            Some(position) => {
                let _ = memory.write_u64(p(1), position);
                ok(0)
            }
            None => signed(-1),
        },
        "fsetpos" => {
            let position = memory.read_u64(p(1)).unwrap_or(0);
            match stream_seek(ctx, arg(0), position as i64, 0) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "rewind" => {
            stream_seek(ctx, arg(0), 0, 0);
            update_stream(ctx, arg(0), |s| s.error = false);
            ok(0)
        }
        "feof" => ok(u64::from(stream(ctx, arg(0)).is_some_and(|s| s.eof))),
        "ferror" => ok(u64::from(stream(ctx, arg(0)).is_some_and(|s| s.error))),
        "clearerr" => {
            update_stream(ctx, arg(0), |s| {
                s.eof = false;
                s.error = false;
            });
            ok(0)
        }
        "_fileno" => match stream(ctx, arg(0)) {
            Some(s) => ok(s.fd as u64),
            None => signed(-1),
        },
        "_get_stream_buffer_pointers" => {
            // Pointers to the stream's (always empty) buffer fields.
            let file = p(0);
            for (index, offset) in [(1usize, size), (2, 0), (3, 2 * size)] {
                if p(index) != 0 {
                    let _ = memory.write_ptr(p(index), (file + offset) as u64);
                }
            }
            ok(0)
        }
        // ── Formatted output and input ──
        "__stdio_common_vsprintf" | "__stdio_common_vswprintf" | "__stdio_common_vsprintf_s"
        | "__stdio_common_vswprintf_s" | "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" => {
            let wide = name.contains("vsw") || name.contains("vsnw");
            let options = arg(0);
            let (buffer, capacity) = (p(1), arg(2));
            let snprintf_s = name.contains("vsn");
            let (max_count, fmt_at, va_at) = if snprintf_s { (arg(3), 4, 6) } else { (TRUNCATE, 3, 5) };
            let fmt = read_format(memory, arg(fmt_at), wide);
            // (A wide character the locale cannot convert: -1, and the
            // buffer with what came before it, #782.)
            // (In the locale given, the current one for NULL: #796.)
            let ctype = ctype_of(ctx, arg(fmt_at + 1));
            let mut lost = false;
            let (text, failed) = match format_noting(memory, &fmt, p(va_at), wide, options & 4 != 0, ctype, &mut lost) {
                Ok(text) => (output_for(&text, wide), false),
                Err(before) => (output_for(&before, wide), true),
            };
            if lost {
                set_errno(ctx, memory, EILSEQ);
            }
            if failed {
                set_errno(ctx, memory, EILSEQ);
                if buffer != 0 && capacity > 0 {
                    let kept = text.len().min(capacity as usize - 1);
                    write_units(memory, buffer, &text[..kept], wide, true);
                }
                return signed(-1);
            }
            let n = text.len() as u64;
            if trace_printf() {
                eprintln!("[printf] {name} cap {capacity} fmt {:?} -> {:?}", String::from_utf16_lossy(&fmt), String::from_utf16_lossy(&text));
            }
            if buffer == 0 {
                return ok(n);
            }
            if name.ends_with("printf_s") && !snprintf_s {
                if n >= capacity {
                    if capacity > 0 {
                        write_units(memory, buffer, &[], wide, true);
                    }
                    return signed(-1);
                }
                write_units(memory, buffer, &text, wide, true);
                return ok(n);
            }
            if snprintf_s {
                let limit = if truncating(max_count) { capacity.saturating_sub(1) } else { max_count.min(capacity.saturating_sub(1)) };
                if n <= limit {
                    write_units(memory, buffer, &text, wide, true);
                    return ok(n);
                }
                if truncating(max_count) || max_count < capacity {
                    write_units(memory, buffer, &text[..limit as usize], wide, true);
                    return signed(-1);
                }
                write_units(memory, buffer, &[], wide, true);
                return signed(-1);
            }
            if n < capacity {
                write_units(memory, buffer, &text, wide, true);
                return ok(n);
            }
            if options & 2 != 0 {
                // C99 snprintf: truncate, terminate, report the full length.
                if capacity > 0 {
                    write_units(memory, buffer, &text[..capacity as usize - 1], wide, true);
                }
                return ok(n);
            }
            write_units(memory, buffer, &text[..capacity as usize], wide, false);
            if n == capacity { ok(n) } else { signed(-1) }
        }
        "__stdio_common_vfprintf" | "__stdio_common_vfwprintf" | "__stdio_common_vfprintf_s"
        | "__stdio_common_vfwprintf_s" => {
            let wide = name.contains("vfw");
            let fmt = read_format(memory, arg(2), wide);
            // Narrow output's units are its bytes already: what came
            // before a wide character the locale cannot say, then -1
            // (#782; in the locale given, the current one for NULL:
            // #796).
            //
            // Wide output (#915, testdata/crtlocale-*.txt's stream
            // lines) goes to a stream opened with "b" as its UTF-16
            // units. To any other, character by character as bytes, and
            // the count is still the units':
            // - the UCRT's: in the locale given, as WideCharToMultiByte
            //   gives them, best fits and '?' ("C": '?' past U+00FF);
            //   errno is left alone;
            // - MSVCRT's (`MSVCRT_STREAM`): in setlocale's locale
            //   whatever the one given is (which the narrow text in it,
            //   `%hs`, was read in), a character with no byte or best
            //   fit left out, and errno EILSEQ.
            let msvcrt = arg(0) & MSVCRT_STREAM != 0;
            let ctype = ctype_of(ctx, arg(3));
            let mut lost = false;
            let (text, failed) = match format_noting(memory, &fmt, p(4), wide, arg(0) & 4 != 0, ctype, &mut lost) {
                Ok(text) => (text, false),
                Err(before) => (before, true),
            };
            let mode = stream_mode(ctx, arg(1));
            if !wide && mode.unicode() {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            }
            let bytes = if !wide {
                unicode::wide_to_ansi(&text)
            } else if mode != textmode::Mode::Text {
                text.iter().flat_map(|unit| unit.to_le_bytes()).collect()
            } else if msvcrt {
                let (bytes, left_out) = crt_ctype(ctx).stream_bytes(&text, None);
                lost |= left_out;
                bytes
            } else {
                ctype.stream_bytes(&text, Some(b'?')).0
            };
            if lost {
                set_errno(ctx, memory, EILSEQ);
            }
            if failed {
                let _ = stream_write(ctx, arg(1), &bytes);
                set_errno(ctx, memory, EILSEQ);
                return signed(-1);
            }
            if trace_printf() {
                eprintln!("[printf] {name} fmt {:?} -> {:?}", String::from_utf16_lossy(&fmt), String::from_utf16_lossy(&text));
            }
            match stream_write(ctx, arg(1), &bytes) {
                Some(_) => ok(text.len() as u64),
                None => signed(-1),
            }
        }
        "__stdio_common_vsscanf" | "__stdio_common_vswscanf" => {
            let wide = name.contains("vsw");
            let mut input = units_at(memory, arg(1), wide);
            if !truncating(arg(2)) && (arg(2) as usize) < input.len() {
                input.truncate(arg(2) as usize);
            }
            let fmt = read_format(memory, arg(3), wide);
            let (assigned, _) = scan(memory, &input, &fmt, p(5), wide);
            signed(assigned as i64)
        }
        "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => {
            // Scan what is left of the stream, then give back the rest.
            let wide = name.contains("vfw");
            let Some(stream_state) = stream(ctx, arg(1)) else { return signed(-1) };
            let rest = stream_read(ctx, arg(1), 1 << 20);
            let input: Vec<u16> = rest.iter().map(|&b| b as u16).collect();
            let fmt = read_format(memory, arg(2), wide);
            let (assigned, used) = scan(memory, &input, &fmt, p(4), wide);
            let unused = (rest.len() - used.min(rest.len())) as i64;
            if let Some(Fd::File(handle)) = fd_of(ctx, stream_state.fd) {
                crt::seek_file(ctx, handle, -unused, 1);
            }
            update_stream(ctx, arg(1), |s| s.eof = unused == 0);
            signed(assigned as i64)
        }
        // ── C++ support the runtime exports ──
        "__std_exception_copy" => {
            // (from, to): { const char* what; bool owned }
            let what = memory.read_ptr(p(0)).unwrap_or(0);
            let owned = memory.read_bytes(p(0) + size, 1).and_then(|b| b.first().copied()).unwrap_or(0);
            if owned != 0 && what != 0 {
                let text = cstr(memory, what);
                let copy = alloc(ctx, text.len() as u64 + 1);
                put_c(memory, copy, &text);
                let _ = memory.write_ptr(p(1), copy as u64);
                let _ = memory.write_bytes(p(1) + size, &[1]);
            } else {
                let _ = memory.write_ptr(p(1), what);
                let _ = memory.write_bytes(p(1) + size, &[0]);
            }
            ok(0)
        }
        "__std_exception_destroy" => {
            let owned = memory.read_bytes(p(0) + size, 1).and_then(|b| b.first().copied()).unwrap_or(0);
            if owned != 0 {
                release(ctx, memory.read_ptr(p(0)).unwrap_or(0) as u32);
            }
            let _ = memory.write_ptr(p(0), 0);
            let _ = memory.write_bytes(p(0) + size, &[0]);
            ok(0)
        }
        _ => io::call(ctx, memory, name, a)
            .or_else(|| stat::call(ctx, memory, name, a))
            .or_else(|| runtime::call(ctx, memory, name, a)).or_else(|| process::call(ctx, memory, name, a)),
    }
}

/// iscntrl, isgraph and ispunct in the "C" locale.
pub fn ascii_class(name: &str, c: u32) -> bool {
    let Ok(b) = u8::try_from(c) else { return false };
    match name {
        "iscntrl" => b < 0x20 || b == 0x7F,
        "isgraph" => (0x21..0x7F).contains(&b),
        _ => b.is_ascii_punctuation(),
    }
}

/// What getenv_s and _wgetenv_s answer for a variable's `value` and a
/// buffer of `size` characters: the size needed (with the zero; 0 when the
/// variable is not set) and what goes into the buffer (empty: too small,
/// nothing written but an empty string).
pub fn getenv_s_result(value: Option<&str>, size: usize, wide: bool) -> (usize, Vec<u8>) {
    let unit = if wide { 2 } else { 1 };
    let Some(value) = value else {
        return (0, vec![0; unit.min(size * unit)]);
    };
    // (Narrow: in the code page with best fits, #783.)
    let mut bytes: Vec<u8> = if wide { value.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { unicode::string_to_cp(value) };
    let required = bytes.len() / unit + 1;
    if required > size {
        return (required, Vec::new());
    }
    bytes.extend(std::iter::repeat_n(0, unit));
    (required, bytes)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::read_cstr;

    #[test]
    fn a_program_s_stderr_reaches_the_log_a_whole_line_at_a_time() {
        // #366: VLC's log came a character a call, and a line of the
        // runner's own, written by another thread between two of them,
        // cut "Decoder wait done" in two. Each completed line is now one
        // write, so a diagnostic falls between lines.
        let gather = StderrLines::new();
        let log = std::cell::RefCell::new(Vec::<u8>::new());
        let sink = |bytes: &[u8]| {
            log.borrow_mut().extend_from_slice(bytes);
            Some(())
        };
        let text = b"main input debug: Decoder wait done in 2646 ms\n";
        for (i, c) in text.iter().enumerate() {
            gather.write(&[*c], sink).unwrap();
            if i == 23 {
                // The runner's diagnostic, a whole line under stderr's lock.
                log.borrow_mut().extend_from_slice(b"[gl frames] draws are whole rectangles in integers\n");
            }
        }
        let log = String::from_utf8(log.into_inner()).unwrap();
        assert_eq!(log, "[gl frames] draws are whole rectangles in integers\nmain input debug: Decoder wait done in 2646 ms\n");
    }

    #[test]
    fn several_lines_in_one_write_go_out_together_and_the_rest_waits_for_its_end() {
        let gather = StderrLines::new();
        let mut writes = Vec::new();
        gather.write(b"one\r\ntwo\nthr", |b| { writes.push(b.to_vec()); Some(()) }).unwrap();
        assert_eq!(writes, [b"one\ntwo\n".to_vec()]);
        gather.write(b"ee", |_| panic!("no line ended")).unwrap();
        // The program ends: its last words without a line break.
        gather.flush(|b| { writes.push(b.to_vec()); Some(()) }).unwrap();
        assert_eq!(writes[1], b"three\n");
        gather.flush(|_| panic!("nothing is left")).unwrap();
    }

    #[test]
    fn standard_output_goes_to_the_pipe_a_parent_gave() {
        // A console program started with its output on a pipe: printf
        // (the C library's standard output) writes there; standard input
        // reads the other pipe until its writer is gone.
        use crate::win32::kobj::{self, Object};
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let (output, input, reader, writer) = kobj::with(|k| {
            let out = k.new_pipe("");
            let inp = k.new_pipe("");
            for pipe in [out, inp] {
                k.pipes.get_mut(&pipe).unwrap().connected = true;
            }
            (k.create(pid, Object::PipeEnd { pipe: out, side: 1 }), k.create(pid, Object::PipeEnd { pipe: inp, side: 0 }), k.create(pid, Object::PipeEnd { pipe: out, side: 0 }), k.create(pid, Object::PipeEnd { pipe: inp, side: 1 }))
        });
        ctx.shared.borrow_mut().std_handles = [input, output, output];
        assert_eq!(fd_write(&ctx, 1, b"printed"), Some(7));
        assert_eq!(crate::win32::ipc::pipe_read(&ctx, reader, 64), Some(Ok(b"printed".to_vec())));
        assert_eq!(crate::win32::ipc::pipe_write(&ctx, writer, b"typed"), Some(Ok(5)));
        kobj::with(|k| k.close(pid, writer));
        assert_eq!(fd_read(&ctx, 0, 64), Some(b"typed".to_vec()));
        assert_eq!(fd_read(&ctx, 0, 64), Some(Vec::new()), "the end of the input");
    }

    #[test]
    fn character_classes_of_the_c_locale() {
        assert!(ascii_class("iscntrl", 0x1F) && ascii_class("iscntrl", 0x7F) && !ascii_class("iscntrl", b' ' as u32));
        assert!(ascii_class("isgraph", b'!' as u32) && !ascii_class("isgraph", b' ' as u32));
        assert!(ascii_class("ispunct", b';' as u32) && !ascii_class("ispunct", b'a' as u32) && !ascii_class("ispunct", 0x1_0000));
    }

    #[test]
    fn getenv_s_gives_the_value_and_the_size_it_needs() {
        // Qt reads its settings (QT_QPA_PLATFORM, ...) with _wgetenv_s.
        assert_eq!(getenv_s_result(None, 8, true), (0, vec![0, 0]));
        assert_eq!(getenv_s_result(Some("ab"), 8, true), (3, vec![b'a', 0, b'b', 0, 0, 0]));
        assert_eq!(getenv_s_result(Some("ab"), 3, false), (3, b"ab\0".to_vec()));
        assert_eq!(getenv_s_result(Some("abc"), 3, false), (4, vec![]), "too small: nothing written");
        assert_eq!(getenv_s_result(None, 0, false), (0, vec![]));
    }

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
            8
        }
    }

    /// Memory anywhere, made as it is written.
    #[derive(Default)]
    pub(super) struct Sparse(std::collections::BTreeMap<u32, u8>);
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

    #[test]
    fn msize_and_ctime64_as_libreoffice_calls_them() {
        // #482: LibreOffice 26.8 calls both as it starts.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let block = ctx.shared.borrow_mut().heap.alloc(100).unwrap();
        let size = call(&ctx, &mut m, "_msize", &[block as u64]).unwrap().wide.unwrap();
        assert_eq!(size, 100, "the size asked for, as HeapSize gives (#656)");
        assert_eq!(call(&ctx, &mut m, "_msize", &[0x1234]).unwrap().wide, Some(u64::MAX), "not a block");
        assert_eq!(asctime_text(&broken_down(0)), "Thu Jan  1 00:00:00 1970\n");
        assert_eq!(asctime_text(&broken_down(1_781_000_000)), "Tue Jun  9 10:13:20 2026\n");
        m.write_bytes(0x100, &(-1i64).to_le_bytes()).unwrap();
        assert_eq!(call(&ctx, &mut m, "_ctime64", &[0x100]).unwrap().wide, Some(0), "before 1970");
        m.write_bytes(0x100, &86_400i64.to_le_bytes()).unwrap();
        let text = call(&ctx, &mut m, "_ctime64", &[0x100]).unwrap().wide.unwrap() as u32;
        assert_ne!(text, 0);
        let bytes = m.read_bytes(text, 26).unwrap();
        assert_eq!(bytes[25], 0);
        assert!(bytes.starts_with(b"Fri Jan  2 ") || bytes.starts_with(b"Thu Jan  1 ") || bytes.starts_with(b"Sat Jan  3 "), "{:?}", String::from_utf8_lossy(&bytes));
        assert!(bytes[..25].ends_with(b" 1970\n"));
    }

    #[test]
    fn mingw_start_up_variables() {
        // MinGW's start-up writes *__p__fmode(): a real variable, kept.
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let fmode = call(&ctx, &mut memory, "__p__fmode", &[]).unwrap().wide.unwrap();
        assert_ne!(fmode, 0);
        assert_eq!(call(&ctx, &mut memory, "__p__fmode", &[]).unwrap().wide, Some(fmode));
        assert!(arg_count("_fpreset").is_some());
        assert!(call(&ctx, &mut memory, "_fpreset", &[]).is_some());
    }

    #[test]
    fn swab_swaps_each_pair_of_bytes() {
        // VLC's ES demuxer (libes_plugin) imports it from msvcrt (#158).
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x100, b"abcdefg").unwrap();
        assert_eq!(arg_count("_swab"), Some(3));
        call(&ctx, &mut m, "_swab", &[0x100, 0x200, 7]).unwrap();
        assert_eq!(m.read_bytes(0x200, 7).unwrap(), b"badcfe\0", "an odd last byte is left out");
        assert!(call(&ctx, &mut m, "_swab", &[0x100, 0x300, (-4i32) as u32 as u64]).is_some(), "a negative count swaps nothing");
        assert_eq!(m.read_bytes(0x300, 2).unwrap(), [0, 0]);
    }

    #[test]
    fn the_secure_string_functions_the_dotnet_runtime_uses() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let wide = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let read_wide = |m: &mut Sparse, va: u32| String::from_utf16_lossy(&crate::win32::unicode::read_wstr(m, va));
        // strtok_s: tokens in turn, the place kept in the context.
        m.write_bytes(0x100, b"a,,bc;d\0").unwrap();
        m.write_bytes(0x200, b",;\0").unwrap();
        let mut tokens = Vec::new();
        let mut text = 0x100u64;
        while let Some(token) = call(&ctx, &mut m, "strtok_s", &[text, 0x200, 0x300]).and_then(|o| o.wide).filter(|&t| t != 0) {
            tokens.push(String::from_utf8_lossy(&crate::win32::read_cstr(&mut m, token as u32)).into_owned());
            text = 0;
        }
        assert_eq!(tokens, ["a", "bc", "d"]);
        // wcsncat_s: appended up to the count, or ERANGE when it would not fit.
        m.write_bytes(0x400, &wide("ab")).unwrap();
        m.write_bytes(0x500, &wide("cdef")).unwrap();
        assert_eq!(call(&ctx, &mut m, "wcsncat_s", &[0x400, 8, 0x500, 2]).unwrap().wide, Some(0));
        assert_eq!(read_wide(&mut m, 0x400), "abcd");
        assert_eq!(call(&ctx, &mut m, "wcsncat_s", &[0x400, 6, 0x500, 4]).unwrap().wide, Some(ERANGE as u64));
        // _itow_s and _ultow_s: a sign only in base 10.
        assert_eq!(call(&ctx, &mut m, "_itow_s", &[(-42i32) as u32 as u64, 0x600, 16, 10]).unwrap().wide, Some(0));
        assert_eq!(read_wide(&mut m, 0x600), "-42");
        call(&ctx, &mut m, "_itow_s", &[(-1i32) as u32 as u64, 0x600, 16, 16]);
        assert_eq!(read_wide(&mut m, 0x600), "ffffffff");
        call(&ctx, &mut m, "_ultow_s", &[0xFFFF_FFFF, 0x600, 16, 10]);
        assert_eq!(read_wide(&mut m, 0x600), "4294967295");
        // Wide character classes and _wcserror_s.
        assert_eq!(call(&ctx, &mut m, "iswupper", &[b'Q' as u64]).unwrap().wide, Some(1));
        assert_eq!(call(&ctx, &mut m, "iswupper", &[b'q' as u64]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "iswascii", &[0xE9]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "_wcserror_s", &[0x700, 64, 2]).unwrap().wide, Some(0));
        assert!(!read_wide(&mut m, 0x700).is_empty());
        assert!(arg_count("_invoke_watson").is_some() && arg_count("_copysign").is_some() && arg_count("_isnanf").is_some());
    }

    /// Run a native leaf on this CPU (x64 calling convention).
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_call(name: &str, a: u64, b: u64, c: u64) -> u64 {
        let code = native_x64(name).unwrap();
        // SAFETY: a fresh page, written then made executable, called with
        // the x64 Windows convention the code is written for.
        unsafe {
            let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
            assert_ne!(page, libc::MAP_FAILED);
            core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
            let function: extern "win64" fn(u64, u64, u64) -> u64 = core::mem::transmute(page);
            let result = function(a, b, c);
            libc::munmap(page, 4096);
            result
        }
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_memory_functions() {
        let mut buffer: Vec<u8> = (0..64).collect();
        let base = buffer.as_mut_ptr() as u64;
        // memcpy, no overlap.
        assert_eq!(native_call("memcpy", base + 32, base, 8), base + 32);
        assert_eq!(&buffer[32..40], &[0, 1, 2, 3, 4, 5, 6, 7]);
        // memmove forwards over itself (destination before the source).
        let mut buffer: Vec<u8> = (0..64).collect();
        let base = buffer.as_mut_ptr() as u64;
        native_call("memmove", base, base + 4, 8);
        assert_eq!(&buffer[0..8], &[4, 5, 6, 7, 8, 9, 10, 11]);
        // memmove backwards (destination inside the source).
        let mut buffer: Vec<u8> = (0..64).collect();
        let base = buffer.as_mut_ptr() as u64;
        native_call("memmove", base + 4, base, 8);
        assert_eq!(&buffer[4..12], &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(&buffer[0..4], &[0, 1, 2, 3]);
        // memset.
        let mut buffer = vec![0u8; 16];
        let base = buffer.as_mut_ptr() as u64;
        assert_eq!(native_call("memset", base + 2, 0x1AB, 5), base + 2);
        assert_eq!(&buffer[0..8], &[0, 0, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0]);
        // memcmp: the sign of the first difference, 0 for equal or none.
        let a = b"abcdef".to_vec();
        let b = b"abcxef".to_vec();
        let (pa, pb) = (a.as_ptr() as u64, b.as_ptr() as u64);
        assert_eq!(native_call("memcmp", pa, pb, 6) as i32, i32::from(b'd') - i32::from(b'x'));
        assert_eq!(native_call("memcmp", pb, pa, 6) as i32, i32::from(b'x') - i32::from(b'd'));
        assert_eq!(native_call("memcmp", pa, pb, 3) as i32, 0);
        assert_eq!(native_call("memcmp", pa, pb, 0) as i32, 0);
        // Zero bytes: nothing moves.
        assert_eq!(native_call("memcpy", base, base + 8, 0), base);
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_stricmp_folds_ascii_letters_only() {
        // _stricmp runs in the program as machine code, not as a system
        // call that takes the process's lock (VLC: 3,500 calls in 5 s,
        // #220). It compares as strcmp with A-Z read as a-z.
        let cmp = |name: &str, a: &[u8], b: &[u8]| {
            let (a, b) = ([a, b"\0"].concat(), [b, b"\0"].concat());
            (native_call(name, a.as_ptr() as u64, b.as_ptr() as u64, 0) as i32).signum()
        };
        for name in ["_stricmp", "_strcmpi"] {
            assert_eq!(cmp(name, b"Hello", b"hELLO"), 0, "{name}");
            assert_eq!(cmp(name, b"", b""), 0);
            assert_eq!(cmp(name, b"abc", b"ABD"), -1);
            assert_eq!(cmp(name, b"ABD", b"abc"), 1);
            assert_eq!(cmp(name, b"ab", b"ABC"), -1, "a prefix first");
            assert_eq!(cmp(name, b"ABC", b"ab"), 1);
            // '_' (0x5F) sorts after letters, as lower case ones are
            // compared: "a_" > "aZ".
            assert_eq!(cmp(name, b"a_", b"aZ"), -1, "Z is z (0x7A), above _");
            assert_eq!(cmp(name, b"@", b"`"), -1, "the characters next to A-Z are not folded");
            assert_eq!(cmp(name, b"[", b"{"), -1);
            assert_eq!(cmp(name, b"\xC9", b"\xE9"), -1, "only ASCII folds (the C locale)");
        }
        // The difference of the folded bytes, as the C library gives it.
        let (a, b) = (b"vlc\0", b"VLD\0");
        assert_eq!(native_call("_stricmp", a.as_ptr() as u64, b.as_ptr() as u64, 0) as i32, -1);
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_strchr_finds_the_byte_or_the_terminator() {
        // strchr runs in the program as machine code (VLC: ~7,500 calls in
        // 5 s, each a system call with the process's lock, #256).
        let text = b"a:b/c:\xE9d\0after".to_vec();
        let at = text.as_ptr() as u64;
        let find = |c: u64| native_call("strchr", at, c, 0);
        assert_eq!(find(u64::from(b':')), at + 1, "the first of two");
        assert_eq!(find(u64::from(b'a')), at, "the first byte");
        assert_eq!(find(u64::from(b'd')), at + 7);
        assert_eq!(find(u64::from(b'@')), 0, "none: NULL");
        assert_eq!(find(0), at + 8, "0 finds the terminator");
        assert_eq!(find(u64::from(b'f')), 0, "nothing past the terminator is looked at");
        // c is converted to char: only its low byte counts, and a byte
        // above 0x7F (a negative char) is found too.
        assert_eq!(find(0x100 | u64::from(b'/')), at + 3);
        assert_eq!(find(0xFFFF_FFE9), at + 6, "(char)0xE9 given as -23");
        let empty = b"\0".to_vec();
        assert_eq!(native_call("strchr", empty.as_ptr() as u64, u64::from(b'x'), 0), 0);
        assert_eq!(native_call("strchr", empty.as_ptr() as u64, 0, 0), empty.as_ptr() as u64);
    }

    /// The elements bsearch's comparison function was shown, in order
    /// (`native_bsearch_probes_as_the_c_runtime`).
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    static PROBES: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

    /// A comparison function as a program gives bsearch (compiled code
    /// that uses the registers the x64 convention lets it): the key and
    /// the element are u32s.
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    extern "win64" fn compare_u32(key: *const u32, element: *const u32) -> i32 {
        PROBES.lock().unwrap().push(element as u64);
        // SAFETY: the test's key and array.
        let (key, element) = unsafe { (*key, *element) };
        key.cmp(&element) as i32
    }

    /// Run bsearch's machine code on this CPU, its slow path a stub that
    /// returns 0x5105 (the system call it would make).
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_bsearch(key: u64, base: u64, count: u64, width: u64, compare: u64) -> u64 {
        let native = crate::kernel::syscall::Native { code: native_x64("bsearch").unwrap(), slow: native_x64_slow("bsearch") };
        // SAFETY: a fresh page, written then made executable, called with
        // the x64 Windows convention the code is written for.
        unsafe {
            let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
            assert_ne!(page, libc::MAP_FAILED);
            let at = page as u64;
            let slow = [0xB8, 0x05, 0x51, 0x00, 0x00, 0xC3]; // mov eax, 0x5105; ret
            let code = crate::kernel::syscall::placed(native, at, at + 0x800);
            core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            core::ptr::copy_nonoverlapping(slow.as_ptr(), (page as *mut u8).add(0x800), slow.len());
            assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
            let function: extern "win64" fn(u64, u64, u64, u64, u64) -> u64 = core::mem::transmute(page);
            let result = function(key, base, count, width, compare);
            libc::munmap(page, 4096);
            result
        }
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_bsearch_probes_as_the_c_runtime() {
        // bsearch runs in the program as machine code that calls the
        // program's comparison function itself: before, the subsystem
        // called it back with the process's lock held for the whole search
        // (VLC: ~3,500 searches in 5 s, #256). It shows the comparison
        // function the same elements, in the same order, as Microsoft's C
        // runtime (`bsearch_probes`): which of equal elements is found
        // depends on it.
        let compare = compare_u32 as usize as u64;
        for count in 0..40u64 {
            // Sorted, with runs of equal values (each value twice or thrice).
            let array: Vec<u32> = (0..count as u32).map(|i| i * 2 / 5).collect();
            let base = array.as_ptr() as u64;
            for key in 0..=(count as u32 / 2 + 1) {
                let key_cell = key;
                let key_at = &key_cell as *const u32 as u64;
                let expected_probes = std::cell::RefCell::new(Vec::new());
                let expected = bsearch_probes(base, count, 4, |element| {
                    expected_probes.borrow_mut().push(element);
                    let value = array[((element - base) / 4) as usize];
                    key.cmp(&value) as i32
                });
                PROBES.lock().unwrap().clear();
                let found = native_bsearch(key_at, base, count, 4, compare);
                assert_eq!(found, expected.unwrap_or(0), "count {count}, key {key}");
                assert_eq!(*PROBES.lock().unwrap(), expected_probes.into_inner(), "count {count}, key {key}");
                if let Some(at) = expected {
                    assert_eq!(array[((at - base) / 4) as usize], key);
                } else {
                    assert!(!array.contains(&key));
                }
            }
        }
        // Wide elements (a struct of 24 bytes keyed by its first u32).
        let array: Vec<[u32; 6]> = (0..9).map(|i| [i * 10, 0xAAAA, 0, 0, 0, 0xBBBB]).collect();
        let base = array.as_ptr() as u64;
        let key = 70u32;
        assert_eq!(native_bsearch(&key as *const u32 as u64, base, 9, 24, compare), base + 7 * 24);
        let key = 71u32;
        assert_eq!(native_bsearch(&key as *const u32 as u64, base, 9, 24, compare), 0);
        // What the C runtime refuses goes to the system call (errno
        // EINVAL there); no element is compared.
        PROBES.lock().unwrap().clear();
        let key_at = &key as *const u32 as u64;
        assert_eq!(native_bsearch(key_at, base, 9, 0, compare), 0x5105, "no width");
        assert_eq!(native_bsearch(key_at, base, 9, 24, 0), 0x5105, "no comparison function");
        assert_eq!(native_bsearch(key_at, 0, 9, 24, compare), 0x5105, "no base for 9 elements");
        assert!(PROBES.lock().unwrap().is_empty());
        // No base and no elements: nothing found, nothing compared.
        assert_eq!(native_bsearch(key_at, 0, 0, 24, compare), 0);
        assert_eq!(native_bsearch(key_at, base, 0, 24, compare), 0);
        assert!(PROBES.lock().unwrap().is_empty());
    }

    #[test]
    fn bsearch_probes_as_microsofts_c_runtime() {
        // Microsoft's bsearch.cpp: of 4 elements it looks at the second
        // (the middle's lower neighbour), then halves; a last element is
        // compared once. 1, 2, 2, 3 searched for 2 finds the first 2.
        let probed = |values: &[i32], key: i32| {
            let mut seen = Vec::new();
            let found = bsearch_probes(100, values.len() as u64, 10, |at| {
                seen.push((at - 100) / 10);
                key.cmp(&values[((at - 100) / 10) as usize]) as i32
            });
            (found.map(|at| (at - 100) / 10), seen)
        };
        assert_eq!(probed(&[1, 2, 2, 3], 2), (Some(1), vec![1]));
        assert_eq!(probed(&[1, 2, 2, 3], 3), (Some(3), vec![1, 2, 3]));
        assert_eq!(probed(&[1, 2, 3], 3), (Some(2), vec![1, 2]));
        assert_eq!(probed(&[1, 2, 3], 0), (None, vec![1, 0]));
        assert_eq!(probed(&[5], 5), (Some(0), vec![0]));
        assert_eq!(probed(&[], 5), (None, vec![]));
        // 2, 2, 2, 2, 2: the middle (odd count: index 2) is found.
        assert_eq!(probed(&[2, 2, 2, 2, 2], 2), (Some(2), vec![2]));
    }

    #[test]
    fn bsearch_refuses_what_the_c_runtime_refuses() {
        // No width, no comparison function, or no base for elements: NULL
        // and errno EINVAL, the comparison function never called (the
        // slow path of the machine code, and 32-bit programs).
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        for args in [[0x100, 0x200, 3, 0, 0x9000], [0x100, 0x200, 3, 4, 0], [0x100, 0, 3, 4, 0x9000]] {
            assert_eq!(call(&ctx, &mut m, "_set_errno", &[0]).unwrap().wide, Some(0));
            assert_eq!(call(&ctx, &mut m, "bsearch", &args).unwrap().wide, Some(0), "{args:x?}");
            let errno = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
            assert_eq!(m.read_u32(errno as u32), Some(EINVAL), "{args:x?}");
        }
    }

    /// An element's key: its first u32, or its first byte when narrower.
    fn element_key(element: &[u8], width: usize) -> u32 {
        if width >= 4 {
            u32::from_le_bytes([element[0], element[1], element[2], element[3]])
        } else {
            u32::from(element[0])
        }
    }

    /// `qsort_steps` over `bytes` (elements of `width` bytes, ordered by
    /// `element_key`): the comparisons made, as element indices, and the
    /// elements as it leaves them.
    fn qsort_model(bytes: &[u8], width: usize) -> (Vec<(u64, u64)>, Vec<u8>) {
        const AT: u64 = 0x1000;
        let mut array = bytes.to_vec();
        let mut seen = Vec::new();
        qsort_steps(AT, (bytes.len() / width) as u64, width as u64, |step| match step {
            QsortStep::Compare(a, b) => {
                let (i, j) = (((a - AT) / width as u64) as usize, ((b - AT) / width as u64) as usize);
                seen.push((i as u64, j as u64));
                element_key(&array[i * width..], width).cmp(&element_key(&array[j * width..], width)) as i32
            }
            QsortStep::Swap(a, b) => {
                let (i, j) = ((a - AT) as usize, (b - AT) as usize);
                for k in 0..width {
                    array.swap(i + k, j + k);
                }
                0
            }
        });
        (seen, array)
    }

    /// `count` elements of `width` bytes: a key (from a fixed pseudo-random
    /// sequence, below `keys`; or rising or falling by `order`) then the
    /// element's index in the bytes left, which tells equal keys apart.
    fn qsort_input(seed: &mut u64, count: usize, keys: u32, order: u32, width: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(count * width);
        for i in 0..count {
            *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let random = ((*seed >> 33) as u32) % keys;
            let key = match order {
                0 => random,
                1 => i as u32 % keys,
                _ => (count - i) as u32 % keys,
            };
            let mut element = vec![0u8; width];
            let key_width = if width >= 4 { 4 } else { 1 };
            element[..key_width].copy_from_slice(&key.to_le_bytes()[..key_width]);
            for (k, byte) in element[key_width..].iter_mut().enumerate() {
                *byte = (i >> (8 * (k % 8))) as u8;
            }
            bytes.extend_from_slice(&element);
        }
        bytes
    }

    #[test]
    fn qsort_matches_the_ucrts_own_qsort_cpp() {
        // The UCRT's qsort.cpp, compiled as it is (with stand-ins for its
        // headers' macros) and run with a comparison function that logs
        // every pair it is shown, printed one line per case below: the
        // count of comparisons, a hash of the pairs in order, and where
        // each element ended (its index before), over 345 cases of 0 to
        // 1,000 elements of 8 bytes, keys all equal, few or all different,
        // at random, rising and falling (#261). qsort_steps prints the same
        // 103,365 bytes; the hash is of those.
        let mut seed = 12345u64;
        let mut text = String::new();
        for n in [0usize, 1, 2, 3, 5, 7, 8, 9, 10, 11, 13, 16, 17, 20, 25, 31, 32, 33, 40, 64, 100, 257, 1000] {
            for m in [1u32, 2, 3, 10, 1_000_000] {
                for order in 0..3 {
                    let bytes = qsort_input(&mut seed, n, m, order, 8);
                    let (seen, sorted) = qsort_model(&bytes, 8);
                    let mut hash = 1469598103934665603u64;
                    for (i, j) in &seen {
                        hash = (hash ^ (i * 1000003 + j)).wrapping_mul(1099511628211);
                    }
                    let tags: Vec<String> = sorted.chunks(8).map(|e| u32::from_le_bytes([e[4], e[5], e[6], e[7]]).to_string()).collect();
                    let tags = if tags.is_empty() { String::new() } else { format!(" {}", tags.join(" ")) };
                    text += &format!("n={n} m={m} o={order} c={} h={hash:016x}:{tags}\n", seen.len());
                }
            }
        }
        assert!(text.contains("n=8 m=10 o=0 c=28 h=ba9a776340892a6d: 1 4 6 7 3 0 5 2\n"));
        assert_eq!(text.len(), 103_365);
        let fnv = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        assert_eq!(fnv, 0x73ff_c1ae_b7c7_fa18, "the UCRT's qsort.cpp's output");
    }

    /// The element pairs qsort's comparison function was shown, in order
    /// (`native_qsort_compares_and_exchanges_as_the_c_runtime`), each test
    /// thread its own (the comparison function runs on the test's thread).
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn qsort_seen<R>(f: impl FnOnce(&mut Vec<(u64, u64)>) -> R) -> R {
        std::thread_local! {
            static SEEN: core::cell::RefCell<Vec<(u64, u64)>> = const { core::cell::RefCell::new(Vec::new()) };
        }
        SEEN.with_borrow_mut(f)
    }

    /// Comparison functions as a program gives qsort: by the elements'
    /// first u32, or their first byte.
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    extern "win64" fn compare_first_u32(a: *const u32, b: *const u32) -> i32 {
        qsort_seen(|seen| seen.push((a as u64, b as u64)));
        // SAFETY: elements of the test's array (unaligned for odd widths).
        let (a, b) = unsafe { (a.read_unaligned(), b.read_unaligned()) };
        a.cmp(&b) as i32
    }

    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    extern "win64" fn compare_first_byte(a: *const u8, b: *const u8) -> i32 {
        qsort_seen(|seen| seen.push((a as u64, b as u64)));
        // SAFETY: elements of the test's array.
        let (a, b) = unsafe { (*a, *b) };
        a.cmp(&b) as i32
    }

    /// Run qsort's machine code on this CPU, its slow path a stub that
    /// returns 0x5105 (the system call it would make).
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_qsort(base: u64, count: u64, width: u64, compare: u64) -> u64 {
        let native = crate::kernel::syscall::Native { code: native_x64("qsort").unwrap(), slow: native_x64_slow("qsort") };
        // SAFETY: a fresh page, written then made executable, called with
        // the x64 Windows convention the code is written for.
        unsafe {
            let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
            assert_ne!(page, libc::MAP_FAILED);
            let at = page as u64;
            let slow = [0xB8, 0x05, 0x51, 0x00, 0x00, 0xC3]; // mov eax, 0x5105; ret
            let code = crate::kernel::syscall::placed(native, at, at + 0x800);
            assert!(code.len() < 0x800);
            core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            core::ptr::copy_nonoverlapping(slow.as_ptr(), (page as *mut u8).add(0x800), slow.len());
            assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
            let function: extern "win64" fn(u64, u64, u64, u64) -> u64 = core::mem::transmute(page);
            let result = function(base, count, width, compare);
            libc::munmap(page, 4096);
            result
        }
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_qsort_compares_and_exchanges_as_the_c_runtime() {
        // qsort runs in the program as machine code that calls the
        // program's comparison function itself, with pointers to the
        // elements where they are (#261). It makes the same comparisons, in
        // the same order, and leaves equal elements in the same places, as
        // Microsoft's C runtime (`qsort_steps`): elements of each width,
        // keys all equal, few, or all different, at random, rising and
        // falling; the bytes after the key tell equal elements apart.
        let mut seed = 7u64;
        let mut cases = 0;
        for width in [1usize, 3, 4, 8, 12, 24] {
            let compare = if width >= 4 { compare_first_u32 as usize as u64 } else { compare_first_byte as usize as u64 };
            for count in (0..=40).chain([63, 64, 65, 100, 257, 1000]) {
                for keys in [1u32, 2, 3, 10, 200] {
                    for order in 0..3 {
                        let input = qsort_input(&mut seed, count, keys, order, width);
                        let (expected_seen, expected) = qsort_model(&input, width);
                        let mut array = input.clone();
                        let base = array.as_mut_ptr() as u64;
                        qsort_seen(Vec::clear);
                        native_qsort(base, count as u64, width as u64, compare);
                        let seen: Vec<(u64, u64)> = qsort_seen(|seen| seen.clone())
                            .into_iter()
                            .map(|(a, b)| {
                                assert!((a - base) % width as u64 == 0 && (b - base) % width as u64 == 0, "elements in place");
                                ((a - base) / width as u64, (b - base) / width as u64)
                            })
                            .collect();
                        let what = format!("width {width}, count {count}, keys {keys}, order {order}");
                        assert_eq!(seen, expected_seen, "{what}");
                        assert_eq!(array, expected, "{what}");
                        let sorted: Vec<u32> = array.chunks(width).map(|e| element_key(e, width)).collect();
                        assert!(sorted.windows(2).all(|w| w[0] <= w[1]), "{what}");
                        cases += 1;
                    }
                }
            }
        }
        assert!(cases > 1000);
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn native_qsort_refuses_what_the_c_runtime_refuses() {
        // No base for elements, no width, no comparison function: the
        // system call (errno EINVAL there), nothing compared. Fewer than two
        // elements: nothing to do, a NULL base included.
        let mut array = [3u32, 1, 2];
        let base = array.as_mut_ptr() as u64;
        let compare = compare_first_u32 as usize as u64;
        qsort_seen(Vec::clear);
        assert_eq!(native_qsort(0, 3, 4, compare), 0x5105, "no base for 3 elements");
        assert_eq!(native_qsort(base, 3, 0, compare), 0x5105, "no width");
        assert_eq!(native_qsort(base, 3, 4, 0), 0x5105, "no comparison function");
        assert_eq!(native_qsort(base, 0, 0, compare), 0x5105, "no width, even for nothing");
        native_qsort(0, 0, 4, compare);
        native_qsort(base, 1, 4, compare);
        assert!(qsort_seen(|seen| seen.is_empty()));
        assert_eq!(array, [3, 1, 2]);
        native_qsort(base, 3, 4, compare);
        assert_eq!(array, [1, 2, 3]);
    }

    #[test]
    fn qsort_refuses_what_the_c_runtime_refuses() {
        // The machine code's slow path, and 32-bit programs: errno EINVAL,
        // nothing compared, nothing moved.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_bytes(0x200, &[3, 0, 0, 0, 1, 0, 0, 0]).unwrap();
        for args in [[0, 2, 4, 0x9000], [0x200, 2, 0, 0x9000], [0x200, 2, 4, 0]] {
            assert_eq!(call(&ctx, &mut m, "_set_errno", &[0]).unwrap().wide, Some(0));
            call(&ctx, &mut m, "qsort", &args).unwrap();
            let errno = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
            assert_eq!(m.read_u32(errno as u32), Some(EINVAL), "{args:x?}");
        }
        assert_eq!(m.read_bytes(0x200, 8).unwrap(), [3, 0, 0, 0, 1, 0, 0, 0]);
    }

    /// Memory whose guest calls are a comparison function of u32s: records
    /// the elements it is shown.
    #[derive(Default)]
    struct Comparing {
        memory: Sparse,
        seen: Vec<(u64, u64)>,
        functions: Vec<u64>,
    }

    impl GuestMemory for Comparing {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            4
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.functions.push(func);
            self.seen.push((args[0], args[1]));
            let (a, b) = (self.memory.read_u32(args[0] as u32)?, self.memory.read_u32(args[1] as u32)?);
            Some(a.cmp(&b) as i32 as u32 as u64)
        }
    }

    #[test]
    fn the_subsystems_qsort_shows_the_elements_in_place() {
        // A 32-bit program's qsort (and the machine code's slow path) sorts
        // the array where it is, as Microsoft's does: the comparison
        // function is shown pointers into the array, not copies (a program
        // may compare the pointers, or work out an element's index from
        // one), the comparisons are qsort_steps', and equal elements end
        // where Microsoft's leave them. Before, it merge-sorted copies (#261).
        let ctx = ApiContext::default();
        let mut seed = 3u64;
        for count in [2usize, 7, 9, 33, 100] {
            let input = qsort_input(&mut seed, count, 4, 0, 8);
            let (expected_seen, expected) = qsort_model(&input, 8);
            let mut m = Comparing::default();
            m.write_bytes(0x4000, &input).unwrap();
            call(&ctx, &mut m, "qsort", &[0x4000, count as u64, 8, 0x1_2345_6780]).unwrap();
            assert_eq!(m.read_bytes(0x4000, input.len()).unwrap(), expected, "count {count}");
            let seen: Vec<(u64, u64)> = m.seen.iter().map(|&(a, b)| ((a - 0x4000) / 8, (b - 0x4000) / 8)).collect();
            assert_eq!(seen, expected_seen, "count {count}");
            // The comparison function's whole address (an ARM64 program's
            // may be above 4 GiB).
            assert!(m.functions.iter().all(|&f| f == 0x1_2345_6780));
        }
    }

    #[test]
    fn memory_functions() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let _ = m.write_bytes(0x1000, b"hello world");
        assert_eq!(call(&ctx, &mut m, "memcpy", &[0x2000, 0x1000, 5]).unwrap().wide, Some(0x2000));
        assert_eq!(m.read_bytes(0x2000, 5).unwrap(), b"hello");
        call(&ctx, &mut m, "memset", &[0x2000, b'x' as u64, 2]);
        assert_eq!(m.read_bytes(0x2000, 5).unwrap(), b"xxllo");
        assert_eq!(call(&ctx, &mut m, "memchr", &[0x1000, b'w' as u64, 11]).unwrap().wide, Some(0x1006));
        assert_eq!(call(&ctx, &mut m, "memchr", &[0x1000, b'z' as u64, 11]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "memcmp", &[0x1000, 0x2000, 5]).unwrap().wide.map(|v| v as i64), Some(i64::from(b'h') - i64::from(b'x')));
        assert_eq!(call(&ctx, &mut m, "memcmp", &[0x1002, 0x2002, 3]).unwrap().wide, Some(0));
    }

    #[test]
    fn searching_strings() {
        // MinGW's UCRT programs import these from api-ms-win-crt-private
        // and -string: a missing one returned 0, so "a/b" had no '/'.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let _ = m.write_bytes(0x1000, b"http:host:80/x\0");
        let find = |m: &mut Sparse, name: &str, a: u64, b: u64| call(&ctx, m, name, &[a, b]).unwrap().wide;
        assert_eq!(find(&mut m, "strchr", 0x1000, b':' as u64), Some(0x1004));
        assert_eq!(find(&mut m, "strrchr", 0x1000, b':' as u64), Some(0x1009));
        assert_eq!(find(&mut m, "strchr", 0x1000, b'@' as u64), Some(0));
        assert_eq!(find(&mut m, "strchr", 0x1000, 0), Some(0x100E));
        // Only the low byte of the int counts.
        assert_eq!(find(&mut m, "strchr", 0x1000, 0x100 | b'/' as u64), Some(0x100C));
        let wide: Vec<u8> = "a\\b\\c\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x2000, &wide);
        assert_eq!(find(&mut m, "wcschr", 0x2000, b'\\' as u64), Some(0x2002));
        assert_eq!(find(&mut m, "wcsrchr", 0x2000, b'\\' as u64), Some(0x2006));
        let _ = m.write_bytes(0x3000, b"host:80\0");
        assert_eq!(find(&mut m, "strstr", 0x1000, 0x3000), Some(0x1005));
        let _ = m.write_bytes(0x3100, b"nope\0");
        assert_eq!(find(&mut m, "strstr", 0x1000, 0x3100), Some(0));
    }

    #[test]
    fn printf_reads_a_64_bit_va_list() {
        let mut memory = Flat(vec![0; 512]);
        memory.write_bytes(100, b"Parent\0").unwrap();
        memory.write_bytes(120, b"hello\0").unwrap();
        // va_list: "Parent", 1 (long), "hello"
        memory.write_bytes(200, &100u64.to_le_bytes()).unwrap();
        memory.write_bytes(208, &1u64.to_le_bytes()).unwrap();
        memory.write_bytes(216, &120u64.to_le_bytes()).unwrap();
        let fmt: Vec<u16> = "[%s %ld]: %s|%5.2f".encode_utf16().collect();
        memory.write_bytes(224, &2.5f64.to_bits().to_le_bytes()).unwrap();
        let out = format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap();
        assert_eq!(String::from_utf16_lossy(&out), "[Parent 1]: hello| 2.50");
    }

    #[test]
    fn a_width_or_precision_of_gigabytes_makes_no_text_that_long() {
        // printf("%*d", 0x7FFFFFFF, 1), "%.*f", and 30 digits of width in
        // the format (#348): a million characters at most, no overflow.
        let mut memory = Flat(vec![0; 512]);
        memory.write_bytes(200, &0x7FFF_FFFFu64.to_le_bytes()).unwrap();
        memory.write_bytes(208, &1u64.to_le_bytes()).unwrap();
        let fmt: Vec<u16> = "%*d".encode_utf16().collect();
        assert_eq!(format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap().len(), PRINTF_LARGEST);
        memory.write_bytes(208, &1.5f64.to_bits().to_le_bytes()).unwrap();
        let fmt: Vec<u16> = "%.*f".encode_utf16().collect();
        assert_eq!(format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap().len(), 2 + FLOAT_PRECISION_LARGEST);
        let fmt: Vec<u16> = "%.*d".encode_utf16().collect();
        assert_eq!(format(&mut memory, &fmt, 200, false, false, locale::Ctype::C).unwrap().len(), PRINTF_LARGEST);
        let fmt: Vec<u16> = "%999999999999999999999999999999d".encode_utf16().collect();
        assert_eq!(format(&mut memory, &fmt, 208, false, false, locale::Ctype::C).unwrap().len(), PRINTF_LARGEST);
        // An ordinary width as it was.
        let fmt: Vec<u16> = "%5d".encode_utf16().collect();
        memory.write_bytes(208, &42u64.to_le_bytes()).unwrap();
        assert_eq!(String::from_utf16_lossy(&format(&mut memory, &fmt, 208, false, false, locale::Ctype::C).unwrap()), "   42");
    }

    #[test]
    fn floats_format_like_the_c_library() {
        assert_eq!(format_float(1.5, b'f', Some(2), false), "1.50");
        assert_eq!(format_float(12345.678, b'e', None, false), "1.234568e+04");
        assert_eq!(format_float(0.0001, b'g', None, false), "0.0001");
        assert_eq!(format_float(1e-5, b'g', None, false), "1e-05");
        assert_eq!(format_float(100.0, b'g', None, false), "100");
        assert_eq!(format_float(f64::INFINITY, b'f', None, false), "inf");
    }

    #[test]
    fn numbers_parse_like_strtol_and_strtod() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        assert_eq!(parse_integer(&units("  -42xyz"), 10), (42, true, 5, false));
        assert_eq!(parse_integer(&units("0x1F"), 0), (31, false, 4, false));
        assert_eq!(parse_integer(&units("017"), 0), (15, false, 3, false));
        assert_eq!(parse_float(&units(" 3.25e2!")), (325.0, 7));
        assert_eq!(parse_float(&units("abc")).1, 0);
    }

    #[test]
    fn dates_convert_both_ways() {
        let tm = broken_down(951_782_400); // 2000-02-29 00:00:00
        assert_eq!(&tm[..8], &[0, 0, 0, 29, 1, 100, 2, 59]);
        assert_eq!(time_of(&tm), 951_782_400);
    }

    #[test]
    fn the_whole_command_line_is_there_for_mingws_winmain_start_up() {
        // llvm-mingw's WinMain start-up (UCRT) reads __p__acmdln to find
        // what follows the program's name: without it a GUI program read
        // a null pointer before WinMain (DROPTGT.EXE, #680).
        #[derive(Default)]
        struct Mem(std::collections::BTreeMap<u32, u8>);
        impl GuestMemory for Mem {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
            }
            fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
                for (i, &b) in data.iter().enumerate() {
                    self.0.insert(va + i as u32, b);
                }
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
        }
        let mut ctx = ApiContext::default();
        ctx.shared.borrow().heap.add_range(0x10_0000, 0x1_0000);
        let mut memory = Mem::default();
        memory.write_bytes(0x2000, b"\"C:\\DROPTGT.EXE\" 10 20\0").unwrap();
        ctx.command_line_va = 0x2000;
        assert!(arg_count("__p__acmdln").is_some() && arg_count("__p__wcmdln").is_some());
        let slot = call(&ctx, &mut memory, "__p__acmdln", &[]).unwrap().value as u32;
        let text = memory.read_u32(slot).unwrap();
        assert_eq!(read_cstr(&mut memory, text), b"\"C:\\DROPTGT.EXE\" 10 20");
        let slot = call(&ctx, &mut memory, "__p__wcmdln", &[]).unwrap().value as u32;
        let text = memory.read_u32(slot).unwrap();
        assert_eq!(memory.read_bytes(text, 4).unwrap(), b"\"\0C\0");
    }

    #[test]
    fn command_lines_split_like_the_c_library() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let args = split_command_line(&units(r#"prog.exe "a b" c\"d e\\"#));
        let text: Vec<String> = args.iter().map(|a| String::from_utf16_lossy(a)).collect();
        assert_eq!(text, ["prog.exe", "a b", "c\"d", "e\\\\"]);
    }

    #[test]
    fn arm64_mixed_float_and_int_ucrt_calls_use_x0_after_d0() {
        struct Arm64Mem {
            mem: std::collections::BTreeMap<u32, u8>,
            d0: u64,
            out_d0: u64,
        }
        impl GuestMemory for Arm64Mem {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                Some((0..len as u32).map(|i| self.mem.get(&(va + i)).copied().unwrap_or(0)).collect())
            }
            fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
                for (i, &b) in data.iter().enumerate() {
                    self.mem.insert(va + i as u32, b);
                }
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
            fn ptr_size(&self) -> u32 { 8 }
            fn is_arm64(&self) -> bool { true }
            fn xmm(&mut self, index: usize) -> u64 { if index == 0 { self.d0 } else { 0 } }
            fn set_xmm0(&mut self, bits: u64) { self.out_d0 = bits; }
        }

        let ctx = ApiContext::default();
        let mut m = Arm64Mem { mem: Default::default(), d0: 3.0f64.to_bits(), out_d0: 0 };
        // ldexp(3.0, 4): 3.0 in D0, 4 in X0 (a[0]).
        call(&ctx, &mut m, "ldexp", &[4, 99]).unwrap();
        assert_eq!(f64::from_bits(m.out_d0), 48.0);

        // frexp(6.0, &exp): 6.0 in D0, &exp in X0 (a[0]).
        m.d0 = 6.0f64.to_bits();
        call(&ctx, &mut m, "frexp", &[0x200, 0]).unwrap();
        assert_eq!(f64::from_bits(m.out_d0), 0.75);
        assert_eq!(m.read_u32(0x200), Some(3));
    }

    #[test]
    fn a_file_grown_past_what_otw_can_give_is_a_full_disk() {
        // #352: the bare-metal file system's set_len and write refuse a
        // size the kernel's heap cannot give with OutOfMemory.
        assert_eq!(win32_error_of(&std::io::Error::from(std::io::ErrorKind::OutOfMemory)), 112);
    }

    #[test]
    fn win32_errors_map_to_errno_as_dosmaperr_does() {
        // #160: a failed open is ENOENT, not "No error".
        for (error, errno) in [
            (2, ENOENT),   // ERROR_FILE_NOT_FOUND
            (3, ENOENT),   // ERROR_PATH_NOT_FOUND
            (15, ENOENT),  // ERROR_INVALID_DRIVE
            (18, ENOENT),  // ERROR_NO_MORE_FILES
            (123, EINVAL), // ERROR_INVALID_NAME: not in the table
            (206, ENOENT), // ERROR_FILENAME_EXCED_RANGE
            (4, 24),       // ERROR_TOO_MANY_OPEN_FILES: EMFILE
            (5, EACCES),   // ERROR_ACCESS_DENIED
            (32, EACCES),  // ERROR_SHARING_VIOLATION (19..=36)
            (33, EACCES),  // ERROR_LOCK_VIOLATION
            (6, EBADF),    // ERROR_INVALID_HANDLE
            (8, 12),       // ERROR_NOT_ENOUGH_MEMORY: ENOMEM
            (11, 8),       // ERROR_BAD_FORMAT: ENOEXEC
            (193, 8),      // ERROR_BAD_EXE_FORMAT (188..=202): ENOEXEC
            (17, 18),      // ERROR_NOT_SAME_DEVICE: EXDEV
            (80, 17),      // ERROR_FILE_EXISTS: EEXIST
            (183, 17),     // ERROR_ALREADY_EXISTS: EEXIST
            (87, EINVAL),  // ERROR_INVALID_PARAMETER
            (109, 32),     // ERROR_BROKEN_PIPE: EPIPE
            (112, 28),     // ERROR_DISK_FULL: ENOSPC
            (128, 10),     // ERROR_WAIT_NO_CHILDREN: ECHILD
            (145, 41),     // ERROR_DIR_NOT_EMPTY: ENOTEMPTY
            (0, EINVAL),
        ] {
            assert_eq!(dosmaperr(error), errno, "Win32 error {error}");
        }
    }

    /// Memory whose running thread can be changed.
    #[derive(Default)]
    struct Threads {
        memory: Sparse,
        thread: u32,
    }
    impl GuestMemory for Threads {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
    }

    fn errno_of(ctx: &ApiContext, m: &mut dyn GuestMemory) -> (u32, u32) {
        let errno = call(ctx, m, "_errno", &[]).unwrap().wide.unwrap() as u32;
        let doserrno = call(ctx, m, "__doserrno", &[]).unwrap().wide.unwrap() as u32;
        (m.read_u32(errno).unwrap(), m.read_u32(doserrno).unwrap())
    }

    #[test]
    fn errno_is_each_threads_own() {
        let ctx = ApiContext::default();
        let mut m = Threads { thread: 1, ..Threads::default() };
        let first = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
        call(&ctx, &mut m, "_set_errno", &[ERANGE as u64]).unwrap();
        m.thread = 2;
        let second = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
        assert_ne!(first, second, "each thread has its own");
        assert_eq!(errno_of(&ctx, &mut m), (0, 0), "a new thread starts with 0");
        call(&ctx, &mut m, "_set_errno", &[EACCES as u64]).unwrap();
        m.thread = 1;
        assert_eq!(errno_of(&ctx, &mut m).0, ERANGE, "the other thread's did not change it");
        assert_eq!(call(&ctx, &mut m, "_errno", &[]).unwrap().wide, Some(first), "the same place each time");
        // _doserrno sits next to it, per thread too.
        assert_eq!(call(&ctx, &mut m, "__doserrno", &[]).unwrap().wide, Some(first + 4));
        // A thread that ended gives its up.
        thread_exited(&ctx, 2);
        assert_eq!(ctx.shared.borrow().heap.errno_of(2), None);
    }

    /// A process on its own drive C: (empty but for `EXISTS.TXT` and the
    /// folder `DIR`).
    fn on_drive(name: &str) -> (ApiContext, Sparse) {
        let root = crate::win32::crt::TestDir::drive(&format!("ucrt-errno-{name}")).kept();
        std::fs::create_dir_all(root.join("DIR")).unwrap();
        std::fs::write(root.join("EXISTS.TXT"), b"x").unwrap();
        (ApiContext::default(), Sparse::default())
    }

    #[test]
    fn the_find_functions_are_the_ucrts_too() {
        // #482: LibreOffice imports them from api-ms-win-crt-filesystem.
        let (ctx, mut m) = on_drive("find");
        for name in ["_findfirst64i32", "_wfindfirst64i32", "_findnext64i32", "_wfindnext64i32", "_findclose"] {
            assert!(arg_count(name).is_some(), "{name}");
        }
        m.write_bytes(0x200, b"C:\\EXISTS.TXT\0").unwrap();
        let handle = call(&ctx, &mut m, "_findfirst64i32", &[0x200, 0x1000]).unwrap().wide.unwrap();
        assert_ne!(handle, u64::MAX);
        assert_eq!(m.read_bytes(0x1000 + 36, 11).unwrap(), b"EXISTS.TXT\0");
        assert_eq!(call(&ctx, &mut m, "_findnext64i32", &[handle, 0x1000]).unwrap().wide, Some(u64::MAX), "nothing more");
        assert_eq!(call(&ctx, &mut m, "_findclose", &[handle]).unwrap().wide, Some(0));
        m.write_bytes(0x200, b"C:\\MISSING.TXT\0").unwrap();
        assert_eq!(call(&ctx, &mut m, "_findfirst64i32", &[0x200, 0x1000]).unwrap().wide, Some(u64::MAX));
    }

    #[test]
    fn sopen_dispatch_opens_as_sopen_s() {
        // #482: LibreOffice 26.8's inlined _sopen_s calls the narrow one;
        // stubbed, it ended the process in terminate().
        let (ctx, mut m) = on_drive("sopen");
        m.write_bytes(0x200, b"C:\\EXISTS.TXT\0").unwrap();
        let wide: Vec<u8> = "C:\\EXISTS.TXT\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x300, &wide).unwrap();
        for (name, path) in [("_sopen_dispatch", 0x200u64), ("_wsopen_dispatch", 0x300)] {
            assert_eq!(arg_count(name), Some(6));
            // (path, _O_RDONLY | _O_BINARY, _SH_DENYNO, 0, &fd, secure)
            assert_eq!(call(&ctx, &mut m, name, &[path, 0x8000, 0x40, 0, 0x400, 1]).unwrap().wide, Some(0), "{name}");
            let fd = m.read_u32(0x400).unwrap();
            assert_eq!(call(&ctx, &mut m, "_read", &[fd as u64, 0x500, 4]).unwrap().wide, Some(1));
            assert_eq!(call(&ctx, &mut m, "_close", &[fd as u64]).unwrap().wide, Some(0));
        }
    }

    #[test]
    fn a_stream_opened_to_append_writes_at_the_end_whatever_fseek_did() {
        // #580: "a" and "a+" (and _O_APPEND) write every time at the end.
        let (ctx, mut m) = on_drive("append");
        let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
        m.write_bytes(0x200, b"C:\\EXISTS.TXT\0").unwrap();
        m.write_bytes(0x300, b"a\0").unwrap();
        m.write_bytes(0x380, b"a+\0").unwrap();
        let write = |m: &mut Sparse, stream: u64, text: &[u8]| {
            m.write_bytes(0x500, text).unwrap();
            assert_eq!(call(&ctx, m, "fwrite", &[0x500, 1, text.len() as u64, stream]).unwrap().wide, Some(text.len() as u64));
        };
        let file = call(&ctx, &mut m, "fopen", &[0x200, 0x300]).unwrap().wide.unwrap();
        assert_ne!(file, 0);
        write(&mut m, file, b"1");
        assert_eq!(call(&ctx, &mut m, "fseek", &[file, 0, 0]).unwrap().wide, Some(0));
        write(&mut m, file, b"2");
        assert_eq!(call(&ctx, &mut m, "fclose", &[file]).unwrap().wide, Some(0));
        assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"x12");
        // "a+": reads where it seeks, writes at the end.
        let file = call(&ctx, &mut m, "fopen", &[0x200, 0x380]).unwrap().wide.unwrap();
        assert_eq!(call(&ctx, &mut m, "fseek", &[file, 0, 0]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "fread", &[0x600, 1, 1, file]).unwrap().wide, Some(1));
        assert_eq!(m.read_bytes(0x600, 1).unwrap(), b"x");
        write(&mut m, file, b"3");
        assert_eq!(call(&ctx, &mut m, "fclose", &[file]).unwrap().wide, Some(0));
        assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"x123");
        // _open(_O_WRONLY | _O_APPEND), _lseek to the start, _write.
        let fd = call(&ctx, &mut m, "_open", &[0x200, 0x9, 0]).unwrap().wide.unwrap();
        assert_ne!(fd, u64::MAX);
        assert_eq!(call(&ctx, &mut m, "_lseek", &[fd, 0, 0]).unwrap().wide, Some(0));
        m.write_bytes(0x500, b"4").unwrap();
        assert_eq!(call(&ctx, &mut m, "_write", &[fd, 0x500, 1]).unwrap().wide, Some(1));
        assert_eq!(call(&ctx, &mut m, "_close", &[fd]).unwrap().wide, Some(0));
        assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"x1234");
        // Without _O_APPEND: where it seeks.
        let fd = call(&ctx, &mut m, "_open", &[0x200, 0x1, 0]).unwrap().wide.unwrap();
        m.write_bytes(0x500, b"X").unwrap();
        assert_eq!(call(&ctx, &mut m, "_write", &[fd, 0x500, 1]).unwrap().wide, Some(1));
        assert_eq!(call(&ctx, &mut m, "_close", &[fd]).unwrap().wide, Some(0));
        assert_eq!(std::fs::read(root.join("EXISTS.TXT")).unwrap(), b"X1234");
    }

    #[test]
    fn a_duplicated_descriptor_keeps_the_file_open() {
        // #482: libxml2 opens a file, dups the descriptor, closes the first
        // and reads the second: LibreOffice's help files read as EBADF.
        let (ctx, mut m) = on_drive("dup");
        let wide: Vec<u8> = "C:\\EXISTS.TXT\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x200, &wide).unwrap();
        let first = call(&ctx, &mut m, "_wopen", &[0x200, 0x8000, 0x1B6]).unwrap().wide.unwrap();
        assert_ne!(first, u64::MAX);
        let second = call(&ctx, &mut m, "_dup", &[first]).unwrap().wide.unwrap();
        assert_ne!(second, first);
        assert_eq!(call(&ctx, &mut m, "_close", &[first]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "_read", &[second, 0x400, 16]).unwrap().wide, Some(1));
        assert_eq!(m.read_bytes(0x400, 1).unwrap(), b"x");
        assert_eq!(call(&ctx, &mut m, "_close", &[second]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "_read", &[second, 0x400, 16]).unwrap().wide, Some(u64::MAX), "closed");
    }

    #[test]
    fn a_failed_open_sets_errno_and_doserrno_from_the_win32_error() {
        // #160: VLC's first start logged "cannot open config file
        // (...vlcrc): No error".
        let (ctx, mut m) = on_drive("open");
        m.write_bytes(0x100, b"C:\\MISSING.TXT\0").unwrap();
        m.write_bytes(0x180, b"r\0").unwrap();
        let wide: Vec<u8> = "C:\\MISSING.TXT\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x200, &wide).unwrap();
        let wmode: Vec<u8> = "rt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x280, &wmode).unwrap();
        for (function, args) in [
            ("fopen", vec![0x100, 0x180]),
            ("_wfopen", vec![0x200, 0x280]),
            ("_fsopen", vec![0x100, 0x180, 0]),
            ("_open", vec![0x100, 0, 0]),
            ("_wopen", vec![0x200, 0x4000, 0]),
        ] {
            call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
            let result = call(&ctx, &mut m, function, &args).unwrap().wide.unwrap();
            assert!(result == 0 || result == u64::MAX, "{function} failed");
            assert_eq!(errno_of(&ctx, &mut m), (ENOENT, 2), "{function}");
        }
        // _sopen_s gives the errno back too, and -1 as the descriptor.
        call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
        assert_eq!(call(&ctx, &mut m, "_sopen_s", &[0x300, 0x100, 0, 0x40, 0]).unwrap().wide, Some(ENOENT as u64));
        assert_eq!(m.read_u32(0x300), Some(u32::MAX));
        assert_eq!(errno_of(&ctx, &mut m), (ENOENT, 2));
        // Creating a file that must not exist (_O_CREAT | _O_EXCL).
        m.write_bytes(0x400, b"C:\\EXISTS.TXT\0").unwrap();
        assert_eq!(call(&ctx, &mut m, "_open", &[0x400, 0x0501, 0x180]).unwrap().wide, Some(u64::MAX));
        assert_eq!(errno_of(&ctx, &mut m), (17, 80), "EEXIST, ERROR_FILE_EXISTS");
    }

    #[test]
    fn failed_file_calls_set_errno_and_doserrno() {
        let (ctx, mut m) = on_drive("calls");
        m.write_bytes(0x100, b"C:\\MISSING.TXT\0").unwrap();
        m.write_bytes(0x200, b"C:\\DIR\0").unwrap();
        m.write_bytes(0x300, b"C:\\ELSEWHERE.TXT\0").unwrap();
        let mut failing = |function: &str, args: &[u64], expected: (u32, u32)| {
            call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
            call(&ctx, &mut m, "_set_doserrno", &[0]).unwrap();
            assert_eq!(call(&ctx, &mut m, function, args).unwrap().wide, Some(u64::MAX), "{function} failed");
            assert_eq!(errno_of(&ctx, &mut m), expected, "{function}");
        };
        failing("_access", &[0x100, 0], (ENOENT, 2));
        failing("_stat64", &[0x100, 0x1000], (ENOENT, 2));
        failing("remove", &[0x100], (ENOENT, 2));
        failing("rename", &[0x100, 0x300], (ENOENT, 2));
        failing("_mkdir", &[0x200], (17, 183)); // EEXIST, ERROR_ALREADY_EXISTS
        failing("_rmdir", &[0x100], (ENOENT, 2));
    }

    #[test]
    fn removing_a_file_that_is_not_there_in_program_files_is_enoent_for_a_standard_user() {
        // #162: Firefox's updater, unelevated, removes its stale lock file
        // first; anything but ENOENT is "Update already in progress".
        use crate::win32::security::{Sid, Token};
        let (ctx, mut m) = on_drive("protected");
        let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
        std::fs::create_dir_all(root.join("Program Files/Mozilla Firefox")).unwrap();
        std::fs::write(root.join("Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
        ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let wide = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
        m.write_bytes(0x100, &wide("C:\\Program Files\\Mozilla Firefox/updated.update_in_progress.lock")).unwrap();
        m.write_bytes(0x200, &wide("C:\\Program Files\\Mozilla Firefox\\firefox.exe")).unwrap();
        m.write_bytes(0x300, &wide("C:\\Program Files\\Mozilla Firefox\\gone\\x.lock")).unwrap();
        let mut failing = |function: &str, args: &[u64], expected: (u32, u32)| {
            call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
            assert_eq!(call(&ctx, &mut m, function, args).unwrap().wide, Some(u64::MAX), "{function} failed");
            assert_eq!(errno_of(&ctx, &mut m), expected, "{function}");
        };
        failing("_wremove", &[0x100], (ENOENT, 2));
        failing("_wunlink", &[0x100], (ENOENT, 2));
        // A folder on the way that is not there: ERROR_PATH_NOT_FOUND.
        failing("_wremove", &[0x300], (ENOENT, 3));
        // Renaming one that is not there.
        failing("_wrename", &[0x100, 0x200], (ENOENT, 2));
        // One that is there stays the administrators' to delete.
        failing("_wremove", &[0x200], (13, 5)); // EACCES, ERROR_ACCESS_DENIED
        assert!(root.join("Program Files/Mozilla Firefox/firefox.exe").exists());
        // Opening one that is not there for writing (no _O_CREAT).
        failing("_wopen", &[0x100, 2, 0], (ENOENT, 2));
        // Creating one there is still denied.
        failing("_wopen", &[0x100, 0x102, 0x180], (13, 5));
    }
}

/// Machine code for C library leaves that 64-bit programs call in hot
/// loops (Firefox's software renderer calls `floorf` per pixel): run by the
/// CPU instead of dispatched. The x64 convention: arguments in RCX, RDX,
/// R8 (XMM0 for floating point), the result in RAX or XMM0.
pub fn native_x64(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        // roundss/roundsd xmm0, xmm0, mode (9 floor, 10 ceiling, 11
        // toward zero; inexact not raised); ret.
        "floorf" => &[0x66, 0x0F, 0x3A, 0x0A, 0xC0, 0x09, 0xC3],
        "ceilf" => &[0x66, 0x0F, 0x3A, 0x0A, 0xC0, 0x0A, 0xC3],
        "truncf" => &[0x66, 0x0F, 0x3A, 0x0A, 0xC0, 0x0B, 0xC3],
        "floor" => &[0x66, 0x0F, 0x3A, 0x0B, 0xC0, 0x09, 0xC3],
        "ceil" => &[0x66, 0x0F, 0x3A, 0x0B, 0xC0, 0x0A, 0xC3],
        "trunc" => &[0x66, 0x0F, 0x3A, 0x0B, 0xC0, 0x0B, 0xC3],
        // roundf/round: away from zero. x + copysign(0.5 - ulp, x), then
        // truncated: done as truncate(x + copysign(0.49999997, x)).
        "roundf" => &[
            0xB8, 0xFF, 0xFF, 0xFF, 0x3E, // mov eax, 0x3EFFFFFF (0.49999997)
            0x66, 0x0F, 0x6E, 0xC8, // movd xmm1, eax
            0x66, 0x0F, 0x7E, 0xC0, // movd eax, xmm0
            0x25, 0x00, 0x00, 0x00, 0x80, // and eax, 0x80000000
            0x66, 0x0F, 0x6E, 0xD0, // movd xmm2, eax
            0x0F, 0x56, 0xCA, // orps xmm1, xmm2
            0xF3, 0x0F, 0x58, 0xC1, // addss xmm0, xmm1
            0x66, 0x0F, 0x3A, 0x0A, 0xC0, 0x0B, // roundss xmm0, xmm0, 11
            0xC3,
        ],
        // memmove (and memcpy, the same code): rep movsb, backwards when
        // the destination overlaps the source's end; rdi and rsi kept
        // (callee-saved in the x64 convention) in r9 and r10.
        "memmove" | "memcpy" => &[
            0x48, 0x89, 0xC8, // mov rax, rcx
            0x49, 0x89, 0xF9, // mov r9, rdi
            0x49, 0x89, 0xF2, // mov r10, rsi
            0x48, 0x89, 0xCF, // mov rdi, rcx
            0x48, 0x89, 0xD6, // mov rsi, rdx
            0x4C, 0x89, 0xC1, // mov rcx, r8
            0x48, 0x39, 0xF7, // cmp rdi, rsi
            0x76, 0x19, // jbe forward
            0x4C, 0x8D, 0x1C, 0x0E, // lea r11, [rsi + rcx]
            0x4C, 0x39, 0xDF, // cmp rdi, r11
            0x73, 0x10, // jae forward
            0x48, 0x8D, 0x7C, 0x0F, 0xFF, // lea rdi, [rdi + rcx - 1]
            0x48, 0x8D, 0x74, 0x0E, 0xFF, // lea rsi, [rsi + rcx - 1]
            0xFD, // std
            0xF3, 0xA4, // rep movsb
            0xFC, // cld
            0xEB, 0x02, // jmp done
            0xF3, 0xA4, // forward: rep movsb
            0x4C, 0x89, 0xCF, // done: mov rdi, r9
            0x4C, 0x89, 0xD6, // mov rsi, r10
            0xC3,
        ],
        // memcmp: repe cmpsb; the difference of the first bytes that
        // differ (0 when none do, or for no bytes).
        "memcmp" => &[
            0x49, 0x89, 0xF9, // mov r9, rdi
            0x49, 0x89, 0xF2, // mov r10, rsi
            0x48, 0x89, 0xCE, // mov rsi, rcx
            0x48, 0x89, 0xD7, // mov rdi, rdx
            0x4C, 0x89, 0xC1, // mov rcx, r8
            0x31, 0xC0, // xor eax, eax
            0xF3, 0xA6, // repe cmpsb
            0x74, 0x0A, // je done
            0x0F, 0xB6, 0x46, 0xFF, // movzx eax, byte [rsi - 1]
            0x0F, 0xB6, 0x57, 0xFF, // movzx edx, byte [rdi - 1]
            0x29, 0xD0, // sub eax, edx
            0x4C, 0x89, 0xCF, // done: mov rdi, r9
            0x4C, 0x89, 0xD6, // mov rsi, r10
            0xC3,
        ],
        // memset: rep stosb with the byte in al.
        "memset" => &[
            0x49, 0x89, 0xF9, // mov r9, rdi
            0x49, 0x89, 0xCA, // mov r10, rcx
            0x48, 0x89, 0xCF, // mov rdi, rcx
            0x89, 0xD0, // mov eax, edx
            0x4C, 0x89, 0xC1, // mov rcx, r8
            0xF3, 0xAA, // rep stosb
            0x4C, 0x89, 0xCF, // mov rdi, r9
            0x4C, 0x89, 0xD0, // mov rax, r10
            0xC3,
        ],
        // sqrtss/sqrtsd xmm0, xmm0; ret.
        "sqrtf" => &[0xF3, 0x0F, 0x51, 0xC0, 0xC3],
        "sqrt" => &[0xF2, 0x0F, 0x51, 0xC0, 0xC3],
        // strlen: rax = rcx; while [rax] != 0: rax++; return rax - rcx.
        "strlen" => &[
            0x48, 0x89, 0xC8, // mov rax, rcx
            0x80, 0x38, 0x00, // loop: cmp byte [rax], 0
            0x74, 0x05, // je done
            0x48, 0xFF, 0xC0, // inc rax
            0xEB, 0xF6, // jmp loop
            0x48, 0x29, 0xC8, // done: sub rax, rcx
            0xC3,
        ],
        // wcslen: rax = rcx; while [rax] != 0: rax += 2; (rax - rcx) / 2.
        "wcslen" => &[
            0x48, 0x89, 0xC8, // mov rax, rcx
            0x66, 0x83, 0x38, 0x00, // loop: cmp word [rax], 0
            0x74, 0x06, // je done
            0x48, 0x83, 0xC0, 0x02, // add rax, 2
            0xEB, 0xF4, // jmp loop
            0x48, 0x29, 0xC8, // done: sub rax, rcx
            0x48, 0xD1, 0xE8, // shr rax, 1
            0xC3,
        ],
        // strcmp: the difference of the first differing bytes (unsigned).
        "strcmp" => &[
            0x0F, 0xB6, 0x01, // loop: movzx eax, byte [rcx]
            0x44, 0x0F, 0xB6, 0x02, // movzx r8d, byte [rdx]
            0x44, 0x29, 0xC0, // sub eax, r8d
            0x75, 0x0D, // jnz done
            0x45, 0x85, 0xC0, // test r8d, r8d
            0x74, 0x08, // jz done
            0x48, 0xFF, 0xC1, // inc rcx
            0x48, 0xFF, 0xC2, // inc rdx
            0xEB, 0xE7, // jmp loop
            0xC3, // done: ret
        ],
        // _stricmp (and _strcmpi): as strcmp, with A-Z as a-z (the "C"
        // locale's folding). VLC compares names with it thousands of times
        // a second, each a system call with the process's lock (#220).
        "_stricmp" | "_strcmpi" => &[
            0x0F, 0xB6, 0x01, // loop: movzx eax, byte [rcx]
            0x44, 0x0F, 0xB6, 0x02, // movzx r8d, byte [rdx]
            0x44, 0x8D, 0x48, 0xBF, // lea r9d, [rax - 'A']
            0x41, 0x83, 0xF9, 0x19, // cmp r9d, 25
            0x77, 0x03, // ja +3
            0x83, 0xC0, 0x20, // add eax, 0x20
            0x45, 0x8D, 0x48, 0xBF, // lea r9d, [r8 - 'A']
            0x41, 0x83, 0xF9, 0x19, // cmp r9d, 25
            0x77, 0x04, // ja +4
            0x41, 0x83, 0xC0, 0x20, // add r8d, 0x20
            0x44, 0x29, 0xC0, // sub eax, r8d
            0x75, 0x0D, // jnz done
            0x45, 0x85, 0xC0, // test r8d, r8d
            0x74, 0x08, // jz done
            0x48, 0xFF, 0xC1, // inc rcx
            0x48, 0xFF, 0xC2, // inc rdx
            0xEB, 0xCC, // jmp loop
            0xC3, // done: ret
        ],
        // strncmp: as strcmp, for at most R8 bytes.
        "strncmp" => &[
            0x31, 0xC0, // xor eax, eax
            0x4D, 0x85, 0xC0, // loop: test r8, r8
            0x74, 0x1C, // jz done
            0x0F, 0xB6, 0x01, // movzx eax, byte [rcx]
            0x44, 0x0F, 0xB6, 0x0A, // movzx r9d, byte [rdx]
            0x44, 0x29, 0xC8, // sub eax, r9d
            0x75, 0x10, // jnz done
            0x45, 0x85, 0xC9, // test r9d, r9d
            0x74, 0x0B, // jz done
            0x48, 0xFF, 0xC1, // inc rcx
            0x48, 0xFF, 0xC2, // inc rdx
            0x49, 0xFF, 0xC8, // dec r8
            0xEB, 0xDF, // jmp loop
            0xC3, // done: ret
        ],
        // strchr: the first byte equal to (char)c, the terminator included
        // (looking for 0 finds it); 0 when there is none. VLC: ~7,500
        // calls in 5 s, each a system call with the process's lock (#256).
        "strchr" => &[
            0x48, 0x89, 0xC8, // mov rax, rcx
            0x44, 0x8A, 0x00, // loop: mov r8b, [rax]
            0x41, 0x38, 0xD0, // cmp r8b, dl
            0x74, 0x0C, // je done
            0x45, 0x84, 0xC0, // test r8b, r8b
            0x74, 0x05, // jz not_found
            0x48, 0xFF, 0xC0, // inc rax
            0xEB, 0xEE, // jmp loop
            0x31, 0xC0, // not_found: xor eax, eax
            0xC3, // done: ret
        ],
        "bsearch" => &BSEARCH_X64,
        "qsort" => &QSORT_X64,
        _ => return None,
    })
}

/// Whether `name`'s machine code (`native_x64`) ends with a jump to its
/// own system call (`Native::slow`), for what it does not do itself.
pub fn native_x64_slow(name: &str) -> bool {
    matches!(name, "bsearch" | "qsort")
}

/// Where a [`native_x64`] code's RUNTIME_FUNCTION lies, as an offset into
/// the code, for code that calls the program back and so must be unwound
/// through (an exception its callback raises, a stack walk). Its RVAs are
/// relative to the code's start: placed at `at`, the code is a function
/// table of one entry at `at + offset` with base `at` (`RtlAddFunctionTable`).
pub fn native_x64_unwind(code: &[u8]) -> Option<u32> {
    if code == BSEARCH_X64.as_slice() {
        return Some(BSEARCH_X64_TABLE);
    }
    (code == QSORT_X64.as_slice()).then_some(QSORT_X64_TABLE)
}

/// Offset of bsearch's RUNTIME_FUNCTION in [`BSEARCH_X64`].
const BSEARCH_X64_TABLE: u32 = 0xBC;

/// bsearch(key RCX, base RDX, count R8, width R9, compare [RSP+0x28]) as
/// Microsoft's C runtime does it (`bsearch_probes`), calling the program's
/// comparison function itself: before, the subsystem called it back with
/// the process's lock held for the whole search (VLC: ~3,500 searches in
/// 5 s, #256). Arguments the C runtime refuses (no width, no comparison
/// function, no base for a count) go to the system call, which sets errno.
/// Its frame (seven registers pushed, 0x20 of home space for the callee)
/// is described by UNWIND_INFO at 0xA8 and a RUNTIME_FUNCTION at 0xBC
/// (relative to the code's start): an exception the comparison function
/// raises unwinds through it to bsearch's caller, as through msvcrt's own.
static BSEARCH_X64: [u8; 0xCD] = [
    0x4D, 0x85, 0xC9, // 0x00: test r9, r9
    0x0F, 0x84, 0xBF, 0x00, 0x00, 0x00, // je slow
    0x48, 0x8B, 0x44, 0x24, 0x28, // mov rax, [rsp + 0x28] (compare)
    0x48, 0x85, 0xC0, // test rax, rax
    0x0F, 0x84, 0xB1, 0x00, 0x00, 0x00, // je slow
    0x48, 0x85, 0xD2, // test rdx, rdx
    0x75, 0x09, // jne prologue
    0x4D, 0x85, 0xC0, // test r8, r8
    0x0F, 0x85, 0xA3, 0x00, 0x00, 0x00, // jne slow
    0x53, // 0x25 prologue: push rbx
    0x55, // push rbp
    0x56, // push rsi
    0x57, // push rdi
    0x41, 0x54, // push r12
    0x41, 0x55, // push r13
    0x41, 0x56, // push r14
    0x48, 0x83, 0xEC, 0x20, // sub rsp, 0x20 (home space; RSP 16-aligned)
    0x48, 0x89, 0xCB, // mov rbx, rcx (key)
    0x48, 0x89, 0xD6, // mov rsi, rdx (low)
    0x4C, 0x89, 0xC7, // mov rdi, r8 (count)
    0x4C, 0x89, 0xCD, // mov rbp, r9 (width)
    0x49, 0x89, 0xC4, // mov r12, rax (compare)
    0x48, 0x85, 0xFF, // 0x42 loop: test rdi, rdi
    0x74, 0x49, // je not_found
    0x49, 0x89, 0xFE, // mov r14, rdi
    0x49, 0xD1, 0xEE, // shr r14, 1 (half)
    0x74, 0x31, // je last (one element)
    0x40, 0xF6, 0xC7, 0x01, // test dil, 1
    0x75, 0x03, // jne odd
    0x49, 0xFF, 0xCE, // dec r14 (even: half - 1 below the middle)
    0x4D, 0x89, 0xF5, // 0x58 odd: mov r13, r14
    0x4C, 0x0F, 0xAF, 0xED, // imul r13, rbp
    0x49, 0x01, 0xF5, // add r13, rsi (middle)
    0x48, 0x89, 0xD9, // mov rcx, rbx
    0x4C, 0x89, 0xEA, // mov rdx, r13
    0x41, 0xFF, 0xD4, // call r12
    0x85, 0xC0, // test eax, eax
    0x74, 0x25, // je found
    0x78, 0x0A, // js less
    0x49, 0x8D, 0x74, 0x2D, 0x00, // lea rsi, [r13 + rbp] (above the middle)
    0x48, 0xD1, 0xEF, // shr rdi, 1 (half)
    0xEB, 0xC7, // jmp loop
    0x4C, 0x89, 0xF7, // 0x7B less: mov rdi, r14
    0xEB, 0xC2, // jmp loop
    0x48, 0x89, 0xD9, // 0x80 last: mov rcx, rbx
    0x48, 0x89, 0xF2, // mov rdx, rsi
    0x41, 0xFF, 0xD4, // call r12
    0x49, 0x89, 0xF5, // mov r13, rsi
    0x85, 0xC0, // test eax, eax
    0x74, 0x04, // je found
    0x31, 0xC0, // 0x90 not_found: xor eax, eax
    0xEB, 0x03, // jmp done
    0x4C, 0x89, 0xE8, // 0x94 found: mov rax, r13
    0x48, 0x83, 0xC4, 0x20, // 0x97 done: add rsp, 0x20
    0x41, 0x5E, // pop r14
    0x41, 0x5D, // pop r13
    0x41, 0x5C, // pop r12
    0x5F, // pop rdi
    0x5E, // pop rsi
    0x5D, // pop rbp
    0x5B, // pop rbx
    0xC3, // ret
    0xCC, 0xCC, // 0xA6: (to 4)
    // 0xA8 UNWIND_INFO: version 1, no handler, a prologue of 14 bytes, 8
    // slots, no frame register; the codes last operation first
    // (offset in the prologue, operation | register << 4).
    0x01, 0x0E, 0x08, 0x00,
    0x0E, 0x32, // sub rsp, 0x20: UWOP_ALLOC_SMALL (0x20 / 8 - 1 = 3)
    0x0A, 0xE0, // push r14: UWOP_PUSH_NONVOL
    0x08, 0xD0, // push r13
    0x06, 0xC0, // push r12
    0x04, 0x70, // push rdi
    0x03, 0x60, // push rsi
    0x02, 0x50, // push rbp
    0x01, 0x30, // push rbx
    // 0xBC RUNTIME_FUNCTION: the prologue to the ret, its UNWIND_INFO.
    0x25, 0x00, 0x00, 0x00, 0xA6, 0x00, 0x00, 0x00, 0xA8, 0x00, 0x00, 0x00,
    0xE9, 0x00, 0x00, 0x00, 0x00, // 0xC8 slow: jmp the system call
];

/// Offset of qsort's RUNTIME_FUNCTION in [`QSORT_X64`].
const QSORT_X64_TABLE: u32 = 0x27C;

/// qsort(base RCX, count RDX, width R8, compare R9) as Microsoft's C
/// runtime does it (`qsort_steps`: the same comparisons and exchanges, in
/// the same order), calling the program's comparison function itself with
/// pointers to the elements in place: before, the subsystem merge-sorted
/// copies of the elements, calling it back with the process's lock held
/// for the whole sort and showing it two scratch blocks (#261). Arguments
/// the C runtime refuses (no base for a count, no width, no comparison
/// function) go to the system call, which sets errno.
///
/// Registers kept across the calls: RBX width, R12 compare, RSI lo, RDI
/// hi, R13 mid, R14 loguy, R15 higuy, RBP the number of parts kept for
/// later, which are pairs (lo, hi) at [RSP + 0x20 + 16 * n] (62 of them,
/// as qsort.cpp's STKSIZ; the smaller part always goes first, so a stack
/// that deep is never full). Its frame (eight registers pushed, 0x408
/// bytes: 0x20 of home space for the callee and the stack) is described by
/// UNWIND_INFO at 0x264 and a RUNTIME_FUNCTION at 0x27C (relative to the
/// code's start) covering 0x27 to 0x221. The exchange (`swap`, 0x221) is a
/// leaf after it, called with the frame complete: a fault there (an element
/// that cannot be written) unwinds as a leaf to the body, then through the
/// frame.
static QSORT_X64: [u8; 0x28D] = [
    0x48, 0x85, 0xC9, // 0x000 start: test rcx,rcx
    0x75, 0x09, // 0x003 jne 0xe
    0x48, 0x85, 0xD2, // 0x005 test rdx,rdx
    0x0F, 0x85, 0x7A, 0x02, 0x00, 0x00, // 0x008 jne slow
    0x4D, 0x85, 0xC0, // 0x00e test r8,r8
    0x0F, 0x84, 0x71, 0x02, 0x00, 0x00, // 0x011 je slow
    0x4D, 0x85, 0xC9, // 0x017 test r9,r9
    0x0F, 0x84, 0x68, 0x02, 0x00, 0x00, // 0x01a je slow
    0x48, 0x83, 0xFA, 0x02, // 0x020 cmp rdx,0x2
    0x73, 0x01, // 0x024 jae prologue
    0xC3, // 0x026 ret
    0x53, // 0x027 prologue: push rbx
    0x55, // 0x028 push rbp
    0x56, // 0x029 push rsi
    0x57, // 0x02a push rdi
    0x41, 0x54, // 0x02b push r12
    0x41, 0x55, // 0x02d push r13
    0x41, 0x56, // 0x02f push r14
    0x41, 0x57, // 0x031 push r15
    0x48, 0x81, 0xEC, 0x08, 0x04, 0x00, 0x00, // 0x033 sub rsp,0x408
    0x4C, 0x89, 0xC3, // 0x03a mov rbx,r8
    0x4D, 0x89, 0xCC, // 0x03d mov r12,r9
    0x48, 0x89, 0xCE, // 0x040 mov rsi,rcx
    0x48, 0x8D, 0x42, 0xFF, // 0x043 lea rax,[rdx-0x1]
    0x49, 0x0F, 0xAF, 0xC0, // 0x047 imul rax,r8
    0x48, 0x8D, 0x3C, 0x01, // 0x04b lea rdi,[rcx+rax*1]
    0x31, 0xED, // 0x04f xor ebp,ebp
    0x48, 0x89, 0xF8, // 0x051 recurse: mov rax,rdi
    0x48, 0x29, 0xF0, // 0x054 sub rax,rsi
    0x31, 0xD2, // 0x057 xor edx,edx
    0x48, 0xF7, 0xF3, // 0x059 div rbx
    0x48, 0xFF, 0xC0, // 0x05c inc rax
    0x48, 0x83, 0xF8, 0x08, // 0x05f cmp rax,0x8
    0x77, 0x3A, // 0x063 ja partition
    0x48, 0x39, 0xF7, // 0x065 ss_outer: cmp rdi,rsi
    0x0F, 0x86, 0x81, 0x01, 0x00, 0x00, // 0x068 jbe pop
    0x49, 0x89, 0xF5, // 0x06e mov r13,rsi
    0x4C, 0x8D, 0x34, 0x1E, // 0x071 lea r14,[rsi+rbx*1]
    0x49, 0x39, 0xFE, // 0x075 ss_inner: cmp r14,rdi
    0x77, 0x15, // 0x078 ja ss_swap
    0x4C, 0x89, 0xF1, // 0x07a mov rcx,r14
    0x4C, 0x89, 0xEA, // 0x07d mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x080 call r12
    0x85, 0xC0, // 0x083 test eax,eax
    0x7E, 0x03, // 0x085 jle 0x8a
    0x4D, 0x89, 0xF5, // 0x087 mov r13,r14
    0x49, 0x01, 0xDE, // 0x08a add r14,rbx
    0xEB, 0xE6, // 0x08d jmp ss_inner
    0x4C, 0x89, 0xE9, // 0x08f ss_swap: mov rcx,r13
    0x48, 0x89, 0xFA, // 0x092 mov rdx,rdi
    0xE8, 0x87, 0x01, 0x00, 0x00, // 0x095 call swap
    0x48, 0x29, 0xDF, // 0x09a sub rdi,rbx
    0xEB, 0xC6, // 0x09d jmp ss_outer
    0x48, 0xD1, 0xE8, // 0x09f partition: shr rax,1
    0x48, 0x0F, 0xAF, 0xC3, // 0x0a2 imul rax,rbx
    0x4C, 0x8D, 0x2C, 0x06, // 0x0a6 lea r13,[rsi+rax*1]
    0x48, 0x89, 0xF1, // 0x0aa mov rcx,rsi
    0x4C, 0x89, 0xEA, // 0x0ad mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x0b0 call r12
    0x85, 0xC0, // 0x0b3 test eax,eax
    0x7E, 0x0B, // 0x0b5 jle 0xc2
    0x48, 0x89, 0xF1, // 0x0b7 mov rcx,rsi
    0x4C, 0x89, 0xEA, // 0x0ba mov rdx,r13
    0xE8, 0x5F, 0x01, 0x00, 0x00, // 0x0bd call swap
    0x48, 0x89, 0xF1, // 0x0c2 mov rcx,rsi
    0x48, 0x89, 0xFA, // 0x0c5 mov rdx,rdi
    0x41, 0xFF, 0xD4, // 0x0c8 call r12
    0x85, 0xC0, // 0x0cb test eax,eax
    0x7E, 0x0B, // 0x0cd jle 0xda
    0x48, 0x89, 0xF1, // 0x0cf mov rcx,rsi
    0x48, 0x89, 0xFA, // 0x0d2 mov rdx,rdi
    0xE8, 0x47, 0x01, 0x00, 0x00, // 0x0d5 call swap
    0x4C, 0x89, 0xE9, // 0x0da mov rcx,r13
    0x48, 0x89, 0xFA, // 0x0dd mov rdx,rdi
    0x41, 0xFF, 0xD4, // 0x0e0 call r12
    0x85, 0xC0, // 0x0e3 test eax,eax
    0x7E, 0x0B, // 0x0e5 jle 0xf2
    0x4C, 0x89, 0xE9, // 0x0e7 mov rcx,r13
    0x48, 0x89, 0xFA, // 0x0ea mov rdx,rdi
    0xE8, 0x2F, 0x01, 0x00, 0x00, // 0x0ed call swap
    0x49, 0x89, 0xF6, // 0x0f2 mov r14,rsi
    0x49, 0x89, 0xFF, // 0x0f5 mov r15,rdi
    0x4D, 0x39, 0xF5, // 0x0f8 part_loop: cmp r13,r14
    0x76, 0x15, // 0x0fb jbe 0x112
    0x49, 0x01, 0xDE, // 0x0fd add r14,rbx
    0x4D, 0x39, 0xEE, // 0x100 cmp r14,r13
    0x73, 0x0D, // 0x103 jae 0x112
    0x4C, 0x89, 0xF1, // 0x105 mov rcx,r14
    0x4C, 0x89, 0xEA, // 0x108 mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x10b call r12
    0x85, 0xC0, // 0x10e test eax,eax
    0x7E, 0xEB, // 0x110 jle 0xfd
    0x4D, 0x39, 0xF5, // 0x112 cmp r13,r14
    0x77, 0x15, // 0x115 ja 0x12c
    0x49, 0x01, 0xDE, // 0x117 add r14,rbx
    0x49, 0x39, 0xFE, // 0x11a cmp r14,rdi
    0x77, 0x0D, // 0x11d ja 0x12c
    0x4C, 0x89, 0xF1, // 0x11f mov rcx,r14
    0x4C, 0x89, 0xEA, // 0x122 mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x125 call r12
    0x85, 0xC0, // 0x128 test eax,eax
    0x7E, 0xEB, // 0x12a jle 0x117
    0x49, 0x29, 0xDF, // 0x12c sub r15,rbx
    0x4D, 0x39, 0xEF, // 0x12f cmp r15,r13
    0x76, 0x0D, // 0x132 jbe 0x141
    0x4C, 0x89, 0xF9, // 0x134 mov rcx,r15
    0x4C, 0x89, 0xEA, // 0x137 mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x13a call r12
    0x85, 0xC0, // 0x13d test eax,eax
    0x7F, 0xEB, // 0x13f jg 0x12c
    0x4D, 0x39, 0xF7, // 0x141 cmp r15,r14
    0x72, 0x15, // 0x144 jb part_done
    0x4C, 0x89, 0xF1, // 0x146 mov rcx,r14
    0x4C, 0x89, 0xFA, // 0x149 mov rdx,r15
    0xE8, 0xD0, 0x00, 0x00, 0x00, // 0x14c call swap
    0x4D, 0x39, 0xFD, // 0x151 cmp r13,r15
    0x75, 0xA2, // 0x154 jne part_loop
    0x4D, 0x89, 0xF5, // 0x156 mov r13,r14
    0xEB, 0x9D, // 0x159 jmp part_loop
    0x49, 0x01, 0xDF, // 0x15b part_done: add r15,rbx
    0x4D, 0x39, 0xFD, // 0x15e cmp r13,r15
    0x73, 0x15, // 0x161 jae 0x178
    0x49, 0x29, 0xDF, // 0x163 sub r15,rbx
    0x4D, 0x39, 0xEF, // 0x166 cmp r15,r13
    0x76, 0x0D, // 0x169 jbe 0x178
    0x4C, 0x89, 0xF9, // 0x16b mov rcx,r15
    0x4C, 0x89, 0xEA, // 0x16e mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x171 call r12
    0x85, 0xC0, // 0x174 test eax,eax
    0x74, 0xEB, // 0x176 je 0x163
    0x4D, 0x39, 0xFD, // 0x178 cmp r13,r15
    0x72, 0x15, // 0x17b jb 0x192
    0x49, 0x29, 0xDF, // 0x17d sub r15,rbx
    0x49, 0x39, 0xF7, // 0x180 cmp r15,rsi
    0x76, 0x0D, // 0x183 jbe 0x192
    0x4C, 0x89, 0xF9, // 0x185 mov rcx,r15
    0x4C, 0x89, 0xEA, // 0x188 mov rdx,r13
    0x41, 0xFF, 0xD4, // 0x18b call r12
    0x85, 0xC0, // 0x18e test eax,eax
    0x74, 0xEB, // 0x190 je 0x17d
    0x4C, 0x89, 0xF8, // 0x192 mov rax,r15
    0x48, 0x29, 0xF0, // 0x195 sub rax,rsi
    0x48, 0x89, 0xF9, // 0x198 mov rcx,rdi
    0x4C, 0x29, 0xF1, // 0x19b sub rcx,r14
    0x48, 0x39, 0xC8, // 0x19e cmp rax,rcx
    0x7C, 0x26, // 0x1a1 jl 0x1c9
    0x4C, 0x39, 0xFE, // 0x1a3 cmp rsi,r15
    0x73, 0x14, // 0x1a6 jae 0x1bc
    0x48, 0x89, 0xE8, // 0x1a8 mov rax,rbp
    0x48, 0xC1, 0xE0, 0x04, // 0x1ab shl rax,0x4
    0x48, 0x89, 0x74, 0x04, 0x20, // 0x1af mov [rsp+rax*1+0x20],rsi
    0x4C, 0x89, 0x7C, 0x04, 0x28, // 0x1b4 mov [rsp+rax*1+0x28],r15
    0x48, 0xFF, 0xC5, // 0x1b9 inc rbp
    0x49, 0x39, 0xFE, // 0x1bc cmp r14,rdi
    0x73, 0x2E, // 0x1bf jae pop
    0x4C, 0x89, 0xF6, // 0x1c1 mov rsi,r14
    0xE9, 0x88, 0xFE, 0xFF, 0xFF, // 0x1c4 jmp recurse
    0x49, 0x39, 0xFE, // 0x1c9 cmp r14,rdi
    0x73, 0x14, // 0x1cc jae 0x1e2
    0x48, 0x89, 0xE8, // 0x1ce mov rax,rbp
    0x48, 0xC1, 0xE0, 0x04, // 0x1d1 shl rax,0x4
    0x4C, 0x89, 0x74, 0x04, 0x20, // 0x1d5 mov [rsp+rax*1+0x20],r14
    0x48, 0x89, 0x7C, 0x04, 0x28, // 0x1da mov [rsp+rax*1+0x28],rdi
    0x48, 0xFF, 0xC5, // 0x1df inc rbp
    0x4C, 0x39, 0xFE, // 0x1e2 cmp rsi,r15
    0x73, 0x08, // 0x1e5 jae pop
    0x4C, 0x89, 0xFF, // 0x1e7 mov rdi,r15
    0xE9, 0x62, 0xFE, 0xFF, 0xFF, // 0x1ea jmp recurse
    0x48, 0x85, 0xED, // 0x1ef pop: test rbp,rbp
    0x74, 0x19, // 0x1f2 je done
    0x48, 0xFF, 0xCD, // 0x1f4 dec rbp
    0x48, 0x89, 0xE8, // 0x1f7 mov rax,rbp
    0x48, 0xC1, 0xE0, 0x04, // 0x1fa shl rax,0x4
    0x48, 0x8B, 0x74, 0x04, 0x20, // 0x1fe mov rsi,[rsp+rax*1+0x20]
    0x48, 0x8B, 0x7C, 0x04, 0x28, // 0x203 mov rdi,[rsp+rax*1+0x28]
    0xE9, 0x44, 0xFE, 0xFF, 0xFF, // 0x208 jmp recurse
    0x48, 0x81, 0xC4, 0x08, 0x04, 0x00, 0x00, // 0x20d done: add rsp,0x408
    0x41, 0x5F, // 0x214 pop r15
    0x41, 0x5E, // 0x216 pop r14
    0x41, 0x5D, // 0x218 pop r13
    0x41, 0x5C, // 0x21a pop r12
    0x5F, // 0x21c pop rdi
    0x5E, // 0x21d pop rsi
    0x5D, // 0x21e pop rbp
    0x5B, // 0x21f pop rbx
    0xC3, // 0x220 ret
    0x48, 0x39, 0xD1, // 0x221 swap: cmp rcx,rdx
    0x74, 0x3D, // 0x224 je 0x263
    0x49, 0x89, 0xD8, // 0x226 mov r8,rbx
    0x49, 0x83, 0xF8, 0x08, // 0x229 cmp r8,0x8
    0x72, 0x1A, // 0x22d jb 0x249
    0x48, 0x8B, 0x01, // 0x22f mov rax,[rcx]
    0x4C, 0x8B, 0x0A, // 0x232 mov r9,[rdx]
    0x4C, 0x89, 0x09, // 0x235 mov [rcx],r9
    0x48, 0x89, 0x02, // 0x238 mov [rdx],rax
    0x48, 0x83, 0xC1, 0x08, // 0x23b add rcx,0x8
    0x48, 0x83, 0xC2, 0x08, // 0x23f add rdx,0x8
    0x49, 0x83, 0xE8, 0x08, // 0x243 sub r8,0x8
    0xEB, 0xE0, // 0x247 jmp 0x229
    0x4D, 0x85, 0xC0, // 0x249 test r8,r8
    0x74, 0x15, // 0x24c je 0x263
    0x8A, 0x01, // 0x24e mov al,[rcx]
    0x44, 0x8A, 0x0A, // 0x250 mov r9b,[rdx]
    0x44, 0x88, 0x09, // 0x253 mov [rcx],r9b
    0x88, 0x02, // 0x256 mov [rdx],al
    0x48, 0xFF, 0xC1, // 0x258 inc rcx
    0x48, 0xFF, 0xC2, // 0x25b inc rdx
    0x49, 0xFF, 0xC8, // 0x25e dec r8
    0xEB, 0xE6, // 0x261 jmp 0x249
    0xC3, // 0x263 ret
    // 0x264 UNWIND_INFO: version 1, no handler, a prologue of 19 bytes, 10
    // slots, no frame register; the codes last operation first.
    0x01, 0x13, 0x0A, 0x00,
    0x13, 0x01, 0x81, 0x00, // sub rsp, 0x408: UWOP_ALLOC_LARGE, 0x408 / 8
    0x0C, 0xF0, // push r15: UWOP_PUSH_NONVOL
    0x0A, 0xE0, // push r14
    0x08, 0xD0, // push r13
    0x06, 0xC0, // push r12
    0x04, 0x70, // push rdi
    0x03, 0x60, // push rsi
    0x02, 0x50, // push rbp
    0x01, 0x30, // push rbx
    // 0x27C RUNTIME_FUNCTION: the prologue to the ret, its UNWIND_INFO.
    0x27, 0x00, 0x00, 0x00, 0x21, 0x02, 0x00, 0x00, 0x64, 0x02, 0x00, 0x00,
    0xE9, 0x00, 0x00, 0x00, 0x00, // 0x288 slow: jmp the system call
];
