//! MPR.DLL's network enumeration: WNetOpenEnum, WNetEnumResource and
//! WNetCloseEnum (#1903; Total Commander looks them up at start and quits
//! when one is missing). The answers are Windows' on a machine with no
//! drive mapped (measured, `scripts/windows-oracle/mpr1903.c`, runs
//! 51578249594 and 51579086067, `testdata/mpr1903-*.txt`):
//!
//! - WNetOpenEnum: 0 and a handle for scopes 1 to 5 (connected, global
//!   network, remembered, recent, context) and types any, disk, print;
//!   ERROR_INVALID_PARAMETER (87) for other scopes and types, and for a
//!   global network usage with bits other than connectable, container and
//!   attached; ERROR_INVALID_ADDRESS (487) for no place for the handle.
//!   Below a container: `\\localhost` has nothing to list; another server
//!   is ERROR_BAD_NETPATH (53), a provider with no remote name
//!   ERROR_EXTENDED_ERROR (1208).
//! - WNetEnumResource: the connected, remembered and recent lists are
//!   empty (ERROR_NO_MORE_ITEMS, 259, count 0). The global network has
//!   the providers (OTW's one: Microsoft Windows Network, display type
//!   network, usage container | reserved, its name as both remote name
//!   and provider); the context, one "Entire Network" root (display type
//!   root, usage container, only its comment). A count of -1 asks for
//!   all; entries go first, their strings at the end of the buffer
//!   (sized as wide strings in the A form too). A buffer too small for
//!   one entry is ERROR_MORE_DATA (234) with the size needed; a count of
//!   0 is 0 with nothing; a NULL count, buffer or size ERROR_INVALID_ADDRESS.
//!   After the last entry (and for a closed handle): 259; for NULL
//!   ERROR_INVALID_HANDLE (6).
//! - WNetCloseEnum: 0; for NULL ERROR_INVALID_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::netfs::errors;
use crate::win32::nt6::read_text_at;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const INVALID_HANDLE: u32 = 6;
const NO_MORE_ITEMS: u32 = 259;
const INVALID_ADDRESS: u32 = 487;
const EXTENDED_ERROR: u32 = 1208;

/// RESOURCE_* scopes (1 to 5: connected, global network, remembered,
/// recent, context).
const GLOBALNET: u32 = 2;
const CONTEXT: u32 = 5;
/// RESOURCEUSAGE_CONNECTABLE | CONTAINER | ATTACHED.
const USAGES: u32 = 0x13;
/// RESOURCEUSAGE_CONTAINER, RESOURCEUSAGE_RESERVED.
const CONTAINER: u32 = 2;
const RESERVED: u32 = 0x8000_0000;
/// RESOURCEDISPLAYTYPE_NETWORK, RESOURCEDISPLAYTYPE_ROOT.
const DISPLAY_NETWORK: u32 = 6;
const DISPLAY_ROOT: u32 = 7;

pub const PROVIDER: &str = "Microsoft Windows Network";

/// One NETRESOURCE to hand out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resource {
    pub scope: u32,
    pub kind: u32,
    pub display: u32,
    pub usage: u32,
    pub local: Option<String>,
    pub remote: Option<String>,
    pub comment: Option<String>,
    pub provider: Option<String>,
}

/// The open enumerations: what each has left to give.
#[derive(Debug, Default)]
pub struct Enumerations {
    open: BTreeMap<u32, Vec<Resource>>,
}

/// What WNetOpenEnum(scope, type, usage, start) lists, or its error.
pub fn listing(scope: u32, kind: u32, usage: u32, start: Option<(String, String)>) -> Result<Vec<Resource>, u32> {
    if !(1..=5).contains(&scope) || kind > 2 || (scope == GLOBALNET && usage & !(USAGES | RESERVED) != 0) {
        return Err(errors::INVALID_PARAMETER);
    }
    if let Some((remote, provider)) = start.filter(|_| scope == GLOBALNET) {
        return match remote.trim_start_matches('\\') {
            "" if !provider.is_empty() => Err(EXTENDED_ERROR),
            server if server.eq_ignore_ascii_case("localhost") => Ok(Vec::new()),
            _ => Err(errors::BAD_NETPATH),
        };
    }
    Ok(match scope {
        GLOBALNET => vec![Resource {
            scope: GLOBALNET,
            display: DISPLAY_NETWORK,
            usage: CONTAINER | RESERVED,
            remote: Some(PROVIDER.into()),
            provider: Some(PROVIDER.into()),
            ..Default::default()
        }],
        CONTEXT => vec![Resource {
            scope: GLOBALNET,
            display: DISPLAY_ROOT,
            usage: CONTAINER,
            comment: Some("Entire Network".into()),
            ..Default::default()
        }],
        // Connected, remembered, recent: nothing mapped.
        _ => Vec::new(),
    })
}

/// The bytes an entry takes: the structure and its strings (as wide
/// strings, in the A form too).
fn entry_size(r: &Resource, ptr: u32) -> u32 {
    let strings: u32 = [&r.local, &r.remote, &r.comment, &r.provider]
        .iter()
        .filter_map(|s| s.as_ref())
        .map(|s| (s.encode_utf16().count() as u32 + 1) * 2)
        .sum();
    16 + 4 * ptr + strings
}

