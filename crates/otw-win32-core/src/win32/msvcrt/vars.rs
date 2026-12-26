//! More of the variables MSVCRT.DLL exports, and the functions that read
//! them (#2256), as Windows answered `conf2256.c`
//! (testdata/conf2256-windows-x64.txt and -x86, `data`):
//!
//! - `_osver` is the system's build number, `_winver` its version as
//!   major << 8 | minor, `_winmajor` and `_winminor` the two parts and
//!   `_osplatform` 2 (VER_PLATFORM_WIN32_NT): what GetVersionEx says
//!   (0x23F0, 0x602, 6, 2 and 2 for a program with no manifest).
//! - `_mbctype` is the table of 257 bytes `_setmbcp` fills (`ucrt::mbcs`).
//! - `_environ` points at the list of the environment's strings in a
//!   64-bit program too; `_get_environ(&list)` and `_get_wenviron` give
//!   what `_environ` and `_wenviron` hold, 0, or EINVAL for a NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::memory::GuestMemory,
    win32::{ucrt, ApiContext, GuestMemoryAt},
};

const EINVAL: u64 = 22;

/// The value of one of the version variables.
fn version(ctx: &ApiContext, name: &str) -> Option<u32> {
    let v = crate::win32::unicode::compat_version(ctx);
    Some(match name {
        "_osver" => v.build,
        "_winver" => v.major << 8 | v.minor,
        "_winmajor" => v.major,
        "_winminor" => v.minor,
        "_osplatform" => v.platform,
        _ => return None,
    })
}

/// The address of one of these variables; `None` for another name.
pub(super) fn variable(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    if name == "_mbctype" {
        return Some(ucrt::mbctype(ctx, memory));
    }
    // The vtables of the C++ classes (#2327).
    if let Some(class) = ucrt::exported_vtable(name) {
        return Some(ucrt::class_vtable(ctx, memory, class) as u32);
    }
    if memory.ptr_size() == 8 && matches!(name, "_environ" | "_wenviron") {
        // The variable the program imports, which its start-up fills in
        // (`msvcrt64`), else the runtime's own.
        if let Some(&at) = ctx.builtin.get(&format!("__variable_{name}")) {
            return Some(at);
        }
        let function = if name == "_wenviron" { "__p__wenviron" } else { "__p__environ" };
        return ucrt::call(ctx, memory, function, &[]).and_then(|o| o.wide).map(|at| at as u32).filter(|at| *at != 0);
    }
    let value = version(ctx, name)?;
    let key = format!("MSVCRT.dll!{name}");
    if let Some(&at) = ctx.shared.borrow().ucrt.native.get(&key) {
        return Some(at);
    }
    let at = ctx.shared.borrow_mut().bump_alloc(4);
    memory.write_u32(at, value)?;
    ctx.shared.borrow_mut().ucrt.native.insert(key, at);
    Some(at)
}

/// `_get_environ(&list)` and `_get_wenviron(&list)`.
pub(crate) fn get_environ(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, out: u64) -> u64 {
    if out == 0 {
        return EINVAL;
    }
    let exported = if name == "_get_wenviron" { "_wenviron" } else { "_environ" };
    let list = super::variable(ctx, memory, exported).and_then(|at| memory.read_ptr(at)).unwrap_or(0);
    let _ = memory.write_ptr_at(out, list);
    0
}
