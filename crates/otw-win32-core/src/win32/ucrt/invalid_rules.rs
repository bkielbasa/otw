//! The arguments the UCRT refuses before it does anything (#2424): for
//! each function, which NULL pointer, zero size, bad descriptor, radix or
//! mode `inv2424.c` saw it call the invalid-parameter handler for, the
//! errno it leaves, what it answers and what it writes first
//! (testdata/inv2424-windows.txt). One table, so that the functions'
//! own code starts from arguments Windows would have taken.
//!
//! Only what was measured is here. A refusal a function makes while it
//! works (a buffer too small for the result, a size that does not fit)
//! goes through `invalid::parameter` where it is found.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a refused call leaves behind.
#[derive(Clone, Copy, Debug)]
pub(super) enum Effect {
    /// A NUL at the narrow buffer argument.
    Nul(usize),
    /// A NUL at the wide buffer argument.
    WideNul(usize),
    /// A 32-bit value at the pointer argument.
    Put32(usize, u32),
    /// A pointer-sized zero at the pointer argument.
    ZeroPointer(usize),
    /// So many bytes of a value at the pointer argument.
    Fill(usize, usize, u8),
    /// A floating-point zero as the result.
    ZeroDouble,
}

/// A call refused for its arguments.
#[derive(Debug)]
pub(super) struct Refusal {
    /// The errno it leaves, if it sets one.
    pub(super) errno: Option<u32>,
    /// Whether the handler runs (not for the failures Windows answers
    /// quietly).
    pub(super) handler: bool,
    /// errno is set after the handler ran, not before (`eih=0`).
    pub(super) after: bool,
    pub(super) ret: u64,
    pub(super) effects: Vec<Effect>,
}

const MINUS_ONE: u64 = u64::MAX;
const INT_MAX: u64 = 0x7FFF_FFFF;
const WEOF: u64 = 0xFFFF;

fn invalid(errno: u32, ret: u64) -> Option<Refusal> {
    Some(Refusal { errno: Some(errno), handler: true, after: false, ret, effects: Vec::new() })
}

/// errno set once the handler has run.
fn late(errno: u32, ret: u64) -> Option<Refusal> {
    Some(Refusal { errno: Some(errno), handler: true, after: true, ret, effects: Vec::new() })
}

/// A failure answered with errno and nothing called.
fn quiet(errno: u32, ret: u64) -> Option<Refusal> {
    Some(Refusal { errno: Some(errno), handler: false, after: false, ret, effects: Vec::new() })
}

fn with(refusal: Option<Refusal>, effects: &[Effect]) -> Option<Refusal> {
    refusal.map(|mut refusal| {
        refusal.effects.extend_from_slice(effects);
        refusal
    })
}

/// Whether `mode` does not start as one of fopen's: `r`, `w` or `a`
/// ("" and "z" measured). What follows the letter is the opening
/// function's to judge, where it reads it.
fn bad_mode(mode: &[u16]) -> bool {
    let first = mode.iter().copied().find(|&unit| unit != u16::from(b' '));
    !matches!(first.and_then(|unit| u8::try_from(unit).ok()), Some(b'r' | b'w' | b'a'))
}

