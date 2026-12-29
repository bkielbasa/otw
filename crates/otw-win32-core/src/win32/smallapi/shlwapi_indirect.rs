//! SHLWAPI's SHLoadIndirectString (#2540). As Windows answered `shl2540.c`
//! (testdata/shl2540-windows.txt, run 52635282185, the same in both widths
//! and on both servers):
//! - a NULL source: E_INVALIDARG; "@{...}" (a package's resource): E_INVALIDARG;
//! - text that does not begin with "@" is copied, cut to cch-1 units and
//!   NUL-ended, and answers S_OK (cch 4 gives three units, cch 1 an empty
//!   text, cch 0 writes nothing); a reserved pointer is ignored;
//! - "@" with no comma, an id that is not a number, a module that is not
//!   there, or an id with no string: E_FAIL (each form tried answered so).
//!
//! Not measured: a string that is there (the probe found no shell32 string
//! to ask for: its scan ran before shell32 was loaded), so the module is
//! loaded as a data file and its string read, as the documentation says;
//! a NULL output buffer (Windows faults on it; OTW answers E_INVALIDARG).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, release, scratch, scratch_wide, write_text_at};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
const AT: u16 = b'@' as u16;
const BRACE: u16 = b'{' as u16;
const COMMA: u16 = b',' as u16;
const LOAD_LIBRARY_AS_DATAFILE: u32 = 0x2;
const STRING_ROOM: usize = 512;
const PATH_ROOM: usize = 1024;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "SHLoadIndirectString").then_some(4)
}

/// The module and the id of an "@module,id" text, None when it has no
/// comma, no module before it, or an id that is not a number.
fn resource(source: &[u16]) -> Option<(Vec<u16>, i32)> {
    let comma = source.iter().rposition(|&unit| unit == COMMA)?;
    let module = &source[1..comma];
    if module.is_empty() {
        return None;
    }
    let id = String::from_utf16(&source[comma + 1..]).ok()?.parse().ok()?;
    Some((module.to_vec(), id))
}

/// The text of a resource string of a module, or None.
fn load_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: &[u16]) -> Option<Vec<u16>> {
    let (module, id) = resource(source)?;
    let module_at = scratch_wide(ctx, memory, &module, 0);
    let expanded = scratch(ctx, memory, PATH_ROOM * 2);
    let expanded_len = api(ctx, memory, "KERNEL32.dll", "ExpandEnvironmentStringsW", &[module_at, expanded, PATH_ROOM as u32]);
    let path = if expanded_len == 0 || expanded_len as usize > PATH_ROOM { module.clone() } else { unicode::read_wstr(memory, expanded) };
    let path_at = scratch_wide(ctx, memory, &path, 0);
    let loaded = api(ctx, memory, "KERNEL32.dll", "LoadLibraryExW", &[path_at, 0, LOAD_LIBRARY_AS_DATAFILE]);
    let text = if loaded == 0 {
        None
    } else {
        let buffer = scratch(ctx, memory, STRING_ROOM * 2);
        let got = api(ctx, memory, "USER32.dll", "LoadStringW", &[loaded, id.unsigned_abs(), buffer, STRING_ROOM as u32]);
        let text = (got > 0).then(|| unicode::read_wstr(memory, buffer));
        release(ctx, buffer);
        api(ctx, memory, "KERNEL32.dll", "FreeLibrary", &[loaded]);
        text
    };
    release(ctx, path_at);
    release(ctx, expanded);
    release(ctx, module_at);
    text
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    if name != "SHLoadIndirectString" {
        return None;
    }
    // (source, out, cch, reserved)
    let (source, out, cch) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 1), args[2]);
    if source == 0 {
        return Some(E_INVALIDARG);
    }
    if out == 0 {
        return Some(if cch == 0 { S_OK } else { E_INVALIDARG });
    }
    let text = unicode::read_wstr_at(memory, source);
    let made = if text.first() == Some(&AT) {
        if text.get(1) == Some(&BRACE) {
            return Some(E_INVALIDARG);
        }
        match load_string(ctx, memory, &text) {
            Some(made) => made,
            None => return Some(E_FAIL),
        }
    } else {
        text
    };
    if cch > 0 {
        let kept = &made[..made.len().min(cch as usize - 1)];
        write_text_at(memory, out, kept, true, true);
    }
    Some(S_OK)
}

#[cfg(test)]
#[path = "shlwapi_indirect_tests.rs"]
mod tests;
