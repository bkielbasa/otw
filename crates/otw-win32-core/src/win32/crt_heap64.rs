//! A 64-bit program's C heap calls take a short way to the C runtime
//! (#2196).
//!
//! Every call of a program first goes through what any call may need:
//! other processes' requests, handles revoked or given, standard handle
//! values, the thread's last error read from and written back to its
//! TEB, the sandbox, and then the list of OTW's parts that may have the
//! function. `malloc`, `free`, `calloc`, `realloc` and `_errno` need none
//! of it: they touch the heap and the thread's block of C variables, and
//! set no last error. The bare-metal kernel answers them without even
//! the process's lock (`lockless::heap_call`, #213); under the headless
//! runner they went the whole way, about 1.9 µs each. GIMP 3.2.8 makes
//! 8.3 million of them on its main thread while it starts (and 2.8
//! million more in its Script-Fu process): 16.1 s of its main thread's
//! start there, 3.4 s this way (0.4 µs each, `OTW_STATS=1`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::memory::{ApiOutcome, GuestMemory};
use crate::kernel::syscall::Args;
use crate::win32::ApiContext;

/// Whether `dll!name`, imported by a 64-bit program, is one of them: the
/// universal C runtime's, by its own name or an API set's.
pub fn serves(dll: &str, name: &str) -> bool {
    matches!(name, "malloc" | "free" | "calloc" | "realloc" | "_errno") && universal_crt(dll)
}

/// What a C++ stream reading numbers calls besides (#2981: PrusaSlicer's
/// profiles): they look at the locale and the text, and set errno at most.
/// None waits for the locale lock on Windows either (`loclock2981.c`).
fn reads_text(name: &str) -> bool {
    matches!(name, "localeconv" | "strtod" | "tolower" | "toupper" | "isspace" | "isdigit" | "isalpha" | "isalnum")
}

pub(super) fn universal_crt(dll: &str) -> bool {
    dll.get(..15).is_some_and(|start| start.eq_ignore_ascii_case("api-ms-win-crt-")) || dll.eq_ignore_ascii_case("ucrtbase.dll")
}

/// The call's answer, or None for any other call (which goes the usual
/// way; nothing was done).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &Args) -> Option<ApiOutcome> {
    if !args.x64() {
        return None;
    }
    let name = name.as_str().filter(|name| serves(dll, name) || (reads_text(name) && universal_crt(dll)))?;
    // (strtod(NULL): the invalid parameter handler, the usual way.)
    if name == "strtod" && args.all_wide().first().is_none_or(|&text| text == 0) {
        return None;
    }
    // (Each thread has its own errno.)
    ctx.shared.borrow_mut().current_thread = memory.current_thread();
    crate::win32::ucrt::call(ctx, memory, name, args.all_wide())
}
