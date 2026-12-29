//! The global interface table (#1622): CLSID_StdGlobalInterfaceTable's
//! IGlobalInterfaceTable, as measured on Windows
//! (`scripts/windows-oracle/com1622.c`, the `git` lines of
//! `testdata/com1622-windows.txt`). One object for the process (every
//! CoCreateInstance gives the same). RegisterInterfaceInGlobal keeps the
//! object (one reference) whatever the IID, even one the object lacks or
//! one with no marshaller, and gives a cookie; GetInterfaceFromGlobal
//! gives, in the apartment that registered it, the object's interface
//! asked (QueryInterface), in another a proxy (E_NOINTERFACE for an
//! interface with no marshaller), any number of times; a cookie it does
//! not have (never given, revoked) is E_INVALIDARG, as is
//! RevokeInterfaceFromGlobal's, which lets the object go.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::typeinfo::{read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const CO_E_NOTINITIALIZED: u64 = 0x8004_01F0;

/// {00000323-0000-0000-C000-000000000046}
pub const CLSID_STD_GLOBAL_INTERFACE_TABLE: [u8; 16] = [0x23, 3, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// {00000146-0000-0000-C000-000000000046}
const IID_IGLOBAL_INTERFACE_TABLE: [u8; 16] = [0x46, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

pub const METHODS: &[&str] = &["Git_QueryInterface", "Git_AddRef", "Git_Release", "Git_RegisterInterfaceInGlobal", "Git_RevokeInterfaceFromGlobal", "Git_GetInterfaceFromGlobal"];

/// What a cookie names: the object's IUnknown (a reference held), its
/// apartment and identity.
#[derive(Debug, Clone, Copy)]
struct Registered {
    unknown: u64,
    apartment: u32,
    identity: u64,
}

#[derive(Debug, Default)]
pub struct Table {
    object: u64,
    entries: BTreeMap<u32, Registered>,
    next: u32,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "Git_AddRef" | "Git_Release" => 1,
        "Git_RevokeInterfaceFromGlobal" => 2,
        "Git_QueryInterface" => 3,
        "Git_RegisterInterfaceInGlobal" | "Git_GetInterfaceFromGlobal" => 4,
        _ => return None,
    })
}

pub(super) fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// The process's table, made the first time.
fn object(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let existing = ctx.shared.borrow().ext.find::<Table>().map_or(0, |t| t.object);
    if existing != 0 {
        return existing;
    }
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size().max(8)) else { return 0 };
    crate::win32::set_vtable(ctx, memory, at, METHODS);
    ctx.shared.borrow_mut().ext.get_mut::<Table>().object = u64::from(at);
    u64::from(at)
}

/// CoCreateInstance(CLSID_StdGlobalInterfaceTable, ..., riid, &out).
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, riid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let table = object(ctx, memory);
    if table == 0 {
        write_ptr(memory, out, 0);
        return E_OUTOFMEMORY;
    }
    query(ctx, memory, table, riid, out)
}

fn query(_ctx: &ApiContext, memory: &mut dyn GuestMemory, table: u64, riid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let iid = guid_at(memory, riid);
    if iid == super::psreg::IID_IUNKNOWN || iid == IID_IGLOBAL_INTERFACE_TABLE {
        write_ptr(memory, out, table);
        S_OK
    } else {
        write_ptr(memory, out, 0);
        E_NOINTERFACE
    }
}

