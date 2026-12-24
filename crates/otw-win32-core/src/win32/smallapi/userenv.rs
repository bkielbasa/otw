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

use crate::win32::{security::profile, ApiContext, GuestMemory};

use super::{api, is_wide, set_error, write_text};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetProfileType" | "DestroyEnvironmentBlock" => 1,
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

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    Some(match name {
        // (buffer, &size in characters)
        "GetProfilesDirectoryA" | "GetProfilesDirectoryW" | "GetAllUsersProfileDirectoryA" | "GetAllUsersProfileDirectoryW"
        | "GetDefaultUserProfileDirectoryA" | "GetDefaultUserProfileDirectoryW" => {
            let wide = is_wide(name);
            let path: Vec<u16> = folder(ctx, name).encode_utf16().collect();
            let size = memory.read_u32(args[1]).unwrap_or(0) as usize;
            let _ = memory.write_u32(args[1], path.len() as u32 + 1);
            if args[0] != 0 && size > path.len() {
                write_text(memory, args[0], &path, wide, true);
                return Some(1);
            }
            if args[0] != 0 && size > 0 {
                write_text(memory, args[0], &path[..size - 1], wide, true);
            }
            set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
            0
        }
        "GetProfileType" => {
            let _ = memory.write_u32(args[0], 0);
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
            let _ = memory.write_ptr(args[0], u64::from(block));
            1
        }
        "DestroyEnvironmentBlock" => u32::from(api(ctx, memory, "KERNEL32.dll", "LocalFree", &[args[0]]) == 0),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "userenv_tests.rs"]
mod tests;
