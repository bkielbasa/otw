//! MPR.DLL's connection functions (#479), on OTW's redirector: what a
//! program maps a drive letter to a share with, and what it asks of the
//! mappings. The answers are Windows' (measured,
//! `scripts/windows-oracle/smb479.c`, run 50527619026):
//!
//! - WNetAddConnection2: 0; ERROR_ALREADY_ASSIGNED (85) for a letter in
//!   use; ERROR_BAD_NET_NAME (67) for a share that is not there, a server
//!   that is not (at once), a remote name that is not `\\server\share`;
//!   ERROR_LOGON_FAILURE (1326) for a wrong password;
//!   ERROR_SESSION_CREDENTIAL_CONFLICT (1219) for other credentials to a
//!   server already connected to; ERROR_BAD_DEVICE (1200) for a local
//!   name that is not a letter and a colon. No local name (or an empty
//!   one) connects with no drive. A closing `\` of the remote name is
//!   dropped; a folder below the share may be mapped.
//! - WNetGetConnection: the share, its length left as it was;
//!   ERROR_MORE_DATA (234) with the length needed (with the NUL) when
//!   the buffer is too small; ERROR_NOT_CONNECTED (2250) for a letter
//!   that is not mapped (C: too); ERROR_BAD_DEVICE for `Z`, `Z:\`, "".
//! - WNetCancelConnection2: 0; ERROR_NOT_CONNECTED for a name that is no
//!   connection.
//! - WNetGetLastError: 0, with no error and empty texts, after any of
//!   them.
//!
//! Each returns its error, and sets it as the last error too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::netfs::{errors, Caller};
use crate::win32::nt6::{read_text_at, write_text_at};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub const FUNCTIONS: &[(&str, usize)] = &[
    ("WNetAddConnection2A", 4),
    ("WNetAddConnection2W", 4),
    ("WNetAddConnection3A", 5),
    ("WNetAddConnection3W", 5),
    ("WNetAddConnectionA", 3),
    ("WNetAddConnectionW", 3),
    ("WNetCancelConnection2A", 3),
    ("WNetCancelConnection2W", 3),
    ("WNetCancelConnectionA", 2),
    ("WNetCancelConnectionW", 2),
    ("WNetGetConnectionA", 3),
    ("WNetGetConnectionW", 3),
    ("WNetGetLastErrorA", 5),
    ("WNetGetLastErrorW", 5),
    // (#1903, `wnet_enum`; WNetGetUser and WNetDisconnectDialog below.)
    ("WNetOpenEnumA", 5),
    ("WNetOpenEnumW", 5),
    ("WNetEnumResourceA", 4),
    ("WNetEnumResourceW", 4),
    ("WNetCloseEnum", 1),
    ("WNetGetUserA", 3),
    ("WNetGetUserW", 3),
    ("WNetDisconnectDialog", 2),
    // (#2646, `wnet_names`.)
    ("WNetGetUniversalNameA", 4),
    ("WNetGetUniversalNameW", 4),
    ("WNetGetResourceInformationA", 4),
    ("WNetGetResourceInformationW", 4),
];

/// WNetGetUser(name, buffer, &length) (measured, `mpr1903.c`): for no
/// name or an empty one the process's user, its length left as it was;
/// ERROR_MORE_DATA with the length needed (with the NUL) for a buffer
/// too small or none; ERROR_NOT_CONNECTED, the length untouched, for any
/// other name (OTW maps no drive with other credentials); a NULL length
/// ERROR_INVALID_ADDRESS.
fn get_user(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: [u64; 3], wide: bool) -> u32 {
    let [name, buffer, length] = a;
    if length == 0 {
        return finish(ctx, Err(487));
    }
    if name != 0 && !read_text_at(memory, name, wide).is_empty() {
        return finish(ctx, Err(errors::NOT_CONNECTED));
    }
    let user = ctx.shared.borrow().token.user.name.clone();
    let need = crate::win32::nt6::text_units(&user, wide) + 1;
    if buffer == 0 || memory.read_u32_at(length).unwrap_or(0) < need {
        let _ = memory.write_u32_at(length, need);
        return finish(ctx, Err(errors::MORE_DATA));
    }
    write_text_at(memory, buffer, &user, wide);
    0
}

