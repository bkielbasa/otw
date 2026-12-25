//! SHELL32's small functions (#1941). DoEnvironmentSubst as Windows
//! answered `api1941.c` (testdata/api1941-windows.txt): the expanded text
//! and MAKELONG(its length with the NUL, TRUE) when it fits in the
//! buffer, a variable that is not set left as it is; else the buffer
//! untouched and MAKELONG(the buffer's size, FALSE).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::{api, forward, forward_whole, is_wide, release, scratch, scratch_wide, read_text_at, whole, write_text_at};

const CSIDL_FLAG_MASK: u32 = 0xFF00;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsLFNDriveA" | "IsLFNDriveW" => 1,
        "DoEnvironmentSubstA" | "DoEnvironmentSubstW" | "SHAddToRecentDocs" | "DuplicateIcon" => 2,
        "DragQueryFile" => 4,
        "SHGetFolderLocation" | "ExtractIconEx" => 5,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let wide = is_wide(name);
    // The arguments whole: a 64-bit program's texts, buffers and outs above
    // 4 GiB were read, written and handed on at their low halves (#2028).
    let a = whole(ctx, args);
    Some(match name {
        // (window, CSIDL with its flags, token, reserved, &item list)
        "SHGetFolderLocation" => forward_whole(ctx, memory, "SHELL32.dll", "SHGetSpecialFolderLocation", &[a[0], u64::from(args[1] & !CSIDL_FLAG_MASK), a[4]]),
        // (text, size of its buffer in characters)
        "DoEnvironmentSubstA" | "DoEnvironmentSubstW" => {
            let text = String::from_utf16_lossy(&read_text_at(memory, a[0], wide));
            let expanded: Vec<u16> = crate::win32::env::expand(ctx, &text).encode_utf16().collect();
            let size = args[1] & 0xFFFF;
            if expanded.len() as u32 + 1 > size {
                return Some(size);
            }
            write_text_at(memory, a[0], &expanded, wide, true);
            (expanded.len() as u32 + 1) | 1 << 16
        }
        // (flags, item): OTW keeps no list of recent documents.
        "SHAddToRecentDocs" => 0,
        // (instance, icon)
        "DuplicateIcon" => forward(ctx, memory, "USER32.dll", "CopyIcon", &args[1..2]),
        // (path): whether its drive takes long names.
        "IsLFNDriveA" | "IsLFNDriveW" => {
            let path = if a[0] == 0 { Vec::new() } else { read_text_at(memory, a[0], wide) };
            let root: Vec<u16> = if path.len() >= 2 && path[1] == u16::from(b':') { [path[0], u16::from(b':'), u16::from(b'\\')].to_vec() } else { Vec::new() };
            let root_va = if root.is_empty() { 0 } else { scratch_wide(ctx, memory, &root, 0) };
            let length = scratch(ctx, memory, 4);
            let ok = api(ctx, memory, "KERNEL32.dll", "GetVolumeInformationW", &[root_va, 0, 0, 0, length, 0, 0, 0]);
            let longest = memory.read_u32(length).unwrap_or(0);
            release(ctx, length);
            release(ctx, root_va);
            u32::from(ok != 0 && longest > 12)
        }
        // The unsuffixed exports: the A functions.
        "DragQueryFile" => forward_whole(ctx, memory, "SHELL32.dll", "DragQueryFileA", &a[..4]),
        "ExtractIconEx" => forward_whole(ctx, memory, "SHELL32.dll", "ExtractIconExA", &a[..5]),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "shell32_tests.rs"]
mod tests;
