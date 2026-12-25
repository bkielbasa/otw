//! SHLWAPI's memory stream and registry wrappers (#1941), and its
//! ordinals for the functions here. SHCreateMemStream (ordinal 12, which
//! programs import by number) is a stream on a copy of the bytes given,
//! at their start, as Windows gave `api1941.c` (size 6 for 6 bytes, an
//! empty one for none). SHEnumKeyEx, SHEnumValue and SHQueryInfoKey are
//! RegEnumKeyEx, RegEnumValue and RegQueryInfoKey with the arguments they
//! leave out NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::{api, forward_all, release, scratch, whole_all};

const ADVAPI: &str = "ADVAPI32.dll";
const GMEM_MOVEABLE: u32 = 0x2;

/// SHLWAPI's ordinals of the functions here (Windows' export table).
pub fn ordinal_name(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        12 => "SHCreateMemStream",
        29 => "IsCharSpaceW",
        151 => "StrCmpNCA",
        152 => "StrCmpNCW",
        153 => "StrCmpNICA",
        154 => "StrCmpNICW",
        155 => "StrCmpCA",
        156 => "StrCmpCW",
        157 => "StrCmpICA",
        158 => "StrCmpICW",
        215 => "SHAnsiToUnicode",
        217 => "SHUnicodeToAnsi",
        345 => "SHAnsiToAnsi",
        346 => "SHUnicodeToUnicode",
        592 => "ChrCmpIA",
        593 => "ChrCmpIW",
        623 => "IsCharSpaceA",
        928 => "wnsprintfA",
        929 => "wnsprintfW",
        930 => "wvnsprintfA",
        931 => "wvnsprintfW",
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SHCreateMemStream" => 2,
        "SHEnumKeyExA" | "SHEnumKeyExW" => 4,
        "SHQueryInfoKeyA" | "SHQueryInfoKeyW" => 5,
        "SHEnumValueA" | "SHEnumValueW" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let suffix = if name.ends_with('W') { "W" } else { "A" };
    Some(match name {
        // (bytes, count): NULL bytes, an empty stream.
        "SHCreateMemStream" => {
            const K32: &str = "KERNEL32.dll";
            // (A 64-bit program's bytes whole, #2080.)
            let source = crate::win32::x64::whole_arg(ctx, args, 0);
            let size = if source == 0 { 0 } else { args[1] };
            let bytes = memory.read_bytes_at(source, size as usize).unwrap_or_default();
            let global = api(ctx, memory, K32, "GlobalAlloc", &[GMEM_MOVEABLE, size]);
            if global == 0 {
                return Some(0);
            }
            let at = api(ctx, memory, K32, "GlobalLock", &[global]);
            let _ = memory.write_bytes(at, &bytes);
            api(ctx, memory, K32, "GlobalUnlock", &[global]);
            let slot = scratch(ctx, memory, 8);
            let status = api(ctx, memory, "OLE32.dll", "CreateStreamOnHGlobal", &[global, 1, slot]);
            let stream = if status == 0 { memory.read_ptr(slot).unwrap_or(0) as u32 } else { 0 };
            release(ctx, slot);
            if stream == 0 {
                api(ctx, memory, K32, "GlobalFree", &[global]);
            }
            stream
        }
        // (key, index, name, &size of name)
        "SHEnumKeyExA" | "SHEnumKeyExW" => {
            let a = whole_all(ctx, args);
            forward_all(ctx, memory, ADVAPI, &format!("RegEnumKeyEx{suffix}"), &[a[0], a[1], a[2], a[3], 0, 0, 0, 0])
        }
        // (key, index, name, &size of name, &type, data, &size of data)
        "SHEnumValueA" | "SHEnumValueW" => {
            let a = whole_all(ctx, args);
            forward_all(ctx, memory, ADVAPI, &format!("RegEnumValue{suffix}"), &[a[0], a[1], a[2], a[3], 0, a[4], a[5], a[6]])
        }
        // (key, &subkeys, &longest subkey name, &values, &longest value name)
        "SHQueryInfoKeyA" | "SHQueryInfoKeyW" => {
            let a = whole_all(ctx, args);
            forward_all(ctx, memory, ADVAPI, &format!("RegQueryInfoKey{suffix}"), &[a[0], 0, 0, 0, a[1], a[2], 0, a[3], a[4], 0, 0, 0])
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "shlwapi_misc_tests.rs"]
mod tests;
