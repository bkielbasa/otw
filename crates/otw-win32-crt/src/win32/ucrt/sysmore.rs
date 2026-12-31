//! What the runtime asks the system for (#2256, #2257), as documented
//! and as Windows answered `crt2256.c` (testdata/crt2256-windows.txt):
//!
//! - `_sleep(milliseconds)`, `_beep(frequency, milliseconds)` and
//!   `_seterrormode(mode)` are Sleep, Beep and SetErrorMode.
//! - `_getdiskfree(drive, &space)`, 0 the current drive: clusters in all
//!   and free, sectors in a cluster, bytes in a sector; else the system's
//!   error. A drive past Z: is ERROR_INVALID_PARAMETER, with EINVAL
//!   through the handler.
//! - `_heapchk()` is _HEAPOK (-2).
//! - `_set_purecall_handler(function)` answers the one before;
//!   `_purecall`, which a call of a pure virtual function comes to, calls
//!   it before the program ends.
//! - `_assert(message, file, line)`, which MinGW programs call, ends the
//!   program as `_wassert` does. `__p__mbctype` and `__p__mbcasemap` are
//!   the addresses of the variables.
//! - MSVCRT's `_get_osver(&value)`, `_get_winver`, `_get_winmajor`,
//!   `_get_winminor` and `_get_osplatform` read its variables; NULL is
//!   EINVAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_INVALID_PARAMETER: u64 = 87;
const HEAPOK: i32 = -2;
/// Where the handler `_set_purecall_handler` set is kept.
pub(super) const PURECALL: &str = "purecall handler";

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_heapchk" | "_get_purecall_handler" | "__p__mbctype" | "__p__mbcasemap" => 0,
        "_set_purecall_handler" => 1,
        "_assert" => 3,
        "_sleep" | "_seterrormode" => 1,
        "_beep" | "_getdiskfree" => 2,
        "_get_osver" | "_get_winver" | "_get_winmajor" | "_get_winminor" | "_get_osplatform" => 1,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let system = |memory: &mut dyn GuestMemory, function: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(function.into()), args, 0)
            .map(|outcome| ApiOutcome { arg_count: count, ..outcome })
    };
    match name {
        "_heapchk" => ok(u64::from(HEAPOK as u32)),
        "_get_purecall_handler" => ok(cxx_classes::exchange(ctx, memory, PURECALL, None)),
        "_set_purecall_handler" => ok(cxx_classes::exchange(ctx, memory, PURECALL, Some(arg(0)))),
        "__p__mbctype" => ok(mbcs::mbctype(ctx, memory).into()),
        "__p__mbcasemap" => ok(crtdata::address(ctx, memory, "_mbcasemap").map_or(0, u64::from)),
        "_assert" => {
            let [message, file] = [arg(0), arg(1)].map(|at| String::from_utf8_lossy(&cstr(memory, at)).into_owned());
            eprintln!("[ucrt] assertion failed: {message} ({file}:{})", arg(2) as u32);
            Some(ApiOutcome { value: 3, wide: None, arg_count: count, exit_code: Some(3) })
        }
        "_sleep" => system(memory, "Sleep", &[arg(0) as u32]),
        "_beep" => system(memory, "Beep", &[arg(0) as u32, arg(1) as u32]),
        "_seterrormode" => system(memory, "SetErrorMode", &[arg(0) as u32]),
        "_getdiskfree" => {
            let drive = arg(0) as u32;
            if arg(1) == 0 || drive > 26 {
                invalid::parameter(ctx, memory, EINVAL);
                return ok(ERROR_INVALID_PARAMETER);
            }
            let block = scratch(ctx, 32);
            let root = block + 16;
            if drive != 0 {
                let _ = memory.write_bytes(root, &[b'A' + (drive - 1) as u8, b':', b'\\', 0]);
            }
            // (sectors in a cluster, bytes in a sector, free, all)
            let args = [if drive == 0 { 0 } else { root }, block, block + 4, block + 8, block + 12];
            let done = win32(ctx, memory, "KERNEL32.dll", "GetDiskFreeSpaceA", &args) != 0;
            let words = [block + 12, block + 8, block, block + 4].map(|at| memory.read_u32(at).unwrap_or(0));
            release_scratch(ctx, block);
            if !done {
                return ok(win32(ctx, memory, "KERNEL32.dll", "GetLastError", &[]).into());
            }
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(0)
        }
        _ => {
            if arg(0) == 0 {
                return ok(EINVAL.into());
            }
            let v = crate::win32::unicode::compat_version(ctx);
            let value = match name {
                "_get_osver" => v.build,
                "_get_winver" => v.major << 8 | v.minor,
                "_get_winmajor" => v.major,
                "_get_winminor" => v.minor,
                _ => v.platform,
            };
            let _ = memory.write_bytes_at(arg(0), &value.to_le_bytes());
            ok(0)
        }
    }
}
