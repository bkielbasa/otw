//! CRYPT32's DPAPI (#1053): CryptProtectData, CryptUnprotectData,
//! CryptProtectMemory and CryptUnprotectMemory, for 32- and 64-bit
//! programs, over the core's keys (`security::dpapi`, which says what
//! protects them).
//!
//! The answers to bad input are Windows' (Windows Server 2025,
//! `scripts/windows-oracle/cred1053.c`, runs 50532726110 and
//! 50533706534; kept in `security/testdata/cred1053-windows.txt`):
//!
//! - no DATA_BLOB in or out, or a NULL `pbData` (whatever its size):
//!   ERROR_INVALID_PARAMETER; a size of 0 with a pointer is data, and is
//!   protected;
//! - a blob shorter than its head (the 20 bytes tried, an empty one):
//!   ERROR_INVALID_PARAMETER and the description left alone; a changed
//!   or cut blob, or the wrong entropy (an empty one is none):
//!   ERROR_INVALID_DATA; a blob of another user's: NTE_BAD_KEY_STATE; on
//!   failure the out blob is NULL and 0, the description NULL;
//! - the description comes back as given, an empty string for none;
//! - flags not known are let be; a prompt (CRYPTPROTECT_PROMPTSTRUCT
//!   with PROMPT_ON_PROTECT or _UNPROTECT) with CRYPTPROTECT_UI_FORBIDDEN
//!   is ERROR_PASSWORD_RESTRICTION. Without it Windows asks the user to
//!   confirm (or to set a password for the blob); OTW has no such dialog
//!   and protects as without the prompt;
//! - CryptProtectMemory: a size that is not a whole number of 16-byte
//!   blocks (0 among them) or a scope past SAME_LOGON:
//!   ERROR_INVALID_PARAMETER, the bytes unchanged; a NULL block:
//!   ERROR_NOACCESS. SAME_PROCESS blocks open only in their process,
//!   SAME_LOGON ones in the user's processes, CROSS_PROCESS ones in any;
//!   opened in another scope they give other bytes, with no error.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, set_error};
use crate::win32::security::dpapi::{self, ERROR_INVALID_PARAMETER, ERROR_NOACCESS, ERROR_PASSWORD_RESTRICTION};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// CRYPTPROTECT_PROMPTSTRUCT's prompt flags.
const PROMPT_ON_UNPROTECT: u32 = 0x1;
const PROMPT_ON_PROTECT: u32 = 0x2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptProtectData" | "CryptUnprotectData" => 7,
        "CryptProtectMemory" | "CryptUnprotectMemory" => 3,
        _ => return None,
    })
}

/// A pointer of the program's width at `va` (the tests' low structures).
#[cfg(test)]
pub fn pointer(memory: &mut dyn GuestMemory, va: u32) -> u32 {
    if memory.ptr_size() == 8 {
        memory.read_u64(va).unwrap_or(0) as u32
    } else {
        memory.read_u32(va).unwrap_or(0)
    }
}

#[cfg(test)]
pub fn write_pointer(memory: &mut dyn GuestMemory, va: u32, value: u32) {
    if memory.ptr_size() == 8 {
        let _ = memory.write_u64(va, u64::from(value));
    } else {
        let _ = memory.write_u32(va, value);
    }
}

/// A DATA_BLOB's (cbData, pbData), the blob and its pointer whole (a
/// 64-bit program's may be above 4 GiB, #2157).
fn blob_at(memory: &mut dyn GuestMemory, va: u64) -> (u32, u64) {
    let size = memory.read_u32_at(va).unwrap_or(0);
    let step = u64::from(memory.ptr_size());
    (size, memory.read_ptr_at(va + step).unwrap_or(0))
}

/// A DATA_BLOB's bytes; None for no blob or a NULL pbData.
fn read_blob(memory: &mut dyn GuestMemory, va: u64) -> Option<Vec<u8>> {
    if va == 0 {
        return None;
    }
    let (size, data) = blob_at(memory, va);
    if data == 0 {
        return None;
    }
    memory.read_bytes_at(data, size as usize)
}

/// The optional entropy: none for no blob or an empty one.
fn entropy(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    read_blob(memory, va).unwrap_or_default()
}

