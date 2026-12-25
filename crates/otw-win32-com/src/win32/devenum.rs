//! DirectShow's system device enumerator (`CLSID_SystemDeviceEnum`,
//! DEVENUM.DLL's class): `ICreateDevEnum::CreateClassEnumerator` lists
//! the devices of a category (video capture, audio capture, renderers,
//! codecs...) as monikers.
//!
//! OBS Studio's video and audio capture sources create it to list cameras
//! and microphones (#1971). OTW offers no DirectShow filters, so every
//! category is empty, and an empty category is what Windows answers for
//! one with no devices (measured, `scripts/windows-oracle/loop1966.cpp`,
//! round dshow): `S_FALSE` and a NULL enumerator, which a program takes as
//! "no devices" (a failure to create the class made OBS's sources fail).
//!
//! For 64-bit programs and 32-bit ones: the vtable and the interface
//! pointer are the process's pointer size; 32-bit callers' methods are
//! `stdcall`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{winrt::guid_bytes, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;

pub const CLSID: &str = "62BE5D10-60EB-11D0-BD3B-00A0C911CE86";
const IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const ICREATE_DEV_ENUM: &str = "29840822-5B84-11D0-BD3B-00A0C911CE86";

/// The methods, each with its parameters (`p` a pointer, `u` a number).
const METHODS: &[(&str, &str)] = &[("QueryInterface", "pp"), ("AddRef", ""), ("Release", ""), ("CreateClassEnumerator", "ppu")];

fn entry_name(method: &str) -> String {
    format!("DE_CreateDevEnum_{method}")
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    METHODS.iter().map(|(m, _)| entry_name(m)).collect()
}

fn parse(name: &str) -> Option<(&'static str, &'static str)> {
    let method = name.strip_prefix("DE_CreateDevEnum_")?;
    METHODS.iter().copied().find(|(m, _)| *m == method)
}

/// The arguments a 64-bit caller passes (`this` first).
pub fn arg_count(name: &str) -> Option<usize> {
    parse(name).map(|(_, spec)| 1 + spec.len())
}

/// The stack slots a 32-bit caller passes (`this` first).
pub fn arg_count32(name: &str) -> Option<usize> {
    arg_count(name)
}

pub fn is_class(clsid: &[u8]) -> bool {
    clsid == guid_bytes(CLSID)
}

#[derive(Default, Debug)]
pub struct State {
    vtable: u32,
    /// The enumerators handed out, with their reference counts.
    objects: HashMap<u32, u32>,
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let table = ctx.shared.borrow().ext.get::<State>().vtable;
    if table != 0 {
        return table;
    }
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * METHODS.len() as u32).unwrap_or(0);
    for (index, (method, _)) in METHODS.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(&entry_name(method))));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtable = table;
    table
}

/// A pointer written at the out pointer's whole address (a 64-bit
/// program's may be above 4 GiB).
fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        crate::win32::nt6::typeinfo::write_ptr(memory, at, value);
    }
}

fn answers(iid: &[u8]) -> bool {
    iid == guid_bytes(IUNKNOWN) || iid == guid_bytes(ICREATE_DEV_ENUM)
}

/// CoCreateInstance(CLSID_SystemDeviceEnum, ..., iid, &out): a new
/// enumerator.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER as u32;
    }
    if !answers(iid) {
        put_ptr(memory, u64::from(out), 0);
        return E_NOINTERFACE as u32;
    }
    let table = vtable(ctx, memory);
    let size = memory.ptr_size();
    let Some(va) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return 0x8007_000E };
    let _ = memory.write_ptr(va, u64::from(table));
    let _ = memory.write_ptr(va + size, 0);
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(va, 1);
    put_ptr(memory, u64::from(out), u64::from(va));
    S_OK as u32
}

/// A method called (`this` first, the arguments whole).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let (method, _) = parse(name)?;
    let count = arg_count(name)?;
    let this = a.first().copied().unwrap_or(0) as u32;
    // (The arguments after `this`, whole: `w`, so that no check takes them
    // for cut ones, #2028.)
    let w = |i: usize| a.get(i + 1).copied().unwrap_or(0);
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[devenum] ICreateDevEnum.{method}");
    }
    let Some(refs) = ctx.shared.borrow().ext.get::<State>().objects.get(&this).copied() else {
        return Some(ApiOutcome::wide(E_INVALIDARG, count));
    };
    let set_refs = |refs: u32| {
        ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(this, refs);
        u64::from(refs)
    };
    let value = match method {
        "QueryInterface" => {
            let wanted = memory.read_bytes_at(w(0), 16).unwrap_or_default();
            if w(1) == 0 {
                E_POINTER
            } else if answers(&wanted) {
                put_ptr(memory, w(1), u64::from(this));
                set_refs(refs + 1);
                S_OK
            } else {
                put_ptr(memory, w(1), 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => set_refs(refs + 1),
        // (The object's memory stays: a program calling it after its last
        // Release reads a vtable still there.)
        "Release" => set_refs(refs.saturating_sub(1)),
        // (category, &enumerator, flags): no category has a device.
        "CreateClassEnumerator" => {
            if w(1) == 0 {
                E_POINTER
            } else {
                put_ptr(memory, w(1), 0);
                S_FALSE
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

#[cfg(test)]
mod tests;
