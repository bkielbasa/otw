//! ADVAPI32's RegConnectRegistry, and the hive files: RegSaveKey(Ex),
//! RegLoadKey and RegUnLoadKey (#2162: GIMP 3's Python imports them), as
//! measured on Windows (`reg2162.c` `conn`, `save`, Server 2025, x64 and
//! x86, a process without the backup and restore privileges enabled, as
//! every program starts).
//!
//! * RegConnectRegistry(machine, root, &key): this machine (no name, the
//!   empty one, its name with or without `\\`) gives a handle of its own
//!   to HKEY_LOCAL_MACHINE, HKEY_USERS, HKEY_CURRENT_USER or
//!   HKEY_CLASSES_ROOT (not the root's own value; it opens what the root
//!   does and closes), and HKEY_CURRENT_CONFIG or HKEY_PERFORMANCE_DATA
//!   itself; any other key ERROR_INVALID_HANDLE. Another machine:
//!   ERROR_BAD_NETPATH, the key left alone (OTW reaches no other
//!   machine's registry, and says so at once where Windows looks for it
//!   first).
//! * RegSaveKey(key, file, attributes): no file ERROR_INVALID_PARAMETER,
//!   a file that is there ERROR_ALREADY_EXISTS; else the file is made,
//!   empty, and the call ERROR_PRIVILEGE_NOT_HELD (whatever the key).
//! * RegLoadKey(key, subkey, file): no subkey or no file
//!   ERROR_INVALID_PARAMETER, else ERROR_PRIVILEGE_NOT_HELD (a key or a
//!   file that is not there too); RegUnLoadKey ERROR_PRIVILEGE_NOT_HELD.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{read_cstr_at, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_FILE_EXISTS: u32 = 80;
const ERROR_BAD_NETPATH: u32 = 53;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;

const HKEY_CLASSES_ROOT: u32 = 0x8000_0000;
const HKEY_USERS: u32 = 0x8000_0003;
const HKEY_PERFORMANCE_DATA: u32 = 0x8000_0004;
const HKEY_CURRENT_CONFIG: u32 = 0x8000_0005;

pub(super) fn arg_count(base: &str) -> Option<usize> {
    Some(match base {
        "RegUnLoadKey" => 2,
        "RegConnectRegistry" | "RegSaveKey" | "RegLoadKey" => 3,
        "RegSaveKeyEx" => 4,
        _ => return None,
    })
}

/// Whether `machine` (as RegConnectRegistry takes it) is this one, named
/// `own`: no name, the empty one, or its name with or without `\\`, in
/// any case.
pub fn is_this_machine(machine: Option<&str>, own: &str) -> bool {
    match machine {
        None | Some("") => true,
        Some(name) => name.strip_prefix("\\\\").unwrap_or(name).eq_ignore_ascii_case(own),
    }
}

/// The function `name` of this module, answered: its status.
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], w: &dyn Fn(usize) -> u64) -> Option<ApiOutcome> {
    let wide = name.ends_with('W');
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W')).unwrap_or(name);
    let count = arg_count(base)?;
    let text = |memory: &mut dyn GuestMemory, at: u64| -> Option<String> {
        (at != 0).then(|| if wide { String::from_utf16_lossy(&unicode::read_wstr_at(memory, at)) } else { String::from_utf8_lossy(&read_cstr_at(memory, at)).into_owned() })
    };
    let status = match base {
        "RegConnectRegistry" => {
            let machine = text(memory, w(0));
            if !is_this_machine(machine.as_deref(), &crate::win32::netcfg::computer_name()) {
                ERROR_BAD_NETPATH
            } else {
                return Some(ApiOutcome::new(connect_here(ctx, memory, args, w), count));
            }
        }
        "RegSaveKey" | "RegSaveKeyEx" => match w(1) {
            0 => super::INVALID_PARAMETER,
            _ => make_empty_file(ctx, memory, name, args[1], w(1)).map_or_else(|code| code, |()| ERROR_PRIVILEGE_NOT_HELD),
        },
        "RegLoadKey" if w(1) == 0 || w(2) == 0 => super::INVALID_PARAMETER,
        _ => ERROR_PRIVILEGE_NOT_HELD,
    };
    Some(ApiOutcome::new(status, count))
}

/// RegConnectRegistry for this machine: HKEY_CURRENT_CONFIG and
/// HKEY_PERFORMANCE_DATA as they are, the other roots a handle of their
/// own (RegOpenKeyExW of the root and no subkey).
fn connect_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], w: &dyn Fn(usize) -> u64) -> u32 {
    let (root, out) = (args[1], w(2));
    match root {
        HKEY_CURRENT_CONFIG | HKEY_PERFORMANCE_DATA => {
            let _ = memory.write_ptr_at(out, u64::from(root));
            super::SUCCESS
        }
        HKEY_CLASSES_ROOT..=HKEY_USERS => {
            // (access: MAXIMUM_ALLOWED.)
            let open = [root, 0, 0, 0x0200_0000, args[2]];
            crate::win32::x64::with_whole(ctx, &[u64::from(root), 0, 0, 0x0200_0000, out], || super::dispatch(ctx, memory, "RegOpenKeyExW", &open))
                .map_or(super::BAD_HANDLE, |opened| opened.value)
        }
        _ => super::BAD_HANDLE,
    }
}

/// RegSaveKey's file, made empty as Windows makes it before it finds the
/// privilege missing (through CreateFile, CREATE_NEW: what the process
/// may write where); ERROR_ALREADY_EXISTS for a file that is there, the
/// error of the open for the rest.
fn make_empty_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, path: u32, whole: u64) -> Result<(), u32> {
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const CREATE_NEW: u32 = 1;
    let create = if name.ends_with('W') { "CreateFileW" } else { "CreateFileA" };
    let args = [path, GENERIC_WRITE, 0, 0, CREATE_NEW, 0, 0];
    let wide = [whole, u64::from(GENERIC_WRITE), 0, 0, u64::from(CREATE_NEW), 0, 0];
    let handle = crate::win32::x64::with_whole(ctx, &wide, || {
        crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &ImportName::ByName(create.into()), &args, 0)
    })
    .map_or(u32::MAX, |o| o.value);
    if handle == u32::MAX || handle == 0 {
        let code = ctx.shared.borrow().last_error;
        return Err(if code == ERROR_FILE_EXISTS { ERROR_ALREADY_EXISTS } else { code });
    }
    let _ = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("CloseHandle".into()), &[handle], 0);
    Ok(())
}

#[cfg(test)]
#[path = "connect_tests.rs"]
mod tests;
