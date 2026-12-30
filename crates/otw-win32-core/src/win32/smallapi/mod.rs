//! Small documented functions programs import that OTW lacked (#1941):
//! queries answered from what OTW already keeps, setters that keep a
//! value, string and path helpers, A forms of W functions (and back),
//! thin wrappers over functions OTW has. One file per DLL family; where
//! the documentation leaves an answer open (sizes, truncation, return
//! values), it is the one Windows gave `api1941.c` (run 51597977108,
//! Windows Server 2025, x86 and x64; testdata/api1941-windows.txt).
//!
//! Asked by name from any DLL, as `modern` is (most of these live in two
//! DLLs: SHLWAPI's string functions in KernelBase too, KERNEL32's in the
//! API sets), after everything else in the chain: only names nothing
//! else serves are here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{unicode, ApiContext, ApiOutcome, GuestMemory},
};

mod advapi32;
mod kernel32;
mod kernel32_search;
mod kernel32_state;
mod shell32;
mod shell_more;
mod shlwapi_compact;
mod shlwapi_relative;
mod shlwapi_indirect;
mod shlwapi_misc;
mod shlwapi_path;
mod shlwapi_size;
mod shlwapi_size_ex;
mod shlwapi_str;
mod shlwapi_fmt;
mod user32;
mod userenv;
mod shlwapi_find;
pub(in crate::win32) mod ntdll_image;
mod user32_info;
mod gdi32_state;
mod kernel32_thread;
mod kernel32_conf;
mod kernel32_update;
mod kernel32_fold;
mod kernel32_barrier;
mod kernel32_comm;
mod kernel32_apc;
mod kernel32_compare;
mod kernel32_watch;
mod kernel32_dosdev;
mod kernel32_label;
mod kernel32_mui;
mod peresources;
mod gdi32_shapes;
mod gdi32_dc;
mod gdi32_font;
mod gdi32_icm;
mod gdi32_kmt;
mod mscms;
mod mscms_open;
mod mfplat;
mod hid;
mod user32_state;
mod user32_more;
mod user32_monitor;
mod user32_lookup;
mod user32_hotkey;
pub use user32_hotkey::hot_key;
#[cfg(test)]
#[path = "user32_lookup_tests.rs"]
mod user32_lookup_tests;
#[cfg(test)]
#[path = "gui2261_edge_tests.rs"]
mod gui2261_edge_tests;
#[cfg(test)]
#[path = "shlwapi_high_tests.rs"]
mod shlwapi_high_tests;
#[cfg(test)]
#[path = "shlwapi_misc_high_tests.rs"]
mod shlwapi_misc_high_tests;
#[cfg(test)]
#[path = "user32_high_tests.rs"]
mod user32_high_tests;
#[cfg(test)]
#[path = "kernel32_state_high_tests.rs"]
mod kernel32_state_high_tests;
#[cfg(test)]
#[path = "shell32_high_tests.rs"]
mod shell32_high_tests;
#[cfg(test)]
mod advapi32_high_tests;

pub(in crate::win32) use kernel32::is_token;
pub use kernel32_watch::refused as write_watch_refused;
pub use kernel32_state::{dll_directory, inherit_dll_directory, set_dll_directory, set_thread_error_mode};

/// The stack arguments of a function here (`None`: not one of them).
pub fn arg_count(name: &str) -> Option<usize> {
    kernel32::arg_count(name)
        .or_else(|| kernel32_search::arg_count(name))
        .or_else(|| kernel32_state::arg_count(name))
        .or_else(|| shlwapi_str::arg_count(name))
        .or_else(|| shlwapi_size::arg_count(name))
        .or_else(|| shlwapi_path::arg_count(name))
        .or_else(|| shlwapi_compact::arg_count(name))
        .or_else(|| shlwapi_relative::arg_count(name))
        .or_else(|| shlwapi_indirect::arg_count(name))
        .or_else(|| shlwapi_size_ex::arg_count(name))
        .or_else(|| shlwapi_misc::arg_count(name))
        .or_else(|| user32::arg_count(name))
        .or_else(|| shell32::arg_count(name))
        .or_else(|| shell_more::arg_count(name))
        .or_else(|| advapi32::arg_count(name))
        .or_else(|| userenv::arg_count(name))
        // What a run of the conformance tests found missing (#2229).
        .or_else(|| conformance_arg_count(name))
}