/// The refusal of `name(a...)`, if Windows' UCRT refuses these
/// arguments before it works.
pub(super) fn refusal(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<Refusal> {
    use Effect::*;
    let ones = if memory.ptr_size() == 8 { u64::MAX } else { 0xFFFF_FFFF };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0) & ones;
    let null = |i: usize| arg(i) == 0;
    let int = |i: usize| arg(i) as u32 as i32;
    let big = |i: usize| arg(i) > INT_MAX;
    // A descriptor that is none: -1, or one not open. (-2, a standard
    // stream without handle, fails quietly.)
    let bad_fd = |i: usize| int(i) == -1 || (int(i) >= 0 && fd_of(ctx, int(i)).is_none());
    let wide = name.contains("wcs") || name.starts_with("_w") || name.starts_with("w") || name.contains("wprintf") || name.contains("wscanf");
    let nul = |i: usize| if wide { WideNul(i) } else { Nul(i) };
    let text = |memory: &mut dyn GuestMemory, i: usize| -> Vec<u16> {
        if wide { wstr(memory, arg(i)) } else { cstr(memory, arg(i)).into_iter().map(u16::from).collect() }
    };
    match name {
        // ── Bounded copies ──
        "strcpy_s" | "wcscpy_s" | "strcat_s" | "wcscat_s" => {
            if null(0) || arg(1) == 0 {
                return invalid(EINVAL, 22);
            }
            if null(2) {
                return with(invalid(EINVAL, 22), &[nul(0)]);
            }
            // (A destination with no end in its size.)
            if name.ends_with("cat_s") && counted_units(memory, arg(0), arg(1), wide).len() as u64 >= arg(1) {
                return with(invalid(EINVAL, 22), &[nul(0)]);
            }
            None
        }
        "strncpy_s" | "wcsncpy_s" | "_mbsncpy_s" | "_mbsnbcpy_s" | "strncat_s" | "wcsncat_s" => {
            let copy = name.contains("cpy");
            if copy && arg(3) == 0 && null(0) && arg(1) == 0 {
                return Some(Refusal { errno: None, handler: false, after: false, ret: 0, effects: Vec::new() });
            }
            if null(0) || arg(1) == 0 {
                return invalid(EINVAL, 22);
            }
            if null(2) {
                if copy && arg(3) == 0 {
                    return Some(Refusal { errno: None, handler: false, after: false, ret: 0, effects: vec![nul(0)] });
                }
                return with(invalid(EINVAL, 22), &[nul(0)]);
            }
            None
        }
        "_mbccpy_s" | "_mbccpy_s_l" if null(0) || arg(1) == 0 || null(3) => {
            let emptied = if !null(0) && arg(1) != 0 { vec![Put32(2, 0), Nul(0)] } else { vec![Put32(2, 0)] };
            with(invalid(EINVAL, 22), &emptied)
        }
        "strtok_s" | "wcstok_s" => {
            let kept = if null(2) { 0 } else { memory.read_ptr_at(arg(2)).unwrap_or(0) };
            (null(1) || null(2) || (null(0) && kept == 0)).then(|| invalid(EINVAL, 0)).flatten()
        }
        "_wcslwr" if null(0) => invalid(EINVAL, 0),
        "_wcsupr_s" if !null(0) && arg(1) != 0 && counted_units(memory, arg(0), arg(1), true).len() as u64 >= arg(1) => {
            with(invalid(EINVAL, 22), &[WideNul(0)])
        }
        "strerror_s" | "_wcserror_s" if null(0) || arg(1) == 0 => invalid(EINVAL, 22),
        "_swab" if null(0) || null(1) || int(2) < 0 => invalid(EINVAL, 0),
        // ── Comparisons: _NLSCMPERROR ──
        "_stricmp" | "_wcsicmp" | "strcoll" | "_stricoll" | "wcscoll" | "_wcsicoll" | "_mbscmp" if null(0) || null(1) => {
            invalid(EINVAL, INT_MAX)
        }
        "_strnicmp" | "_wcsnicmp" | "_strncoll" | "_strnicoll" | "_wcsncoll" | "_wcsnicoll" | "_wcsncoll_l" | "_wcsnicoll_l"
            if null(0) || null(1) || big(2) =>
        {
            invalid(EINVAL, INT_MAX)
        }
        "_memicmp" | "_memicmp_l" if arg(2) != 0 && (null(0) || null(1)) => invalid(EINVAL, INT_MAX),
        "strxfrm" | "wcsxfrm" if (null(0) && arg(2) != 0) || null(1) || big(2) => invalid(EINVAL, INT_MAX),
        // ── Numbers ──
        "strtol" | "strtoul" | "strtoll" | "strtoull" | "_strtoi64" | "_strtoui64" | "wcstol" | "wcstoul" | "wcstoll"
        | "wcstoull" | "_wcstoi64" | "_wcstoui64" => {
            if null(0) {
                return invalid(EINVAL, 0);
            }
            let radix = int(2);
            (radix != 0 && !(2..=36).contains(&radix)).then(|| late(EINVAL, 0)).flatten()
        }
        "atoi" | "atol" | "_atoi64" | "_wtoi" if null(0) => invalid(EINVAL, 0),
        "atof" | "strtod" | "wcstod" if null(0) => with(invalid(EINVAL, 0), &[ZeroDouble]),
        "_itoa_s" | "_ltoa_s" | "_ultoa_s" | "_i64toa_s" | "_ui64toa_s" | "_itow_s" | "_ltow_s" | "_ultow_s" | "_i64tow_s"
        | "_ui64tow_s" => {
            if null(1) || arg(2) == 0 {
                return invalid(EINVAL, 22);
            }
            let wide = name.contains("tow");
            (!(2..=36).contains(&int(3))).then(|| with(invalid(EINVAL, 22), &[if wide { WideNul(1) } else { Nul(1) }])).flatten()
        }
        "_ecvt" if null(2) || null(3) => late(EINVAL, 0),
        "mbstowcs_s" | "wcstombs_s" => {
            let to_wide = name == "mbstowcs_s";
            if (null(1) && arg(2) != 0) || (!null(1) && arg(2) == 0) {
                return late(EINVAL, 22);
            }
            (!null(1) && null(3)).then(|| with(late(EINVAL, 22), &[if to_wide { WideNul(1) } else { Nul(1) }, ZeroPointer(0)])).flatten()
        }
        "mbstowcs" if null(1) => with(late(EINVAL, MINUS_ONE), &[WideNul(0)]),
        "wcstombs" if null(1) => late(EINVAL, MINUS_ONE),
        // ── Formatted output and input ──
        "__stdio_common_vfprintf" | "__stdio_common_vfprintf_s" | "__stdio_common_vfwprintf" | "__stdio_common_vfwprintf_s"
            if null(1) || null(2) =>
        {
            late(EINVAL, MINUS_ONE)
        }
        "__stdio_common_vsprintf" | "__stdio_common_vswprintf" if null(3) || (null(1) && arg(2) != 0) => late(EINVAL, MINUS_ONE),
        "__stdio_common_vsprintf_s" | "__stdio_common_vswprintf_s" if null(1) || arg(2) == 0 || null(3) => late(EINVAL, MINUS_ONE),
        "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" if null(1) || arg(2) == 0 || null(4) => late(EINVAL, MINUS_ONE),
        "__stdio_common_vsscanf" | "__stdio_common_vswscanf" if null(1) || null(3) => invalid(EINVAL, MINUS_ONE),
        "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" if null(1) || null(2) => invalid(EINVAL, MINUS_ONE),
        // ── Streams ──
        "fopen" | "_wfopen" | "_fsopen" | "_wfsopen" => {
            if null(0) || null(1) || bad_mode(&text(memory,1)) {
                return invalid(EINVAL, 0);
            }
            // (Measured with 0x1234; the sharing modes are in 0xF0.)
            if name.contains("fsopen") && arg(2) & !0xF0 != 0 {
                return invalid(EINVAL, 0);
            }
            // (No name at all: no file, and nothing called.)
            text(memory,0).is_empty().then(|| quiet(EINVAL, 0)).flatten()
        }
        "freopen" | "_wfreopen" => {
            if null(2) || null(1) || bad_mode(&text(memory,1)) {
                return invalid(EINVAL, 0);
            }
            null(0).then(|| quiet(EBADF, 0)).flatten()
        }
        "fopen_s" | "_wfopen_s" => {
            if null(0) {
                return invalid(EINVAL, 22);
            }
            (null(1) || null(2) || bad_mode(&text(memory,2))).then(|| with(invalid(EINVAL, 22), &[ZeroPointer(0)])).flatten()
        }
        "_fdopen" | "_wfdopen" => {
            if null(1) || bad_mode(&text(memory,1)) {
                return invalid(EINVAL, 0);
            }
            bad_fd(0).then(|| invalid(EBADF, 0)).flatten()
        }
        "fclose" | "ftell" | "_ftelli64" if null(0) => late(EINVAL, MINUS_ONE),
        "rewind" | "setbuf" if null(0) => late(EINVAL, 0),
        "fgetc" | "getc" | "_getw" | "_fileno" if null(0) => invalid(EINVAL, MINUS_ONE),
        "clearerr" | "feof" | "ferror" if null(0) => invalid(EINVAL, 0),
        "ungetc" if null(1) => invalid(EINVAL, MINUS_ONE),
        "fputc" | "putc" if null(1) => late(EINVAL, MINUS_ONE),
        "fgetwc" if null(0) => invalid(EINVAL, WEOF),
        "ungetwc" if null(1) => invalid(EINVAL, WEOF),
        "fputwc" if null(1) => late(EINVAL, WEOF),
        "fgets" | "fgetws" if int(1) != 0 && (null(0) || int(1) < 0 || null(2)) => invalid(EINVAL, 0),
        "fputs" | "fputws" if null(0) || null(1) => late(EINVAL, MINUS_ONE),
        "puts" if null(0) => late(EINVAL, MINUS_ONE),
        "_putws" if null(0) => late(EINVAL, WEOF),
        "fread" if arg(1) != 0 && arg(2) != 0 && (null(0) || null(3)) => invalid(EINVAL, 0),
        "fwrite" if arg(1) != 0 && arg(2) != 0 && (null(0) || null(3)) => late(EINVAL, 0),
        "fseek" | "_fseeki64" if null(0) || !(0..=2).contains(&int(2)) => late(EINVAL, MINUS_ONE),
        "fgetpos" | "fsetpos" if null(0) || null(1) => invalid(EINVAL, MINUS_ONE),
        "setvbuf" => {
            const IONBF: i32 = 4;
            let sized = int(2) != IONBF && (arg(3) < 2 || big(3));
            (null(0) || !matches!(int(2), 0 | 0x40 | IONBF) || sized).then(|| late(EINVAL, MINUS_ONE)).flatten()
        }
        "_get_stream_buffer_pointers" | "_get_fmode" | "rand_s" if null(0) => invalid(EINVAL, 22),
        "_cputs" | "_cputws" if null(0) => invalid(EINVAL, MINUS_ONE),
        // ── Descriptors ──
        "_close" | "_write" | "_lseek" | "_lseeki64" | "_tell" | "_telli64" | "_dup" | "_chsize" if bad_fd(0) => {
            late(EBADF, MINUS_ONE)
        }
        // (A target that is no descriptor's number: -1 and 9999 measured;
        // the UCRT has 8192 at most, #1885.)
        "_dup2" if bad_fd(0) || int(1) == -1 || int(1) >= 8192 => late(EBADF, MINUS_ONE),
        "_chsize_s" if bad_fd(0) => late(EBADF, 9),
        // (A size below zero.)
        "_chsize" if int(1) < 0 => late(EINVAL, MINUS_ONE),
        // (A 64-bit size, whole in a 32-bit program too.)
        "_chsize_s" if (a.get(1).copied().unwrap_or(0) as i64) < 0 => late(EINVAL, 22),
        "_read" | "_commit" | "_eof" | "_filelength" | "_filelengthi64" | "_setmode" | "_get_osfhandle" | "_locking"
        | "_futime64" | "_futime32"
            if bad_fd(0) =>
        {
            invalid(EBADF, MINUS_ONE)
        }
        // (-1 and 9999, a number no descriptor has: the handler. One
        // that was closed is no terminal, and nothing more is said.)
        "_isatty" if int(0) == -1 || int(0) >= 8192 => invalid(EBADF, 0),
        "_isatty" if bad_fd(0) => Some(Refusal { errno: None, handler: false, after: false, ret: 0, effects: Vec::new() }),
        "_fstat64" if bad_fd(0) => with(invalid(EBADF, MINUS_ONE), &[Fill(1, 56, 0)]),
        "_fstat64i32" if bad_fd(0) => with(invalid(EBADF, MINUS_ONE), &[Fill(1, 48, 0)]),
        "_fstat32" if bad_fd(0) => with(invalid(EBADF, MINUS_ONE), &[Fill(1, 36, 0)]),
        // (A standard stream that has no handle.)
        "_close" | "_read" | "_write" | "_lseek" | "_setmode" | "_get_osfhandle" if int(0) == -2 => quiet(EBADF, MINUS_ONE),
        "_isatty" if int(0) == -2 => quiet(EBADF, 0),
        "_fstat64" if int(0) == -2 => with(quiet(EBADF, MINUS_ONE), &[Fill(1, 56, 0)]),
        "_fstat64" if null(1) => invalid(EINVAL, MINUS_ONE),
        "_read" if int(2) != 0 && (null(1) || int(2) < 0) => invalid(EINVAL, MINUS_ONE),
        "_write" if int(2) != 0 && null(1) => late(EINVAL, MINUS_ONE),
        "_stat64" | "_wstat64" | "_stat64i32" => {
            if null(0) {
                return with(invalid(EINVAL, MINUS_ONE), &[Fill(1, if name == "_stat64i32" { 48 } else { 56 }, 0)]);
            }
            null(1).then(|| invalid(EINVAL, MINUS_ONE)).flatten()
        }
        "_utime64" | "_wutime64" | "_chmod" | "_wchmod" | "_chdir" | "_wchdir" | "_open" | "_wopen" | "_creat" | "_putenv"
        | "_wputenv" | "_pclose"
            if null(0) =>
        {
            invalid(EINVAL, MINUS_ONE)
        }
        // (Measured with mode 99. The modes 1, 3, 5 and 7, an "execute"
        // bit other systems have, were not: they stay as they were.)
        "_access" | "_waccess" if null(0) || arg(1) & !7 != 0 => invalid(EINVAL, MINUS_ONE),
        "_getcwd" | "_wgetcwd" if !null(0) && int(1) <= 0 => invalid(EINVAL, 0),
        "_sopen_s" | "_wsopen_s" => {
            const O_CREAT: u64 = 0x100;
            if null(0) {
                return invalid(EINVAL, 22);
            }
            // (Both measured with 0x1234 alone: the sharing modes are in
            // 0xF0, and permission bits other systems have, 0666, were
            // not tried and stay as they were.)
            let share = arg(3) & !0xF0 != 0;
            let permission = arg(2) & O_CREAT != 0 && arg(4) & !0x1FF != 0;
            (null(1) || share || permission).then(|| with(invalid(EINVAL, 22), &[Put32(0, u32::MAX)])).flatten()
        }
        "_mktemp" | "_wmktemp" if null(0) => invalid(EINVAL, 0),
        "_mktemp_s" | "_wmktemp_s" | "_makepath_s" | "_wmakepath_s" if null(0) || arg(1) == 0 => invalid(EINVAL, 22),
        "_splitpath_s" | "_wsplitpath_s" => {
            // (A part's buffer and its size: both or neither.)
            let lopsided = (0..4).any(|part| null(1 + part * 2) != (arg(2 + part * 2) == 0));
            let emptied: Vec<Effect> = (0..4).map(|part| nul(1 + part * 2)).collect();
            (null(0) || lopsided).then(|| with(invalid(EINVAL, 22), &emptied)).flatten()
        }
        // ── Failures answered quietly, with the errno measured ──
        "_unlink" | "_wunlink" | "remove" | "_wremove" | "_rmdir" | "_wrmdir" | "_mkdir" | "_wmkdir" if null(0) => {
            quiet(ENOENT, MINUS_ONE)
        }
        "rename" | "_wrename" if null(0) || null(1) => quiet(ENOENT, MINUS_ONE),
        "_lseek" | "_lseeki64" if !(0..=2).contains(&int(2)) => quiet(EINVAL, MINUS_ONE),
        "_putenv" | "_wputenv" => {
            let equals = text(memory, 0).iter().position(|&unit| unit == u16::from(b'='));
            matches!(equals, None | Some(0)).then(|| quiet(EINVAL, MINUS_ONE)).flatten()
        }
        // (No access mode: read, write and both are 0, 1 and 2.)
        "_open" | "_wopen" if arg(1) & 3 == 3 => invalid(EINVAL, MINUS_ONE),
        "_searchenv" | "_wsearchenv" if null(0) || null(2) => with(invalid(EINVAL, 0), &[nul(2)]),
        "_searchenv_s" | "_wsearchenv_s" => {
            if null(2) || arg(3) == 0 {
                return invalid(EINVAL, 22);
            }
            null(0).then(|| with(invalid(EINVAL, 22), &[nul(2)])).flatten()
        }
        // ── The environment ──
        "_putenv_s" | "_wputenv_s" if null(0) || null(1) => invalid(EINVAL, 22),
        "getenv" | "_wgetenv" if null(0) => invalid(EINVAL, 0),
        "getenv_s" | "_wgetenv_s" => {
            if null(0) {
                return invalid(EINVAL, 22);
            }
            (null(1) != (arg(2) == 0)).then(|| with(invalid(EINVAL, 22), &[ZeroPointer(0)])).flatten()
        }
        "_dupenv_s" | "_wdupenv_s" => {
            if null(0) {
                return invalid(EINVAL, 22);
            }
            null(2).then(|| with(invalid(EINVAL, 22), &[ZeroPointer(0), ZeroPointer(1)])).flatten()
        }
        // ── Time ──
        "_gmtime64" | "_gmtime32" | "_localtime64" | "_localtime32" | "_ctime64" | "_ctime32" | "asctime" | "_strtime"
        | "_strdate" | "_wstrdate" | "_ftime64"
            if null(0) =>
        {
            invalid(EINVAL, 0)
        }
        "_mktime64" | "_mkgmtime64" | "_mktime32" if null(0) => invalid(EINVAL, MINUS_ONE),
        "_gmtime64_s" | "_gmtime32_s" | "_localtime64_s" | "_localtime32_s" => {
            if null(0) {
                return invalid(EINVAL, 22);
            }
            // (A `struct tm` of -1s.)
            null(1).then(|| with(invalid(EINVAL, 22), &[Fill(0, 36, 0xFF)])).flatten()
        }
        "strftime" | "wcsftime" => {
            if null(0) || arg(1) == 0 {
                return invalid(EINVAL, 0);
            }
            (null(2) || null(3)).then(|| with(invalid(EINVAL, 0), &[nul(0)])).flatten()
        }
        "_strtime_s" | "_strdate_s" | "_wstrtime_s" | "_wstrdate_s" if null(0) || arg(1) == 0 => invalid(EINVAL, 22),
        "_get_timezone" | "_get_daylight" | "_get_dstbias" if null(0) => invalid(EINVAL, 22),
        // (The handler runs and errno stays.)
        "_get_errno" | "_get_doserrno" if null(0) => Some(Refusal { errno: None, handler: true, after: false, ret: 22, effects: Vec::new() }),
        // ── Processes, memory, locales ──
        "_beginthreadex" if null(2) => invalid(EINVAL, 0),
        "_spawnv" | "_wspawnv" | "_execv" | "_wexecv" => {
            let (file, list) = if name.contains("spawn") { (1, 2) } else { (0, 1) };
            let first = if null(list) { 0 } else { memory.read_ptr_at(arg(list)).unwrap_or(0) };
            (null(file) || null(list) || first == 0 || text(memory,file).is_empty()).then(|| invalid(EINVAL, MINUS_ONE)).flatten()
        }
        "_msize" if null(0) => invalid(EINVAL, MINUS_ONE),
        "_aligned_malloc" if !arg(1).is_power_of_two() => invalid(EINVAL, 0),
        "_aligned_realloc" if !arg(2).is_power_of_two() => invalid(EINVAL, 0),
        "_set_new_mode" if !matches!(int(0), 0 | 1) => invalid(EINVAL, MINUS_ONE),
        "setlocale" | "_wsetlocale" if !(0..=5).contains(&int(0)) => invalid(EINVAL, 0),
        "_configthreadlocale" if !(-1..=2).contains(&int(0)) => invalid(EINVAL, MINUS_ONE),
        "_configure_narrow_argv" | "_configure_wide_argv" if !(0..=2).contains(&int(0)) => invalid(EINVAL, 22),
        _ => None,
    }
}

