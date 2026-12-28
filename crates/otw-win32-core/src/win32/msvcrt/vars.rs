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

/// Set in the context when the program's own import table names one of
/// the blocks [`fill_imported`] fills in.
pub const IMPORTED_BLOCKS: &str = "__msvcrt_imported_blocks";

/// Whether `name` is data the loader leaves room for and the runtime
/// fills in at the program's first call (`data_import`'s `Zeroed`).
pub fn fills_at_first_call(name: &str) -> bool {
    matches!(super::data_import(name), Some(crate::kernel::syscall::DataImport::Zeroed { .. }))
}

/// At the program's first call into MSVCRT: the data its import table
/// names, which the loader left room for, is filled in and from then on
/// the runtime's own (#2328): `_osver`, `_winver` and their kin, the
/// `_mbctype` table that `_setmbcp` changes, and the vtables of the C++
/// classes (#2327). Until then a program that reads them finds zeroes;
/// its start-up calls into the runtime before its own code runs.
pub(crate) fn fill_imported(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !ctx.builtin.contains_key(IMPORTED_BLOCKS) || !ucrt::first_time(ctx, IMPORTED_BLOCKS) {
        return;
    }
    let block = |name: &str| ctx.builtin.get(&format!("__variable_{name}")).copied();
    for name in ["_osver", "_winver", "_winmajor", "_winminor", "_osplatform"] {
        if let (Some(at), Some(value)) = (block(name), version(ctx, name)) {
            let _ = memory.write_u32(at, value);
            ctx.shared.borrow_mut().ucrt.native.insert(format!("MSVCRT.dll!{name}"), at);
        }
    }
    if let Some(at) = block("_mbctype") {
        ucrt::adopt_mbctype(ctx, memory, at);
    }
    if let Some(at) = block("__pioinfo") {
        ucrt::adopt_pioinfo(ctx, memory, at);
    }
    if let Some(at) = block("__badioinfo") {
        ucrt::msvcrt_badioinfo(ctx, memory, Some(at));
    }
    for name in ucrt::crtdata::NAMES {
        if let Some(at) = block(name) {
            ucrt::crtdata::adopt(ctx, memory, name, at);
        }
    }
    let mut adopted = None;
    for class in ["exception", "bad_cast", "bad_typeid", "__non_rtti_object"] {
        let name = format!("??_7{class}@@6B@");
        if let (Some(at), Some(class)) = (block(&name), ucrt::exported_vtable(&name)) {
            ucrt::adopt_vtable(ctx, memory, class, at);
            adopted = Some(class);
        }
    }
    // Filled in once each is in its place: they refer to each other.
    if let Some(class) = adopted {
        ucrt::class_vtable(ctx, memory, class);
    }
}

/// The address of one of these variables; `None` for another name.
pub(super) fn variable(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    if name == "_mbctype" {
        return Some(ucrt::mbctype(ctx, memory));
    }
    // The table of descriptors (#2329).
    match name {
        "__pioinfo" => return Some(ucrt::msvcrt_pioinfo(ctx, memory)),
        "__badioinfo" => return Some(ucrt::msvcrt_badioinfo(ctx, memory, None)),
        // The streams, the zone, the tables and the locale (#2256).
        _ if ucrt::crtdata::size(name).is_some() => return ucrt::crtdata::address(ctx, memory, name),
        _ => {}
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

/// The variable whose address 32-bit MSVCRT's function `name` gives
/// (`__p__iob`, `__p__osver`...).
fn pointed(name: &str) -> Option<&'static str> {
    Some(match name {
        "__p__osver" => "_osver",
        "__p__winver" => "_winver",
        "__p__winmajor" => "_winmajor",
        "__p__winminor" => "_winminor",
        "__p__mbctype" => "_mbctype",
        "__p__iob" => "_iob",
        "__p__tzname" => "_tzname",
        "__p__pctype" => "_pctype",
        "__p__pwctype" => "_pwctype",
        "__p__mbcasemap" => "_mbcasemap",
        "__p__fileinfo" => "_fileinfo",
        "__p__amblksiz" => "_amblksiz",
        _ => return None,
    })
}

/// What `name`, one of [`pointed`]'s functions, answers.
pub(super) fn point(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    match pointed(name)? {
        "_amblksiz" => ucrt::crtdata::address(ctx, memory, "_amblksiz"),
        exported => variable(ctx, memory, exported),
    }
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