/// [`arg_count`] of the functions #2229 added.
fn conformance_arg_count(name: &str) -> Option<usize> {
    shlwapi_find::arg_count(name)
        .or_else(|| ntdll_image::arg_count(name))
        .or_else(|| user32_info::arg_count(name))
        .or_else(|| gdi32_state::arg_count(name))
        .or_else(|| kernel32_thread::arg_count(name))
        .or_else(|| kernel32_conf::arg_count(name))
        .or_else(|| kernel32_update::arg_count(name))
        .or_else(|| kernel32_fold::arg_count(name))
        .or_else(|| kernel32_barrier::arg_count(name))
        .or_else(|| kernel32_comm::arg_count(name))
        .or_else(|| kernel32_apc::arg_count(name))
        .or_else(|| kernel32_compare::arg_count(name))
        .or_else(|| kernel32_watch::arg_count(name))
        .or_else(|| kernel32_dosdev::arg_count(name))
        .or_else(|| kernel32_label::arg_count(name))
        .or_else(|| kernel32_mui::arg_count(name))
        // And of user32's and gdi32's tests (#2261).
        .or_else(|| gdi32_shapes::arg_count(name))
        .or_else(|| gdi32_dc::arg_count(name))
        .or_else(|| gdi32_font::arg_count(name))
        .or_else(|| gdi32_icm::arg_count(name))
        .or_else(|| user32_state::arg_count(name))
        .or_else(|| user32_more::arg_count(name))
        .or_else(|| user32_monitor::arg_count(name))
        .or_else(|| user32_lookup::arg_count(name))
        // The display's colour profile (#2310).
        .or_else(|| mscms::arg_count(name))
        .or_else(|| mscms_open::arg_count(name))
        // The adapter by its LUID, as OBS Studio asks (#2696).
        .or_else(|| gdi32_kmt::arg_count(name))
        // Media Foundation's start and stop (#2799).
        .or_else(|| mfplat::arg_count(name))
        // HID.DLL without a device (#2946).
        .or_else(|| hid::arg_count(name))
}

/// [`dispatch`] of the functions #2229 added.
fn conformance_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    shlwapi_find::call(ctx, memory, name, args)
        .or_else(|| ntdll_image::call(ctx, memory, name, args))
        .or_else(|| user32_info::call(ctx, memory, name, args))
        .or_else(|| gdi32_state::call(ctx, memory, name, args))
        .or_else(|| kernel32_thread::call(ctx, memory, name, args))
        .or_else(|| kernel32_conf::call(ctx, memory, name, args))
        .or_else(|| kernel32_update::call(ctx, memory, name, args))
        .or_else(|| kernel32_fold::call(ctx, memory, name, args))
        .or_else(|| kernel32_barrier::call(ctx, memory, name, args))
        .or_else(|| kernel32_comm::call(ctx, memory, name, args))
        .or_else(|| kernel32_apc::call(ctx, memory, name, args))
        .or_else(|| kernel32_compare::call(ctx, memory, name, args))
        .or_else(|| kernel32_watch::call(ctx, memory, name, args))
        .or_else(|| kernel32_dosdev::call(ctx, memory, name, args))
        .or_else(|| kernel32_label::call(ctx, memory, name, args))
        .or_else(|| kernel32_mui::call(ctx, memory, name, args))
        .or_else(|| gdi32_shapes::call(ctx, memory, name, args))
        .or_else(|| gdi32_dc::call(ctx, memory, name, args))
        .or_else(|| gdi32_font::call(ctx, memory, name, args))
        .or_else(|| gdi32_icm::call(ctx, memory, name, args))
        .or_else(|| user32_state::call(ctx, memory, name, args))
        .or_else(|| user32_more::call(ctx, memory, name, args))
        .or_else(|| user32_monitor::call(ctx, memory, name, args))
        .or_else(|| user32_lookup::call(ctx, memory, name, args))
        .or_else(|| mscms::call(ctx, memory, name, args))
        .or_else(|| mscms_open::call(ctx, memory, name, args, &whole_all(ctx, args)))
        .or_else(|| gdi32_kmt::call(ctx, memory, name, args))
        .or_else(|| mfplat::call(name, args))
}

