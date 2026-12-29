//! Results that point into an argument's own buffer (#1904).
//!
//! The subsystem reads a 64-bit program's pointer through its low half: a
//! program linked without relocations above 4 GiB is mapped at its low
//! view too (`link_base::low_view`), and a reservation above 4 GiB has a low
//! window (`win32::vmem`). A string function that returns a pointer it
//! worked out from an argument (CharNextW's next character, StrChrW's
//! match, lstrcpyW's destination) therefore returns the address in the
//! alias, which the program cannot compare with or subtract from its own
//! pointer: the foobar2000 installer took `CharNextW(p) - p` for a length
//! about -4 GiB long. On Windows the result is the argument's own address
//! moved by the step, so the dispatch gives it back with the argument's
//! high half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::widen;

/// The argument whose buffer a function's result points into (or NULL).
pub(super) fn result_buffer(name: &str) -> Option<usize> {
    Some(match name {
        // (start, current): a character in [start, current].
        "CharPrevA" | "CharPrevW" => 1,
        // (code page, current, flags) and (code page, start, current, flags).
        "CharNextExA" => 1,
        "CharPrevExA" => 2,
        // USER32: the next character; the string itself (or a character
        // by value, which fits and stays as it is).
        "CharNextA" | "CharNextW" | "CharUpperA" | "CharUpperW" | "CharLowerA" | "CharLowerW"
        // KERNEL32: the destination.
        | "lstrcpyA" | "lstrcpyW" | "lstrcatA" | "lstrcatW" | "lstrcpynA" | "lstrcpynW" | "lstrcpy" | "lstrcat"
        | "lstrcpyn"
        // SHLWAPI: a character or a substring of the first string, or the
        // destination.
        | "StrChrA" | "StrChrW" | "StrChrIA" | "StrChrIW" | "StrChrNW" | "StrChrNIW" | "StrRChrA" | "StrRChrW"
        | "StrRChrIA" | "StrRChrIW" | "StrStrA" | "StrStrW" | "StrStrIA" | "StrStrIW" | "StrStrNW" | "StrStrNIW"
        | "StrRStrIA" | "StrRStrIW" | "StrPBrkA" | "StrPBrkW" | "StrCpyW" | "StrCpyNW" | "StrCatW" | "StrNCatA"
        | "StrNCatW" | "StrCatBuffA" | "StrCatBuffW"
        | "PathFindFileNameA" | "PathFindFileNameW" | "PathFindExtensionA" | "PathFindExtensionW" | "PathSkipRootA"
        | "PathSkipRootW" | "PathGetArgsA" | "PathGetArgsW" | "PathAddBackslashA" | "PathAddBackslashW"
        | "PathRemoveBackslashA" | "PathRemoveBackslashW" | "PathFindNextComponentA" | "PathFindNextComponentW"
        | "PathCombineA" | "PathCombineW" | "PathBuildRootA" | "PathBuildRootW"
        // The C runtime's (NTDLL's and MSVCRT's as well as the UCRT's).
        | "strchr" | "strrchr" | "wcschr" | "wcsrchr" | "strstr" | "wcsstr" | "strpbrk" | "wcspbrk" | "strcpy"
        | "wcscpy" | "strncpy" | "wcsncpy" | "strcat" | "wcscat" | "strncat" | "wcsncat" | "memchr" | "memcpy"
        | "memmove" | "memset" | "_strupr" | "_strlwr" | "_wcsupr" | "_wcslwr" | "_strrev" | "_wcsrev" | "_mbschr"
        | "_mbsrchr" | "_mbsstr" | "_mbsinc" | "_mbsdec" => 0,
        _ => return None,
    })
}

/// The whole result of a call of `name` with `args` that gave `value`:
/// a pointer into an argument above 4 GiB that came back as its low half
/// (or that half sign-extended) moves to the argument's own address. A
/// NULL, a result already whole, and every other function's are as given.
pub(super) fn whole_result(name: &str, args: &[u64], value: u64) -> u64 {
    let Some(index) = result_buffer(name) else { return value };
    let Some(&arg) = args.get(index) else { return value };
    let low = value as u32;
    let narrowed = value == u64::from(low) || value == widen(low);
    if arg <= u64::from(u32::MAX) || low == 0 || !narrowed {
        return value;
    }
    let step = i64::from(low.wrapping_sub(arg as u32) as i32);
    arg.wrapping_add(step as u64)
}

#[cfg(test)]
#[path = "derived_tests.rs"]
mod tests;
