//! USERENV's profile folders and environment blocks (#1941). As Windows
//! answered `api1941.c` (testdata/api1941-windows.txt): GetProfilesDirectory,
//! GetAllUsersProfileDirectory and GetDefaultUserProfileDirectory set the
//! size to the folder's length with its NUL; without a buffer, or with
//! one too small (it gets what fits and a NUL), FALSE and
//! ERROR_INSUFFICIENT_BUFFER. GetProfileType: a local profile (0) and the
//! last error 0.
//!
//! The folders are OTW's: the users' folder, the all-users folder its
//! processes have as ALLUSERSPROFILE, and the default user's below the
//! users' folder.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{security::profile, ApiContext, GuestMemory, GuestMemoryAt};

use super::{api, api_whole, is_wide, set_error, whole_all, write_text_at};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetProfileType" | "DestroyEnvironmentBlock" | "UnregisterGPNotification" => 1,
        "RegisterGPNotification" => 2,
        "GetProfilesDirectoryA" | "GetProfilesDirectoryW" | "GetAllUsersProfileDirectoryA" | "GetAllUsersProfileDirectoryW"
        | "GetDefaultUserProfileDirectoryA" | "GetDefaultUserProfileDirectoryW" => 2,
        "CreateEnvironmentBlock" => 3,
        _ => return None,
    })
}

/// The folder each of the three names.
fn folder(ctx: &ApiContext, name: &str) -> String {
    if name.starts_with("GetProfiles") {
        profile::USERS.to_string()
    } else if name.starts_with("GetAllUsers") {
        crate::win32::env::get(ctx, "ALLUSERSPROFILE").unwrap_or_else(|| profile::PROGRAM_DATA.to_string())
    } else {
        format!("{}\\Default", profile::USERS)
    }
}

/// The events processes registered with RegisterGPNotification: (process,
/// handle), once per registration.
static GP_EVENTS: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());

/// Whether `handle` is one of this process's open handles to an event,
/// mutex, semaphore, timer or other object of `sync`, or to one of `kobj`.
fn is_open(ctx: &ApiContext, handle: u32) -> bool {
    let me = ctx.shared.borrow().pid;
    crate::win32::sync::object_kind(ctx, handle).is_some() || crate::win32::kobj::with(|k| k.owns(me, handle))
}

/// RegisterGPNotification (`register`) or UnregisterGPNotification of
/// process `pid`'s `handle` in `events`, as Windows answered `gp2046.c`
/// (testdata/gp2046-windows.txt, the same on Server 2025 and 2022, 64-bit
/// and 32-bit): registering takes any open handle (an event, a mutex),
/// the same one again and for machine and user alike, each counted; a
/// null one is ERROR_INVALID_PARAMETER, one not open ERROR_INVALID_HANDLE.
/// Unregistering takes one registration of the handle away, closed since
/// or not; one with none left (never registered, null, not open) is
/// ERROR_FILE_NOT_FOUND.
fn gp_notification(events: &mut Vec<(u32, u32)>, pid: u32, register: bool, handle: u32, open: bool) -> Result<(), u32> {
    if register {
        if handle == 0 {
            return Err(87);
        }
        if !open {
            return Err(6);
        }
        events.push((pid, handle));
        return Ok(());
    }
    let at = events.iter().position(|&entry| entry == (pid, handle)).ok_or(2u32)?;
    events.remove(at);
    Ok(())
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    // The buffers and outs whole: a 64-bit program's may be above 4 GiB
    // (#2028).
    let a = whole_all(ctx, args);
    Some(match name {
        // (buffer, &size in characters)
        "GetProfilesDirectoryA" | "GetProfilesDirectoryW" | "GetAllUsersProfileDirectoryA" | "GetAllUsersProfileDirectoryW"
        | "GetDefaultUserProfileDirectoryA" | "GetDefaultUserProfileDirectoryW" => {
            let wide = is_wide(name);
            let path: Vec<u16> = folder(ctx, name).encode_utf16().collect();
            let size = memory.read_u32_at(a[1]).unwrap_or(0) as usize;
            let _ = memory.write_u32_at(a[1], path.len() as u32 + 1);
            if a[0] != 0 && size > path.len() {
                write_text_at(memory, a[0], &path, wide, true);
                return Some(1);
            }
            if a[0] != 0 && size > 0 {
                write_text_at(memory, a[0], &path[..size - 1], wide, true);
            }
            set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
            0
        }
        "GetProfileType" => {
            let _ = memory.write_u32_at(a[0], 0);
            set_error(ctx, 0);
            1
        }
        // (&block, token, inherit): this process's variables, or with
        // `inherit` FALSE those a program the user starts has; UTF-16
        // `name=value` strings and an empty one, in LocalAlloc's memory.
        "CreateEnvironmentBlock" => {
            let vars: Vec<String> = if args[2] != 0 {
                crate::win32::env::block(ctx)
            } else {
                let token = ctx.shared.borrow().token.clone();
                let mut vars = crate::win32::env::for_user(&token);
                vars.sort_by_key(|(k, _)| k.to_ascii_uppercase());
                vars.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
            };
            let mut units: Vec<u16> = Vec::new();
            for var in &vars {
                units.extend(var.encode_utf16());
                units.push(0);
            }
            units.push(0);
            let block = api(ctx, memory, "KERNEL32.dll", "LocalAlloc", &[0, units.len() as u32 * 2]);
            if block == 0 {
                return Some(0);
            }
            crate::win32::unicode::write_wide(memory, block, &units, false);
            let _ = memory.write_ptr_at(a[0], u64::from(block));
            1
        }
        // (The block whole: LocalFree is not to free another at its low
        // half.)
        "DestroyEnvironmentBlock" => u32::from(api_whole(ctx, memory, "KERNEL32.dll", "LocalFree", &[a[0]]) == 0),
        // (event, machine): OTW has no group policy to change, so the
        // event is never set; VS Code's start stopped on the failure
        // (#2046). As Windows answered `gp2046.c`: see `gp_notification`.
        "RegisterGPNotification" | "UnregisterGPNotification" => {
            let pid = ctx.shared.borrow().pid;
            let open = name == "RegisterGPNotification" && is_open(ctx, args[0]);
            match gp_notification(&mut GP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()), pid, name == "RegisterGPNotification", args[0], open) {
                Ok(()) => 1,
                Err(error) => {
                    set_error(ctx, error);
                    0
                }
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "userenv_tests.rs"]
mod tests;