/// Write `entries` into the buffer at `buffer` (`size` bytes): the
/// structures from its start, each one's strings from its end down
/// (remote name, then provider, local name and comment). The buffer
/// whole, and the strings' pointers into it: a 64-bit program's may be
/// above 4 GiB (#2028).
fn write_entries(memory: &mut dyn GuestMemory, buffer: u64, size: u32, entries: &[Resource], wide: bool) {
    let ptr = u64::from(memory.ptr_size());
    let mut top = buffer + u64::from(size);
    for (i, r) in entries.iter().enumerate() {
        let at = buffer + i as u64 * (16 + 4 * ptr);
        for (k, value) in [r.scope, r.kind, r.display, r.usage].into_iter().enumerate() {
            let _ = memory.write_u32_at(at + 4 * k as u64, value);
        }
        let mut place = |memory: &mut dyn GuestMemory, text: &Option<String>| -> u64 {
            let Some(text) = text else { return 0 };
            top -= (text.encode_utf16().count() as u64 + 1) * 2;
            crate::win32::nt6::write_text_at(memory, top, text, wide);
            top
        };
        let remote = place(memory, &r.remote);
        let provider = place(memory, &r.provider);
        let local = place(memory, &r.local);
        let comment = place(memory, &r.comment);
        for (k, value) in [local, remote, comment, provider].into_iter().enumerate() {
            let _ = memory.write_ptr_at(at + 16 + ptr * k as u64, value);
        }
    }
}

/// The NETRESOURCE a program starts from: its remote name and provider,
/// it and its strings whole (#2028).
fn start_of(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<(String, String)> {
    if va == 0 {
        return None;
    }
    let ptr = u64::from(memory.ptr_size());
    let remote = memory.read_ptr_at(va + 16 + ptr).unwrap_or(0);
    let provider = memory.read_ptr_at(va + 16 + 3 * ptr).unwrap_or(0);
    Some((read_text_at(memory, remote, wide), read_text_at(memory, provider, wide)))
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    code
}

/// WNetOpenEnum(scope, type, usage, &NETRESOURCE or NULL, &handle), the
/// two addresses whole.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u32 {
    let start = start_of(memory, a[3], wide);
    let entries = match listing(a[0] as u32, a[1] as u32, a[2] as u32, start) {
        Ok(entries) => entries,
        Err(code) => return fail(ctx, code),
    };
    if a[4] == 0 {
        return fail(ctx, INVALID_ADDRESS);
    }
    let handle = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    if handle == 0 {
        return fail(ctx, 8);
    }
    ctx.shared.borrow_mut().ext.get_mut::<Enumerations>().open.insert(handle, entries);
    let _ = memory.write_ptr_at(a[4], u64::from(handle));
    0
}

/// WNetEnumResource(handle, &count, buffer, &size): the handle OTW's, the
/// three addresses whole.
pub fn next(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u32 {
    let (handle, count_at, buffer, size_at) = (a[0] as u32, a[1], a[2], a[3]);
    if handle == 0 {
        return fail(ctx, INVALID_HANDLE);
    }
    if count_at == 0 || buffer == 0 || size_at == 0 {
        return fail(ctx, INVALID_ADDRESS);
    }
    let wanted = memory.read_u32_at(count_at).unwrap_or(0);
    let size = memory.read_u32_at(size_at).unwrap_or(0);
    let ptr = memory.ptr_size();
    let left = ctx.shared.borrow().ext.get::<Enumerations>().open.get(&handle).cloned().unwrap_or_default();
    if left.is_empty() {
        let _ = memory.write_u32_at(count_at, 0);
        return fail(ctx, NO_MORE_ITEMS);
    }
    if wanted == 0 {
        return 0;
    }
    let mut taken = 0usize;
    let mut used = 0u32;
    for r in left.iter().take(wanted as usize) {
        let need = entry_size(r, ptr);
        if used + need > size {
            break;
        }
        used += need;
        taken += 1;
    }
    if taken == 0 {
        let _ = memory.write_u32_at(count_at, 0);
        let _ = memory.write_u32_at(size_at, entry_size(&left[0], ptr));
        return fail(ctx, errors::MORE_DATA);
    }
    write_entries(memory, buffer, size, &left[..taken], wide);
    let _ = memory.write_u32_at(count_at, taken as u32);
    if let Some(list) = ctx.shared.borrow_mut().ext.get_mut::<Enumerations>().open.get_mut(&handle) {
        list.drain(..taken);
    }
    0
}

/// WNetCloseEnum(handle).
pub fn close(ctx: &ApiContext, handle: u32) -> u32 {
    if handle == 0 {
        return fail(ctx, INVALID_HANDLE);
    }
    let known = ctx.shared.borrow_mut().ext.get_mut::<Enumerations>().open.remove(&handle).is_some();
    if known {
        ctx.shared.borrow_mut().heap.free(handle);
    }
    0
}

#[cfg(test)]
#[path = "wnet_enum_tests.rs"]
mod tests;
