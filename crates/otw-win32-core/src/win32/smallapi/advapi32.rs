//! ADVAPI32's small functions (#1941): RegDeleteKeyValue (RegDeleteValue
//! of a subkey), and the SID helpers GetSidLengthRequired, InitializeSid
//! and EqualPrefixSid. As Windows answered `api1941.c`
//! (testdata/api1941-windows.txt): a SID of n subauthorities takes
//! 8 + 4n bytes; InitializeSid writes revision 1, the count and the
//! authority and leaves the subauthorities, and more than 15 is
//! ERROR_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::{api, forward, is_wide, release, scratch, set_error};

const ADVAPI: &str = "ADVAPI32.dll";
const KEY_SET_VALUE: u32 = 0x2;
const ERROR_INVALID_PARAMETER: u32 = 87;
const MAX_SUBAUTHORITIES: u32 = 15;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetSidLengthRequired" => 1,
        "EqualPrefixSid" => 2,
        "RegDeleteKeyValueA" | "RegDeleteKeyValueW" | "InitializeSid" => 3,
        _ => return None,
    })
}

/// A SID's revision, authority and subauthorities, if it is one.
fn sid(memory: &mut dyn GuestMemory, va: u32) -> Option<(u8, Vec<u8>, Vec<u32>)> {
    let head = memory.read_bytes(va, 8)?;
    if va == 0 || head[0] != 1 || u32::from(head[1]) > MAX_SUBAUTHORITIES {
        return None;
    }
    let count = usize::from(head[1]);
    let rest = memory.read_bytes(va + 8, count * 4)?;
    Some((head[1], head[2..8].to_vec(), rest.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    Some(match name {
        // (key, subkey or NULL, value)
        "RegDeleteKeyValueA" | "RegDeleteKeyValueW" => {
            let wide = is_wide(name);
            let suffix = if wide { "W" } else { "A" };
            let empty = args[1] == 0 || memory.read_bytes(args[1], if wide { 2 } else { 1 }).is_some_and(|b| b.iter().all(|&x| x == 0));
            if empty {
                return Some(forward(ctx, memory, ADVAPI, &format!("RegDeleteValue{suffix}"), &[args[0], args[2]]));
            }
            let slot = scratch(ctx, memory, 8);
            let status = forward(ctx, memory, ADVAPI, &format!("RegOpenKeyEx{suffix}"), &[args[0], args[1], 0, KEY_SET_VALUE, slot]);
            let key = memory.read_u32(slot).unwrap_or(0);
            release(ctx, slot);
            if status != 0 {
                return Some(status);
            }
            let status = forward(ctx, memory, ADVAPI, &format!("RegDeleteValue{suffix}"), &[key, args[2]]);
            api(ctx, memory, ADVAPI, "RegCloseKey", &[key]);
            status
        }
        // (subauthority count)
        "GetSidLengthRequired" => 8 + 4 * (args[0] & 0xFF),
        // (sid, &authority, subauthority count)
        "InitializeSid" => {
            let count = args[2] & 0xFF;
            if count > MAX_SUBAUTHORITIES {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let authority = memory.read_bytes(args[1], 6).unwrap_or_default();
            let _ = memory.write_bytes(args[0], &[[1, count as u8].as_slice(), &authority].concat());
            1
        }
        // The SIDs but for their last subauthority.
        "EqualPrefixSid" => match (sid(memory, args[0]), sid(memory, args[1])) {
            (Some((n, a, sa)), Some((m, b, sb))) if n == m && a == b => {
                let keep = sa.len().saturating_sub(1);
                u32::from(sa[..keep] == sb[..keep])
            }
            _ => 0,
        },
        _ => return None,
    })
}

#[cfg(test)]
#[path = "advapi32_tests.rs"]
mod tests;