/// SHLWAPI's exports by ordinal only, or imported so, that are here.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("shlwapi.dll") {
        return None;
    }
    shlwapi_misc::ordinal_name(ordinal)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // (Its own outcome: an access violation is raised from the call.)
    if let Some(outcome) = hid::dispatch(ctx, memory, name, args) {
        return Some(outcome);
    }
    let value = kernel32::call(ctx, memory, name, args)
        .or_else(|| kernel32_search::call(ctx, memory, name, args))
        .or_else(|| kernel32_state::call(ctx, memory, name, args))
        .or_else(|| shlwapi_str::call(ctx, memory, name, args))
        .or_else(|| shlwapi_size::call(ctx, memory, name, args))
        .or_else(|| shlwapi_path::call(ctx, memory, name, args))
        .or_else(|| shlwapi_compact::call(ctx, memory, name, args))
        .or_else(|| shlwapi_relative::call(ctx, memory, name, args))
        .or_else(|| shlwapi_indirect::call(ctx, memory, name, args))
        .or_else(|| shlwapi_size_ex::call(ctx, memory, name, args))
        .or_else(|| shlwapi_misc::call(ctx, memory, name, args))
        .or_else(|| user32::call(ctx, memory, name, args))
        .or_else(|| shell32::call(ctx, memory, name, args))
        .or_else(|| shell_more::call(ctx, memory, name, args))
        .or_else(|| advapi32::call(ctx, memory, name, args))
        .or_else(|| userenv::call(ctx, memory, name, args))
        .or_else(|| conformance_call(ctx, memory, name, args))?;
    // (The C-calling-convention ones: the caller takes the arguments off.)
    let taken = if shlwapi_str::is_cdecl(name) { 0 } else { count };
    Some(ApiOutcome::new(value, taken))
}

// ── Shared helpers ──────────────────────────────────────────────────────

/// OTW's own call of `dll!name` (paths in UTF-8 for an A function).
fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    let import = ImportName::ByName(name.into());
    crate::win32::dispatch_with_memory(ctx, memory, dll, &import, args, 0).or_else(|| native(ctx, memory, dll, &import, args)).map_or(0, |o| o.value)
}

/// [`forward`] of `wide`, a 64-bit program's arguments whole, as the
/// function forwarded to finds them (`x64::whole_arg`): a program's
/// pointers above 4 GiB were handed on as their low halves (#2028).
fn forward_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, wide: &[u64]) -> u32 {
    let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
    let import = ImportName::ByName(name.into());
    crate::win32::x64::as_call(ctx, wide, || crate::win32::dispatch_forwarded(ctx, memory, dll, &import, &narrow, 0))
        .or_else(|| {
            if memory.ptr_size() == 8 {
                crate::win32::x64::call(ctx, memory, dll, &import, &crate::kernel::syscall::Args::new(wide.to_vec(), true), 0)
            } else {
                native(ctx, memory, dll, &import, &narrow)
            }
        })
        .map_or(0, |o| o.value)
}

/// The call's arguments whole (`x64::whole_args`).
fn whole_all(ctx: &ApiContext, args: &[u32]) -> Vec<u64> {
    crate::win32::x64::whole_args(ctx, args)
}

/// A function of the NT layer's (`nt`: GetUserDefaultLocaleName,
/// GetDpiForSystem, ...), which the two dispatchers above do not reach:
/// called as the process's program calls it.
fn native(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, import: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
    if memory.ptr_size() == 8 {
        let wide = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(ctx, memory, dll, import, &wide, 0)
    } else {
        let ImportName::ByName(name) = import else { return None };
        crate::win32::x86::call(ctx, memory, dll, name, args)
    }
}