/// `refusal` done: what it writes, errno and the handler in the order
/// Windows has them, and the answer.
pub(super) fn refuse(ctx: &ApiContext, memory: &mut dyn GuestMemory, refusal: &Refusal, a: &[u64]) -> u64 {
    let size = memory.ptr_size();
    for effect in &refusal.effects {
        let at = |i: &usize| a.get(*i).copied().unwrap_or(0) & if size == 8 { u64::MAX } else { 0xFFFF_FFFF };
        match effect {
            Effect::Nul(i) if at(i) != 0 => drop(memory.write_bytes_at(at(i), &[0])),
            Effect::WideNul(i) if at(i) != 0 => drop(memory.write_bytes_at(at(i), &[0, 0])),
            Effect::Put32(i, value) if at(i) != 0 => drop(memory.write_u32_at(at(i), *value)),
            Effect::ZeroPointer(i) if at(i) != 0 => drop(memory.write_ptr_at(at(i), 0)),
            Effect::Fill(i, count, byte) if at(i) != 0 => drop(memory.write_bytes_at(at(i), &vec![*byte; *count])),
            Effect::ZeroDouble => memory.set_xmm0(0),
            _ => {}
        }
    }
    match (refusal.errno, refusal.handler, refusal.after) {
        (Some(errno), true, false) => invalid::parameter(ctx, memory, errno),
        (Some(errno), true, true) => invalid::parameter_first(ctx, memory, errno),
        (Some(errno), false, _) => set_errno(ctx, memory, errno),
        (None, true, _) => invalid::report(ctx, memory),
        (None, false, _) => {}
    }
    refusal.ret
}