/// WNetDisconnectDialog(window, type): ERROR_INVALID_PARAMETER, the last
/// error untouched, for any type but RESOURCETYPE_DISK (measured: 0, 2,
/// 9). For disks Windows shows its dialog of the drives mapped; OTW maps
/// none to show and returns 0 at once (not measured: it needs a person
/// at the dialog).
fn disconnect_dialog(kind: u32) -> u32 {
    if kind == 1 {
        0
    } else {
        errors::INVALID_PARAMETER
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    FUNCTIONS.iter().find(|(n, _)| *n == name).map(|&(_, count)| count)
}

/// A local name as WNetAddConnection2 takes it: none, or a letter and a
/// colon.
fn local_name(text: &str) -> Result<Option<char>, u32> {
    let bytes = text.as_bytes();
    match bytes {
        [] => Ok(None),
        [letter, b':'] if letter.is_ascii_alphabetic() => Ok(Some(letter.to_ascii_uppercase() as char)),
        _ => Err(errors::BAD_DEVICE),
    }
}

/// A remote name as WNetAddConnection2 takes it: `\\server\share`, and
/// maybe a folder below it; its closing `\` dropped.
fn remote_name(text: &str) -> Result<String, u32> {
    let text = text.trim_end_matches('\\');
    crate::win32::netfs::split_unc(text).ok_or(errors::BAD_NET_NAME)?;
    Ok(text.to_string())
}

/// Connect `remote` to `local` as WNetAddConnection2 does.
pub fn add_connection(ctx: &ApiContext, local: &str, remote: &str, user: Option<String>, password: Option<String>) -> u32 {
    let result = (|| {
        let local = local_name(local)?;
        let remote = remote_name(remote)?;
        let redirector = crate::win32::netfs::redirector().ok_or(errors::NOT_SUPPORTED)?;
        let caller = Caller::of(ctx);
        crate::win32::slow::io(ctx, move || redirector.add_connection(&caller, local, &remote, user.as_deref(), password.as_deref()))
    })();
    finish(ctx, result)
}

/// Remove the connection `name` names (`Z:` or `\\server\share`).
pub fn cancel_connection(ctx: &ApiContext, name: &str, force: bool) -> u32 {
    let result = match crate::win32::netfs::redirector() {
        Some(redirector) => {
            let name = name.to_string();
            crate::win32::slow::io(ctx, move || redirector.cancel_connection(&name, force))
        }
        None => Err(errors::NOT_CONNECTED),
    };
    finish(ctx, result)
}

/// The share `local` is mapped to: Ok(remote), or the error.
pub fn connection(local: &str) -> Result<String, u32> {
    let letter = match local_name(local)? {
        Some(letter) => letter,
        None => return Err(errors::BAD_DEVICE),
    };
    crate::win32::netfs::redirector().and_then(|r| r.connection_of(letter)).ok_or(errors::NOT_CONNECTED)
}

fn finish(ctx: &ApiContext, result: Result<(), u32>) -> u32 {
    let code = result.err().unwrap_or(0);
    if code != 0 {
        ctx.shared.borrow_mut().last_error = code;
    }
    code
}

/// A NETRESOURCE at `va`: its lpLocalName and lpRemoteName, in the
/// process's layout (four DWORDs, then the pointers); it and its strings
/// whole (#2028).
fn net_resource(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> (String, String) {
    let ptr = u64::from(memory.ptr_size());
    let local = memory.read_ptr_at(va + 16).unwrap_or(0);
    let remote = memory.read_ptr_at(va + 16 + ptr).unwrap_or(0);
    (read_text_at(memory, local, wide), read_text_at(memory, remote, wide))
}

fn optional(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    (va != 0).then(|| read_text_at(memory, va, wide))
}

/// Every address argument here whole: a 64-bit program's names, buffers
/// and outs may be above 4 GiB (#2028).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let wide = name.ends_with('W');
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let at = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name.trim_end_matches(['A', 'W']) {
        "WNetAddConnection2" | "WNetAddConnection3" => {
            // (WNetAddConnection3 has the owner window first.)
            let first = if name.starts_with("WNetAddConnection3") { 1 } else { 0 };
            if at(first) == 0 {
                finish(ctx, Err(errors::INVALID_PARAMETER))
            } else {
                let (local, remote) = net_resource(memory, at(first), wide);
                let password = optional(memory, at(first + 1), wide);
                let user = optional(memory, at(first + 2), wide).filter(|u| !u.is_empty());
                add_connection(ctx, &local, &remote, user, password)
            }
        }
        "WNetAddConnection" => {
            let remote = read_text_at(memory, at(0), wide);
            let password = optional(memory, at(1), wide);
            let local = read_text_at(memory, at(2), wide);
            add_connection(ctx, &local, &remote, None, password)
        }
        "WNetCancelConnection2" => {
            let text = read_text_at(memory, at(0), wide);
            cancel_connection(ctx, &text, p(2) != 0)
        }
        "WNetCancelConnection" => {
            let text = read_text_at(memory, at(0), wide);
            cancel_connection(ctx, &text, p(1) != 0)
        }
        "WNetGetConnection" => {
            let local = read_text_at(memory, at(0), wide);
            match connection(&local) {
                Ok(remote) => {
                    let need = crate::win32::nt6::text_units(&remote, wide) + 1;
                    let room = if at(2) == 0 { 0 } else { memory.read_u32_at(at(2)).unwrap_or(0) };
                    if at(1) == 0 || room < need {
                        if at(2) != 0 {
                            let _ = memory.write_u32_at(at(2), need);
                        }
                        finish(ctx, Err(errors::MORE_DATA))
                    } else {
                        write_text_at(memory, at(1), &remote, wide);
                        0
                    }
                }
                Err(code) => finish(ctx, Err(code)),
            }
        }
        "WNetGetLastError" => {
            // No provider's error: none, and empty texts (measured).
            if at(0) != 0 {
                let _ = memory.write_u32_at(at(0), 0);
            }
            if at(1) != 0 && p(2) > 0 {
                write_text_at(memory, at(1), "", wide);
            }
            if at(3) != 0 && p(4) > 0 {
                write_text_at(memory, at(3), "", wide);
            }
            0
        }
        "WNetOpenEnum" => super::wnet_enum::open(ctx, memory, &[at(0), at(1), at(2), at(3), at(4)], wide),
        "WNetEnumResource" => super::wnet_enum::next(ctx, memory, &[at(0), at(1), at(2), at(3)], wide),
        "WNetCloseEnum" => super::wnet_enum::close(ctx, p(0)),
        "WNetGetUser" => get_user(ctx, memory, [at(0), at(1), at(2)], wide),
        "WNetDisconnectDialog" => disconnect_dialog(p(1)),
        "WNetGetUniversalName" => {
            let code = super::wnet_names::universal_name(memory, [at(0), at(1), at(2), at(3)], wide);
            finish(ctx, if code == 0 { Ok(()) } else { Err(code) })
        }
        "WNetGetResourceInformation" => {
            let code = super::wnet_names::resource_information(ctx, memory, [at(0), at(1), at(2), at(3)], wide);
            finish(ctx, if code == 0 { Ok(()) } else { Err(code) })
        }
        _ => return None,
    };
    Some(u64::from(value))
}

#[cfg(test)]
#[path = "wnet_high_tests.rs"]
mod high_tests;