/// A DATA_BLOB out at its whole address; `data` is OTW's block.
fn set_blob(memory: &mut dyn GuestMemory, va: u64, size: u32, data: u32) {
    let _ = memory.write_u32_at(va, size);
    let step = u64::from(memory.ptr_size());
    let _ = memory.write_ptr_at(va + step, u64::from(data));
}

/// `bytes` in a block of the program's heap (LocalFree frees it).
fn local_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let at = super::alloc(ctx, bytes.len() as u32);
    if at != 0 {
        let _ = memory.write_bytes(at, bytes);
    }
    at
}

/// The functions take a 64-bit program's blobs, prompt, texts, outs and
/// memory whole (#2157); the flags and sizes are DWORDs.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (in, description, entropy, reserved, prompt, flags, out)
        "CryptProtectData" => {
            let (input, out) = (a[0], a[6]);
            let Some(data) = read_blob(memory, input).filter(|_| out != 0) else {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            };
            // CRYPTPROTECT_PROMPTSTRUCT: cbSize, then dwPromptFlags at 4 in
            // both widths.
            if a[4] != 0 && p(5) & dpapi::CRYPTPROTECT_UI_FORBIDDEN != 0 {
                let prompt = memory.read_u32_at(a[4] + 4).unwrap_or(0);
                if prompt & (PROMPT_ON_PROTECT | PROMPT_ON_UNPROTECT) != 0 {
                    return Some(fail(ctx, ERROR_PASSWORD_RESTRICTION));
                }
            }
            let description = super::read_text_at(memory, a[1], true);
            let entropy = entropy(memory, a[2]);
            let token = ctx.shared.borrow().token.clone();
            let blob = dpapi::protect(&token, &data, &description, &entropy, p(5));
            let at = local_copy(ctx, memory, &blob);
            set_blob(memory, out, blob.len() as u32, at);
            set_error(ctx, 0);
            1
        }
        // (in, description out, entropy, reserved, prompt, flags, out)
        "CryptUnprotectData" => {
            let (input, out) = (a[0], a[6]);
            let Some(blob) = read_blob(memory, input).filter(|_| out != 0) else {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            };
            let token = ctx.shared.borrow().token.clone();
            match dpapi::unprotect(&token, &blob, &entropy(memory, a[2])) {
                Ok((data, description)) => {
                    let at = local_copy(ctx, memory, &data);
                    set_blob(memory, out, data.len() as u32, at);
                    if a[1] != 0 {
                        let text: Vec<u8> = description.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                        let at = local_copy(ctx, memory, &text);
                        let _ = memory.write_ptr_at(a[1], u64::from(at));
                    }
                    set_error(ctx, 0);
                    1
                }
                Err(code) => {
                    set_blob(memory, out, 0, 0);
                    // A blob too short to be read leaves it alone.
                    if a[1] != 0 && code != ERROR_INVALID_PARAMETER {
                        let _ = memory.write_ptr_at(a[1], 0);
                    }
                    fail(ctx, code)
                }
            }
        }
        // (data, size, flags)
        "CryptProtectMemory" | "CryptUnprotectMemory" => {
            let (va, size, flags) = (a[0], p(1), p(2));
            if let Err(code) = dpapi::memory_args(size as usize, flags) {
                return Some(fail(ctx, code));
            }
            if va == 0 {
                return Some(fail(ctx, ERROR_NOACCESS));
            }
            let Some(mut bytes) = memory.read_bytes_at(va, size as usize) else {
                return Some(fail(ctx, ERROR_NOACCESS));
            };
            let (pid, sid) = {
                let shared = ctx.shared.borrow();
                (shared.pid, shared.token.user.sid.to_string())
            };
            let key = dpapi::memory_key(flags, pid, &sid);
            if name == "CryptProtectMemory" {
                dpapi::protect_memory(&key, &mut bytes);
            } else {
                dpapi::unprotect_memory(&key, &mut bytes);
            }
            let _ = memory.write_bytes_at(va, &bytes);
            set_error(ctx, 0);
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "dpapi_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "dpapi_high_tests.rs"]
mod high_tests;