/// `dll!name` called with the program's own arguments (an A function's
/// text in the code page, as the program's call had it).
fn forward(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    let import = ImportName::ByName(name.into());
    crate::win32::dispatch_forwarded(ctx, memory, dll, &import, args, 0).or_else(|| native(ctx, memory, dll, &import, args)).map_or(0, |o| o.value)
}

/// [`api`] as a call of OTW's own whose arguments are `own`, whole: the
/// handler takes a 64-bit program's pointers among them whole
/// (`x64::whole_arg`), the narrow ones are their low halves (#2028).
fn api_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, own: &[u64]) -> u32 {
    let narrow: Vec<u32> = own.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, own, || api(ctx, memory, dll, name, &narrow))
}

/// [`forward`] with the whole arguments `own` ([`api_whole`]).
fn forward_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, own: &[u64]) -> u32 {
    let narrow: Vec<u32> = own.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, own, || forward(ctx, memory, dll, name, &narrow))
}

/// Argument `index` of the program's call whole (`x64::whole_arg`).
fn whole(ctx: &ApiContext, args: &[u32], index: usize) -> u64 {
    crate::win32::x64::whole_arg(ctx, args, index)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// A program's text at `va`: UTF-16 for a W function, else the code
/// page's bytes, a unit each (OTW's code page has one byte a character),
/// at a whole address (a 64-bit program's may be above 4 GiB, #2080).
fn read_text_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide {
        return unicode::read_wstr_at(memory, va);
    }
    crate::win32::read_cstr_at(memory, va).iter().map(|&b| unicode::cp_unit(unicode::ACP, b)).collect()
}

/// `units` written at `va` as a W (or A) function writes text, with its
/// terminator when `nul`.
fn write_text(memory: &mut dyn GuestMemory, va: u32, units: &[u16], wide: bool, nul: bool) {
    write_text_at(memory, va.into(), units, wide, nul);
}

/// [`write_text`] at a whole address (#2080).
fn write_text_at(memory: &mut dyn GuestMemory, va: u64, units: &[u16], wide: bool, nul: bool) {
    if wide {
        unicode::write_wide_at(memory, va, units, nul);
    } else {
        let mut bytes = unicode::wide_to_cp(unicode::ACP, units);
        if nul {
            bytes.push(0);
        }
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

/// A character's size in a W (or A) function's text.
fn unit(wide: bool) -> u32 {
    if wide {
        2
    } else {
        1
    }
}

/// Whether `name` is a W function (its last letter).
fn is_wide(name: &str) -> bool {
    name.ends_with('W')
}

/// Scratch memory of OTW's for a call it makes: `bytes` long, zeroed.
fn scratch(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: usize) -> u32 {
    let va = ctx.shared.borrow_mut().heap.alloc(bytes.max(8) as u32).unwrap_or(0);
    let _ = memory.fill_bytes(va, 0, bytes.max(8));
    va
}

/// `units` and their terminator in scratch memory (NULL stays NULL: the
/// caller passes 0 for an absent string).
fn scratch_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16], room: usize) -> u32 {
    let va = scratch(ctx, memory, (units.len().max(room) + 1) * 2);
    unicode::write_wide(memory, va, units, true);
    va
}

fn release(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// An A function's string argument as UTF-16 in scratch memory, for the W
/// function it becomes: NULL and an atom (below 0x10000) passed as they
/// are. The scratch has room for `room` characters. `va` whole: a 64-bit
/// program's may be above 4 GiB with a low half below 0x10000, which is
/// no atom (#2028).
fn wide_arg_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, room: usize) -> u32 {
    if va < 0x10000 {
        return va as u32;
    }
    let units = read_text_at(memory, va, false);
    scratch_wide(ctx, memory, &units, room)
}

/// [`release`] for what [`wide_arg_at`] made (`original` the whole
/// argument).
fn release_arg_at(ctx: &ApiContext, original: u64, made: u32) {
    if u64::from(made) != original {
        release(ctx, made);
    }
}

#[cfg(test)]
mod testing;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