/// QueryInterface of a program's object on this thread.
pub(super) fn query_direct(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> (u64, u64) {
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(32) else { return (E_OUTOFMEMORY, 0) };
    let at = u64::from(scratch);
    let _ = memory.write_bytes_at(at, iid);
    write_ptr(memory, at + 16, 0);
    let hr = super::typeinfo::call_method(memory, object, 0, &[at, at + 16]).map_or(E_NOINTERFACE, |v| v & 0xFFFF_FFFF);
    let interface = read_ptr(memory, at + 16);
    ctx.shared.borrow_mut().heap.free(scratch);
    (hr, if hr == S_OK { interface } else { 0 })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if !METHODS.contains(&name) {
        return None;
    }
    Some(match name {
        "Git_QueryInterface" => query(ctx, memory, a[0], a[1], a[2]),
        // The table lives as long as the process.
        "Git_AddRef" => 2,
        "Git_Release" => 1,
        "Git_RegisterInterfaceInGlobal" => register(ctx, memory, a[1], a[2], a[3]),
        "Git_RevokeInterfaceFromGlobal" => revoke(ctx, memory, a[1] as u32),
        _ => get(ctx, memory, a[1] as u32, a[2], a[3]),
    })
}

/// RegisterInterfaceInGlobal(unknown, riid, &cookie).
pub(super) fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, unknown: u64, riid: u64, out: u64) -> u64 {
    if unknown == 0 || riid == 0 || out == 0 {
        return E_INVALIDARG;
    }
    if super::objctx::apartment(ctx, memory.current_thread()).is_none() {
        return CO_E_NOTINITIALIZED;
    }
    // (Whatever the IID: the object is kept as IUnknown.)
    // A proxy: the object it calls, in its own apartment.
    let (held, apartment, identity) = match super::proxy::remarshal(ctx, memory, unknown, &super::psreg::IID_IUNKNOWN) {
        Some(Ok(found)) => found,
        Some(Err(hr)) => return hr,
        None => {
            let (hr, held) = query_direct(ctx, memory, unknown, &super::psreg::IID_IUNKNOWN);
            if held == 0 {
                return if hr == S_OK { E_NOINTERFACE } else { hr };
            }
            super::apartment::open(ctx, memory);
            (held, super::apartment::here(ctx, memory), held)
        }
    };
    let cookie = {
        let mut shared = ctx.shared.borrow_mut();
        let table = shared.ext.get_mut::<Table>();
        table.next += 1;
        let cookie = table.next * 0x100;
        table.entries.insert(cookie, Registered { unknown: held, apartment, identity });
        cookie
    };
    let _ = memory.write_bytes_at(out, &cookie.to_le_bytes());
    S_OK
}

/// RevokeInterfaceFromGlobal(cookie).
pub(super) fn revoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, cookie: u32) -> u64 {
    let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<Table>().entries.remove(&cookie) else { return E_INVALIDARG };
    let _ = super::typeinfo::call_method(memory, entry.unknown, 2, &[]);
    S_OK
}

/// Apartment `apartment` ended (#1674, `cbk git`): its objects' entries
/// are revoked, their references let go.
pub fn disconnect(ctx: &ApiContext, memory: &mut dyn GuestMemory, apartment: u32) {
    let gone: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(table) = shared.ext.find_mut::<Table>() else { return };
        let cookies: Vec<u32> = table.entries.iter().filter(|(_, e)| e.apartment == apartment).map(|(&c, _)| c).collect();
        cookies.iter().filter_map(|c| table.entries.remove(c)).map(|e| e.unknown).collect()
    };
    for unknown in gone {
        let _ = super::typeinfo::call_method(memory, unknown, 2, &[]);
    }
}

/// GetInterfaceFromGlobal(cookie, riid, &out).
pub(super) fn get(ctx: &ApiContext, memory: &mut dyn GuestMemory, cookie: u32, riid: u64, out: u64) -> u64 {
    if out == 0 || riid == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let Some(entry) = ctx.shared.borrow().ext.find::<Table>().and_then(|t| t.entries.get(&cookie).copied()) else { return E_INVALIDARG };
    let iid = guid_at(memory, riid);
    if super::apartment::here(ctx, memory) != entry.apartment {
        if let Some((hr, proxy)) = super::proxy::unmarshalled(ctx, memory, entry.unknown, entry.identity, entry.apartment, &super::psreg::IID_IUNKNOWN, &iid, false) {
            write_ptr(memory, out, proxy);
            return hr;
        }
    }
    let (hr, interface) = query_direct(ctx, memory, entry.unknown, &iid);
    write_ptr(memory, out, interface);
    if interface == 0 && hr == S_OK {
        E_NOINTERFACE
    } else {
        hr
    }
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
