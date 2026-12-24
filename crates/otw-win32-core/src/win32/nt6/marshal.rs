//! COM marshalling within the process (OLE32): `CoGetMarshalSizeMax`,
//! `CoMarshalInterface`, `CoUnmarshalInterface`, `CoReleaseMarshalData`,
//! `CoMarshalInterThreadInterfaceInStream`,
//! `CoGetInterfaceAndReleaseStream` and the free-threaded marshaler
//! (`CoCreateFreeThreadedMarshaler`), as measured on Windows
//! (`scripts/windows-oracle/com1607.c`, #1607).
//!
//! What is written to the stream is Windows' OBJREF: "MEOW", its kind and
//! the interface's IID, then for a standard one the STDOBJREF (flags, the
//! references handed over, OXID, OID, IPID) and an empty string array,
//! 68 bytes; for an object with its own IMarshal the class that
//! unmarshals it, the size its GetMarshalSizeMax gave and what its
//! MarshalInterface wrote. A standard OBJREF names an entry of this
//! process's table holding the interface (and a reference to it):
//! unmarshalled in its apartment, it gives the object's own interface; in
//! another apartment a proxy whose calls run in the object's (`proxy`,
//! `apartment`, #1622). An interface with no marshaller is refused
//! (REGDB_E_IIDNOTREG, `psreg`). An OBJREF of another process is not
//! connected (CO_E_OBJNOTCONNECTED).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_FAIL: u64 = 0x8000_4005;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const CO_E_NOTINITIALIZED: u64 = 0x8004_01F0;
const CO_E_OBJNOTCONNECTED: u64 = 0x8004_01FD;
const STG_E_READFAULT: u64 = 0x8003_001E;
const RPC_E_INVALID_OBJREF: u64 = 0x8001_011D;

const MEOW: u32 = 0x574F_454D;
const OBJREF_STANDARD: u32 = 1;
const OBJREF_CUSTOM: u32 = 4;

const MSHCTX_INPROC: u32 = 3;
const MSHLFLAGS_NORMAL: u32 = 0;
const MSHLFLAGS_TABLESTRONG: u32 = 1;
const MSHLFLAGS_TABLEWEAK: u32 = 2;

/// {xxxxxxxx-0000-0000-C000-000000000046}
const fn ole_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
const IID_IUNKNOWN: [u8; 16] = ole_guid(0);
const IID_IMARSHAL: [u8; 16] = ole_guid(3);
/// CLSID_InProcFreeMarshaler: what the free-threaded marshaler names for
/// an in-process marshal.
const CLSID_INPROC_FREE_MARSHALER: [u8; 16] = ole_guid(0x33A);
/// What it names for any other (Windows' answer; its data is then a
/// standard OBJREF).
const CLSID_FTM_OTHER: [u8; 16] = ole_guid(0x359);

/// What CoGetMarshalSizeMax answers for a standard marshal: in the
/// process or to another machine, and to another process. (Windows'
/// counts the machine's bindings too: 218 and 293 on another runner.)
const STANDARD_SIZE: u32 = 216;
const STANDARD_SIZE_LOCAL: u32 = 291;
/// What it adds to an object's own IMarshal::GetMarshalSizeMax.
const CUSTOM_OVERHEAD: u32 = 88;
/// The free-threaded marshaler's data: flags, the pointer (8 bytes in
/// either kind of process), the process's secret.
const FTM_DATA: u32 = 28;

/// The OXID of this process's OBJREFs: "OTW" and the process ID.
const OXID_TAG: u64 = 0x4F54_5700_0000_0000;

/// The free-threaded marshaler's two interfaces' methods.
pub const FTM_UNKNOWN: &[&str] = &["FtmUnk_QueryInterface", "FtmUnk_AddRef", "FtmUnk_Release"];
pub const FTM_MARSHAL: &[&str] = &[
    "Ftm_QueryInterface",
    "Ftm_AddRef",
    "Ftm_Release",
    "Ftm_GetUnmarshalClass",
    "Ftm_GetMarshalSizeMax",
    "Ftm_MarshalInterface",
    "Ftm_UnmarshalInterface",
    "Ftm_ReleaseMarshalData",
    "Ftm_DisconnectObject",
];

/// Every method, for the process image's entry points.
pub fn methods() -> impl Iterator<Item = &'static &'static str> {
    FTM_UNKNOWN.iter().chain(FTM_MARSHAL)
}

/// An interface marshalled the standard way: which, in which apartment, of
/// which object (its IUnknown there).
#[derive(Debug, Clone, Copy)]
struct Entry {
    interface: u64,
    iid: [u8; 16],
    flags: u32,
    apartment: u32,
    identity: u64,
}

/// What a standard OBJREF names: the process (None: not OTW's), the entry
/// of its table, the object and its apartment there, whether it hands
/// over the entry's reference (a normal marshal: public references), and
/// whether the entry is a proxy's of another process (#1673: marshalled
/// on, the entry is not the data's to let go).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named {
    pub pid: Option<u32>,
    pub id: u64,
    pub identity: u64,
    pub apartment: u32,
    pub normal: bool,
    pub borrowed: bool,
}

/// STDOBJREF flags: a weak table entry's; a proxy's entry marshalled on
/// (SORF_NOPING's bit, OTW's meaning).
const SORF_WEAK: u32 = 1;
const SORF_BORROWED: u32 = 0x1000;

/// A free-threaded marshaler: whose it is and its own references.
#[derive(Debug, Clone, Copy)]
struct Ftm {
    outer: u64,
    refs: u32,
}

/// The process's marshalled interfaces and free-threaded marshalers.
#[derive(Debug, Default)]
pub struct Marshalled {
    entries: BTreeMap<u64, Entry>,
    next: u64,
    ftms: BTreeMap<u64, Ftm>,
}

use std::collections::BTreeMap;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CoReleaseMarshalData" => 1,
        "CoCreateFreeThreadedMarshaler" => 2,
        "CoUnmarshalInterface" | "CoMarshalInterThreadInterfaceInStream" | "CoGetInterfaceAndReleaseStream" => 3,
        "CoGetMarshalSizeMax" | "CoMarshalInterface" => 6,
        "FtmUnk_AddRef" | "FtmUnk_Release" | "Ftm_AddRef" | "Ftm_Release" => 1,
        "Ftm_ReleaseMarshalData" | "Ftm_DisconnectObject" => 2,
        "FtmUnk_QueryInterface" | "Ftm_QueryInterface" => 3,
        "Ftm_UnmarshalInterface" => 4,
        "Ftm_GetUnmarshalClass" | "Ftm_GetMarshalSizeMax" | "Ftm_MarshalInterface" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        "CoGetMarshalSizeMax" => size_max(ctx, memory, a[0], a[1], a[2], p(3), p(5)),
        "CoMarshalInterface" => marshal(ctx, memory, a[0], a[1], a[2], p(3), a[4], p(5)),
        "CoUnmarshalInterface" => unmarshal(ctx, memory, a[0], a[1], a[2]),
        "CoReleaseMarshalData" => release_data(ctx, memory, a[0]),
        "CoMarshalInterThreadInterfaceInStream" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let _ = put_ptr(memory, a[2], 0);
            let Some(stream) = new_stream(ctx, memory) else {
                return Some(E_OUTOFMEMORY);
            };
            in_thread_stream(ctx, memory, stream, a[0], a[1], a[2])
        }
        "CoGetInterfaceAndReleaseStream" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let result = unmarshal(ctx, memory, a[0], a[1], a[2]);
            release(ctx, memory, a[0]);
            result
        }
        "CoCreateFreeThreadedMarshaler" => create_ftm(ctx, memory, a[0], a[1]),
        "FtmUnk_QueryInterface" => ftm_query(ctx, memory, a[0], a[1], a[2]),
        "FtmUnk_AddRef" => ftm_refs(ctx, a[0], 1),
        "FtmUnk_Release" => ftm_refs(ctx, a[0], -1),
        _ if name.starts_with("Ftm_") => {
            let object = a[0].wrapping_sub(u64::from(memory.ptr_size()));
            let outer = ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().ftms.get(&object)?.outer;
            match name {
                // IUnknown's: the outer object's.
                "Ftm_QueryInterface" | "Ftm_AddRef" | "Ftm_Release" => {
                    let slot = FTM_MARSHAL.iter().position(|m| *m == name).unwrap_or(0) as u32;
                    let count = arg_count(name).unwrap_or(1).min(a.len());
                    ocall(ctx, memory, outer, slot, &a[1..count])
                }
                "Ftm_GetUnmarshalClass" => {
                    let clsid = if p(3) == MSHCTX_INPROC { CLSID_INPROC_FREE_MARSHALER } else { CLSID_FTM_OTHER };
                    if a[6] == 0 {
                        return Some(E_INVALIDARG);
                    }
                    let _ = memory.write_bytes_at(a[6], &clsid);
                    S_OK
                }
                "Ftm_GetMarshalSizeMax" => {
                    if a[6] == 0 {
                        return Some(E_INVALIDARG);
                    }
                    let size = if p(3) == MSHCTX_INPROC { FTM_DATA } else { STANDARD_SIZE };
                    let _ = memory.write_bytes_at(a[6], &size.to_le_bytes());
                    S_OK
                }
                "Ftm_MarshalInterface" => ftm_marshal(ctx, memory, a[1], a[2], a[3], p(4), p(6)),
                "Ftm_UnmarshalInterface" => ftm_unmarshal(ctx, memory, a[1], a[2], a[3], None),
                "Ftm_ReleaseMarshalData" => ftm_release(ctx, memory, a[1]),
                "Ftm_DisconnectObject" => S_OK,
                _ => return None,
            }
        }
        _ => return None,
    })
}

// ── Guest memory and calls ──

fn ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let mut bytes = [0u8; 8];
    if let Some(read) = memory.read_bytes_at(at, size) {
        bytes[..size].copy_from_slice(&read);
    }
    u64::from_le_bytes(bytes)
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) -> Option<()> {
    let size = memory.ptr_size() as usize;
    memory.write_bytes_at(at, &value.to_le_bytes()[..size])
}

fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// Method `slot` of a COM object: its HRESULT (or count).
fn vcall(memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    let size = u64::from(memory.ptr_size());
    let vtable = ptr(memory, object);
    let function = ptr(memory, vtable + u64::from(slot) * size);
    let all: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).collect();
    memory.call_guest_at(function, &all).map_or(E_FAIL, |value| value & 0xFFFF_FFFF)
}

/// Method `slot` of a COM object, this process's free-threaded
/// marshalers' called here at once (their vtables are the subsystem's
/// own entry points).
fn ocall(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    let size = u64::from(memory.ptr_size());
    let own = {
        let mut shared = ctx.shared.borrow_mut();
        let ftms = &shared.ext.get_mut::<Marshalled>().ftms;
        if ftms.contains_key(&object) {
            Some(FTM_UNKNOWN)
        } else if ftms.contains_key(&object.wrapping_sub(size)) {
            Some(FTM_MARSHAL)
        } else {
            None
        }
    };
    if let Some(name) = own.and_then(|names| names.get(slot as usize)) {
        let mut all: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).collect();
        all.resize(arg_count(name).unwrap_or(1).max(all.len()), 0);
        return call(ctx, memory, name, &all).unwrap_or(E_FAIL);
    }
    vcall(memory, object, slot, args)
}

/// Guest memory for a call's in and out values, freed when dropped.
struct Scratch<'a> {
    ctx: &'a ApiContext,
    at: u32,
}

impl<'a> Scratch<'a> {
    fn new(ctx: &'a ApiContext, size: u32) -> Option<Self> {
        let at = ctx.shared.borrow_mut().heap.alloc(size.max(16))?;
        Some(Self { ctx, at })
    }
    fn va(&self, offset: u32) -> u64 {
        u64::from(self.at + offset)
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        self.ctx.shared.borrow_mut().heap.free(self.at);
    }
}

/// QueryInterface of `object` for `iid` (16 bytes): its HRESULT and the
/// interface (0 if none).
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> (u64, u64) {
    let Some(scratch) = Scratch::new(ctx, 32) else {
        return (E_OUTOFMEMORY, 0);
    };
    let _ = memory.write_bytes_at(scratch.va(0), iid);
    let _ = put_ptr(memory, scratch.va(16), 0);
    let hr = ocall(ctx, memory, object, 0, &[scratch.va(0), scratch.va(16)]);
    let interface = ptr(memory, scratch.va(16));
    (hr, if hr == S_OK { interface } else { 0 })
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if object != 0 {
        ocall(ctx, memory, object, 2, &[]);
    }
}

/// IStream::Read of exactly `len` bytes: STG_E_READFAULT when the stream
/// has fewer.
fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, len: u32) -> Result<Vec<u8>, u64> {
    let scratch = Scratch::new(ctx, len + 4).ok_or(E_OUTOFMEMORY)?;
    let _ = memory.write_bytes_at(scratch.va(len), &[0; 4]);
    let hr = vcall(memory, stream, 3, &[scratch.va(0), u64::from(len), scratch.va(len)]);
    let done = memory.read_bytes_at(scratch.va(len), 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if hr & 0x8000_0000 != 0 && done < len {
        return Err(hr);
    }
    if done < len {
        return Err(STG_E_READFAULT);
    }
    memory.read_bytes_at(scratch.va(0), len as usize).ok_or(STG_E_READFAULT)
}

/// IStream::Write of `bytes`.
fn write(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> u64 {
    let Some(scratch) = Scratch::new(ctx, bytes.len() as u32 + 4) else {
        return E_OUTOFMEMORY;
    };
    let len = bytes.len() as u32;
    let _ = memory.write_bytes_at(scratch.va(0), bytes);
    vcall(memory, stream, 4, &[scratch.va(0), u64::from(len), scratch.va(len)])
}

/// IStream::Seek(offset, origin, NULL): a LARGE_INTEGER by value, two
/// stack slots for a 32-bit stream.
fn seek(memory: &mut dyn GuestMemory, stream: u64, offset: i64, origin: u32) -> u64 {
    if memory.ptr_size() == 4 {
        vcall(memory, stream, 5, &[offset as u64 & 0xFFFF_FFFF, (offset as u64) >> 32, u64::from(origin), 0])
    } else {
        vcall(memory, stream, 5, &[offset as u64, u64::from(origin), 0])
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn guid_of(bytes: &[u8], at: usize) -> [u8; 16] {
    let mut guid = [0u8; 16];
    guid.copy_from_slice(&bytes[at..at + 16]);
    guid
}

fn initialized(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    super::objctx::apartment(ctx, memory.current_thread()).is_some()
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// The process's secret, which its free-threaded marshaler's data carries.
fn secret(ctx: &ApiContext) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(b"OTW!");
    bytes[4..8].copy_from_slice(&pid(ctx).to_le_bytes());
    bytes[8..].copy_from_slice(b"FreeThrd");
    bytes
}

/// The object's own IMarshal, if it has one (released by the caller).
fn own_marshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u64 {
    query(ctx, memory, object, &IID_IMARSHAL).1
}

/// Whether `marshal` is the IMarshal of one of this process's
/// free-threaded marshalers.
fn is_ftm(ctx: &ApiContext, memory: &dyn GuestMemory, marshal: u64) -> bool {
    let object = marshal.wrapping_sub(u64::from(memory.ptr_size()));
    ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().ftms.contains_key(&object)
}

fn context_ok(context: u32) -> bool {
    context <= 5
}

fn flags_ok(flags: u32) -> bool {
    flags & !0x7F == 0
}

// ── The functions ──

/// CoGetMarshalSizeMax(&size, riid, object, context, reserved, flags).
fn size_max(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64, riid: u64, object: u64, context: u32, flags: u32) -> u64 {
    if size == 0 || object == 0 || riid == 0 || !context_ok(context) || !flags_ok(flags) {
        return E_INVALIDARG;
    }
    if !initialized(ctx, memory) {
        let _ = memory.write_bytes_at(size, &[0; 4]);
        return CO_E_NOTINITIALIZED;
    }
    let marshal = own_marshal(ctx, memory, object);
    let total = if marshal != 0 {
        let Some(scratch) = Scratch::new(ctx, 4) else {
            release(ctx, memory, marshal);
            return E_OUTOFMEMORY;
        };
        let _ = memory.write_bytes_at(scratch.va(0), &[0; 4]);
        let hr = ocall(ctx, memory, marshal, 4, &[riid, object, u64::from(context), 0, u64::from(flags), scratch.va(0)]);
        release(ctx, memory, marshal);
        if hr != S_OK {
            return hr;
        }
        let own = memory.read_bytes_at(scratch.va(0), 4).map_or(0, |b| u32_at(&b, 0));
        own + CUSTOM_OVERHEAD
    } else if context <= 1 {
        STANDARD_SIZE_LOCAL
    } else {
        STANDARD_SIZE
    };
    let _ = memory.write_bytes_at(size, &total.to_le_bytes());
    S_OK
}

/// CoMarshalInterface(stream, riid, object, context, context data, flags).
#[allow(clippy::too_many_arguments)]
fn marshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, riid: u64, object: u64, context: u32, context_data: u64, flags: u32) -> u64 {
    if !initialized(ctx, memory) {
        return CO_E_NOTINITIALIZED;
    }
    if stream == 0 || object == 0 || riid == 0 || !context_ok(context) || !flags_ok(flags) {
        return E_INVALIDARG;
    }
    let iid = guid_at(memory, riid);
    // A proxy of another process's object: an OBJREF naming its entry
    // there (#1673).
    if let Some(bytes) = super::xcall::remote_objref(ctx, memory, object, &iid) {
        return match bytes {
            Ok(bytes) => write(ctx, memory, stream, &bytes),
            Err(hr) => hr,
        };
    }
    // A proxy: the object it calls, in its own apartment (#1622).
    if let Some(found) = super::proxy::remarshal(ctx, memory, object, &iid) {
        return match found {
            Ok((interface, apartment, identity)) => standard_marshal(ctx, memory, stream, &iid, interface, flags, Some((apartment, identity))),
            Err(hr) => hr,
        };
    }
    let (hr, interface) = query(ctx, memory, object, &iid);
    if hr != S_OK || interface == 0 {
        return if hr == S_OK { E_NOINTERFACE } else { hr };
    }
    let marshal = own_marshal(ctx, memory, object);
    // The free-threaded marshaler marshals out of the process the
    // standard way.
    if marshal != 0 && !(is_ftm(ctx, memory, marshal) && context != MSHCTX_INPROC) {
        release(ctx, memory, interface);
        let result = custom_marshal(ctx, memory, marshal, stream, riid, &iid, object, context, context_data, flags);
        release(ctx, memory, marshal);
        return result;
    }
    release(ctx, memory, marshal);
    standard_marshal(ctx, memory, stream, &iid, interface, flags, None)
}

/// The OBJREF of an object with its own IMarshal.
#[allow(clippy::too_many_arguments)]
fn custom_marshal(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    marshal: u64,
    stream: u64,
    riid: u64,
    iid: &[u8; 16],
    object: u64,
    context: u32,
    context_data: u64,
    flags: u32,
) -> u64 {
    let Some(scratch) = Scratch::new(ctx, 20) else {
        return E_OUTOFMEMORY;
    };
    let (context, flags) = (u64::from(context), u64::from(flags));
    let hr = ocall(ctx, memory, marshal, 3, &[riid, object, context, context_data, flags, scratch.va(0)]);
    if hr != S_OK {
        return hr;
    }
    let hr = ocall(ctx, memory, marshal, 4, &[riid, object, context, context_data, flags, scratch.va(16)]);
    if hr != S_OK {
        return hr;
    }
    let clsid = guid_at(memory, scratch.va(0));
    let size = memory.read_bytes_at(scratch.va(16), 4).map_or(0, |b| u32_at(&b, 0));
    let mut header = Vec::with_capacity(48);
    header.extend_from_slice(&MEOW.to_le_bytes());
    header.extend_from_slice(&OBJREF_CUSTOM.to_le_bytes());
    header.extend_from_slice(iid);
    header.extend_from_slice(&clsid);
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(&size.to_le_bytes());
    let hr = write(ctx, memory, stream, &header);
    if hr != S_OK {
        return hr;
    }
    ocall(ctx, memory, marshal, 5, &[stream, riid, object, context, context_data, flags])
}

/// A standard OBJREF naming a new entry that holds `interface` (and its
/// reference): of the caller's apartment, or of `origin` (a proxy's
/// object: its apartment and identity). An interface with no marshaller
/// is refused (REGDB_E_IIDNOTREG, as on Windows, #1622).
fn standard_marshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, iid: &[u8; 16], interface: u64, flags: u32, origin: Option<(u32, u64)>) -> u64 {
    let (id, bytes) = match standard_objref(ctx, memory, iid, interface, flags, origin) {
        Ok(made) => made,
        Err(hr) => return hr,
    };
    let hr = write(ctx, memory, stream, &bytes);
    if hr != S_OK {
        ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().entries.remove(&id);
        release(ctx, memory, interface);
    }
    hr
}

/// A new entry holding `interface` (and its reference) and the standard
/// OBJREF naming it: of the caller's apartment, or of `origin`. An
/// interface with no marshaller: REGDB_E_IIDNOTREG, its reference let go.
fn standard_objref(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8; 16], interface: u64, flags: u32, origin: Option<(u32, u64)>) -> Result<(u64, Vec<u8>), u64> {
    if !super::psreg::has_marshaller(ctx, iid) {
        release(ctx, memory, interface);
        return Err(super::psreg::REGDB_E_IIDNOTREG);
    }
    let (apartment, identity) = match origin {
        Some(origin) => origin,
        None => {
            // (Its calls from other apartments come through the
            // apartment's channel window.)
            super::apartment::open(ctx, memory);
            (super::apartment::here(ctx, memory), super::proxy::identity_of(ctx, memory, interface))
        }
    };
    let id = add_entry(ctx, Entry { interface, iid: *iid, flags, apartment, identity });
    super::xcall::exported(ctx, apartment);
    let named = Named { pid: Some(pid(ctx)), id, identity, apartment, normal: flags & 3 == MSHLFLAGS_NORMAL, borrowed: false };
    Ok((id, objref(iid, &named, flags & 3 == MSHLFLAGS_TABLEWEAK)))
}

fn add_entry(ctx: &ApiContext, entry: Entry) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let table = shared.ext.get_mut::<Marshalled>();
    table.next += 1;
    let id = table.next;
    table.entries.insert(id, entry);
    id
}

/// The standard OBJREF of `named` (an interface `iid`): "MEOW", its kind
/// and IID, the STDOBJREF (flags: 1 for a weak table entry; the references
/// a normal marshal hands over, 5; the OXID: "OTW" and the process; the
/// OID: the object; the IPID: the entry, the process and the apartment),
/// no bindings. 68 bytes.
pub fn objref(iid: &[u8; 16], named: &Named, weak: bool) -> Vec<u8> {
    let pid = named.pid.unwrap_or(0);
    let mut bytes = Vec::with_capacity(68);
    bytes.extend_from_slice(&MEOW.to_le_bytes());
    bytes.extend_from_slice(&OBJREF_STANDARD.to_le_bytes());
    bytes.extend_from_slice(iid);
    let flags = if weak { SORF_WEAK } else { 0 } | if named.borrowed { SORF_BORROWED } else { 0 };
    bytes.extend_from_slice(&flags.to_le_bytes());
    bytes.extend_from_slice(&(if named.normal { 5u32 } else { 0 }).to_le_bytes());
    bytes.extend_from_slice(&(OXID_TAG | u64::from(pid)).to_le_bytes());
    bytes.extend_from_slice(&named.identity.to_le_bytes());
    bytes.extend_from_slice(&named.id.to_le_bytes());
    bytes.extend_from_slice(&pid.to_le_bytes());
    bytes.extend_from_slice(&named.apartment.to_le_bytes());
    // DUALSTRINGARRAY: no bindings.
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

/// What the 40 bytes of a STDOBJREF name.
fn named(bytes: &[u8]) -> Named {
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or_default());
    let oxid = u64_at(8);
    Named {
        pid: (oxid & 0xFFFF_FFFF_0000_0000 == OXID_TAG).then_some(oxid as u32),
        id: u64_at(24),
        identity: u64_at(16),
        apartment: u32_at(bytes, 36),
        normal: u32_at(bytes, 4) != 0,
        borrowed: u32_at(bytes, 0) & SORF_BORROWED != 0,
    }
}

/// What an OBJREF's first 24 bytes say: its kind and IID.
fn header(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<(u32, [u8; 16]), u64> {
    let bytes = read(ctx, memory, stream, 24)?;
    let kind = u32_at(&bytes, 4);
    if u32_at(&bytes, 0) != MEOW || !matches!(kind, OBJREF_STANDARD | OBJREF_CUSTOM) {
        return Err(RPC_E_INVALID_OBJREF);
    }
    Ok((kind, guid_of(&bytes, 8)))
}

/// The rest of a standard OBJREF: what it names, and how many bytes it took
/// (with its header's).
fn standard_rest(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<(Named, u32), u64> {
    let bytes = read(ctx, memory, stream, 44)?;
    let strings = u16::from_le_bytes([bytes[40], bytes[41]]);
    if strings > 0 {
        read(ctx, memory, stream, u32::from(strings) * 2)?;
    }
    Ok((named(&bytes), 24 + 44 + u32::from(strings) * 2))
}

/// The entry `named` names, if it is this process's.
fn own_entry(ctx: &ApiContext, named: &Named) -> Option<u64> {
    (named.pid == Some(pid(ctx))).then_some(named.id)
}

/// The rest of a custom OBJREF's header: the unmarshalling class and the
/// size of its data.
fn custom_rest(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<([u8; 16], u32), u64> {
    let bytes = read(ctx, memory, stream, 24)?;
    Ok((guid_of(&bytes, 0), u32_at(&bytes, 20)))
}

/// An instance of a custom OBJREF's class, as IMarshal (CoCreateInstance,
/// in the process): its HRESULT and the interface.
fn unmarshaler(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16]) -> (u64, u64) {
    let Some(scratch) = Scratch::new(ctx, 40) else {
        return (E_OUTOFMEMORY, 0);
    };
    let _ = memory.write_bytes_at(scratch.va(0), clsid);
    let _ = memory.write_bytes_at(scratch.va(16), &IID_IMARSHAL);
    let _ = put_ptr(memory, scratch.va(32), 0);
    let at = |offset: u32| scratch.at + offset;
    let hr = super::win32(ctx, memory, "ole32.dll", "CoCreateInstance", &[at(0), 0, 1, at(16), at(32)]);
    let object = ptr(memory, scratch.va(32));
    (u64::from(hr), if hr == 0 { object } else { 0 })
}

/// CoUnmarshalInterface(stream, riid, &out).
fn unmarshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, riid: u64, out: u64) -> u64 {
    if stream == 0 || out == 0 || riid == 0 {
        return E_INVALIDARG;
    }
    let _ = put_ptr(memory, out, 0);
    if !initialized(ctx, memory) {
        return CO_E_NOTINITIALIZED;
    }
    let wanted = guid_at(memory, riid);
    match unmarshal_from(ctx, memory, stream, &wanted, out) {
        Ok(hr) | Err(hr) => hr,
    }
}

fn unmarshal_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, wanted: &[u8; 16], out: u64) -> Result<u64, u64> {
    let (kind, iid) = header(ctx, memory, stream)?;
    // IID_NULL: the interface that was marshalled.
    let target = if *wanted == [0; 16] { iid } else { *wanted };
    if kind == OBJREF_CUSTOM {
        let (clsid, size) = custom_rest(ctx, memory, stream)?;
        if clsid == CLSID_INPROC_FREE_MARSHALER {
            return Ok(ftm_unmarshal(ctx, memory, stream, 0, out, Some(target)));
        }
        let (hr, marshal) = unmarshaler(ctx, memory, &clsid);
        if marshal == 0 {
            // Its data passed over.
            seek(memory, stream, i64::from(size), 1);
            return Err(if hr == S_OK { E_NOINTERFACE } else { hr });
        }
        let Some(scratch) = Scratch::new(ctx, 16) else {
            release(ctx, memory, marshal);
            return Err(E_OUTOFMEMORY);
        };
        let _ = memory.write_bytes_at(scratch.va(0), &target);
        let hr = ocall(ctx, memory, marshal, 6, &[stream, scratch.va(0), out]);
        release(ctx, memory, marshal);
        return Ok(hr);
    }
    let (named, taken) = standard_rest(ctx, memory, stream)?;
    match named.pid {
        Some(other) if other != pid(ctx) => {
            // Another process's (#1673): a proxy whose calls go there.
            return match super::xcall::unmarshal(ctx, memory, &named, &iid, &target) {
                Some((hr, proxy)) => {
                    let _ = put_ptr(memory, out, proxy);
                    Ok(hr)
                }
                // (The thread came off the CPU asking that process: the
                // call is made again, and reads the OBJREF again.)
                None => {
                    seek(memory, stream, -i64::from(taken), 1);
                    Ok(S_OK)
                }
            };
        }
        Some(_) => {}
        None => return Err(CO_E_OBJNOTCONNECTED),
    }
    local_unmarshal(ctx, memory, &named, &iid, &target, out)
}

/// Data `named` of this process's (an interface `iid`) had as `target` at
/// `out`.
fn local_unmarshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, named: &Named, iid: &[u8; 16], target: &[u8; 16], out: u64) -> Result<u64, u64> {
    let (id, iid, target) = (named.id, *iid, *target);
    let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().entries.get(&id).copied() else {
        return Err(CO_E_OBJNOTCONNECTED);
    };
    // (An OBJREF another process made of a proxy of this one's object
    // hands over no reference.)
    let normal = entry.flags & 3 == MSHLFLAGS_NORMAL && named.normal;
    // Of an apartment that ended (its reference let go): a proxy whose
    // calls fail (#1674).
    if entry.interface == 0 {
        if normal {
            ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().entries.remove(&id);
        }
        let proxy = super::proxy::add(ctx, memory, super::proxy::Proxy::new(0, target, entry.apartment, entry.identity));
        let _ = put_ptr(memory, out, proxy);
        return Ok(if proxy == 0 { E_OUTOFMEMORY } else { S_OK });
    }
    // Had in another apartment: a proxy, its calls run in the object's
    // (#1622).
    if super::apartment::here(ctx, memory) != entry.apartment {
        if let Some((hr, proxy)) = super::proxy::unmarshalled(ctx, memory, entry.interface, entry.identity, entry.apartment, &iid, &target, normal) {
            if normal {
                ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().entries.remove(&id);
            }
            let _ = put_ptr(memory, out, proxy);
            return Ok(hr);
        }
    }
    let (hr, interface) = query(ctx, memory, entry.interface, &target);
    let _ = put_ptr(memory, out, interface);
    // A normal marshal is had once: its entry and reference go, whether
    // the interface was there or not.
    if normal {
        ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().entries.remove(&id);
        release(ctx, memory, entry.interface);
    }
    Ok(if hr == S_OK && interface == 0 { E_NOINTERFACE } else { hr })
}

/// Apartment `apartment` ended (#1674): the references its marshalled
/// data holds are let go; the data still unmarshals, to a proxy whose
/// calls fail.
pub fn disconnect(ctx: &ApiContext, memory: &mut dyn GuestMemory, apartment: u32) {
    let held: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let table = shared.ext.get_mut::<Marshalled>();
        table.entries.values_mut().filter(|e| e.apartment == apartment && e.interface != 0).map(|e| std::mem::take(&mut e.interface)).collect()
    };
    for interface in held {
        release(ctx, memory, interface);
    }
}

/// CoDisconnectObject(object, reserved), as measured on Windows (com1622.c
/// round `xp`, #1673): the references the object's marshalled data and
/// stubs hold are let go at once; its proxies, in other processes and
/// apartments, fail their calls with RPC_E_DISCONNECTED from now on.
pub fn disconnect_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u64 {
    if object == 0 {
        return E_INVALIDARG;
    }
    let identity = super::proxy::identity_of(ctx, memory, object);
    let held: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let table = shared.ext.get_mut::<Marshalled>();
        table.entries.values_mut().filter(|e| e.identity == identity && e.interface != 0).map(|e| std::mem::take(&mut e.interface)).collect()
    };
    for interface in held {
        release(ctx, memory, interface);
    }
    super::proxy::disconnect_object(ctx, memory, identity);
    S_OK
}

// ── For calls from other processes (#1673) ──

/// `object`'s Release (a proxy's or OTW's own object's too).
pub fn release_any(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    release(ctx, memory, object);
}

/// `object`'s QueryInterface for `iid`: its HRESULT and the interface.
pub fn query_any(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> (u64, u64) {
    query(ctx, memory, object, iid)
}

/// Entry `id` of this process: its interface (0 once let go), IID,
/// apartment and object.
pub fn entry_of(ctx: &ApiContext, id: u64) -> Option<(u64, [u8; 16], u32, u64)> {
    let shared = ctx.shared.borrow();
    let entry = shared.ext.find::<Marshalled>()?.entries.get(&id)?;
    Some((entry.interface, entry.iid, entry.apartment, entry.identity))
}

/// A new entry of a normal marshal holding `interface` (its reference
/// taken), an interface `iid` of the object `identity` of `apartment`, for
/// another process: what names it.
pub fn export(ctx: &ApiContext, iid: &[u8; 16], interface: u64, apartment: u32, identity: u64) -> Named {
    let id = add_entry(ctx, Entry { interface, iid: *iid, flags: MSHLFLAGS_NORMAL, apartment, identity });
    super::xcall::exported(ctx, apartment);
    Named { pid: Some(pid(ctx)), id, identity, apartment, normal: true, borrowed: false }
}

/// A table-strong entry of the caller's apartment holding `object`'s
/// interface `iid` (a reference of its own), for any process to have
/// (#1793: a class object registered for other processes; #1794: an object
/// in the running object table): its id and the OBJREF naming it. Let go
/// with [`let_go`] (`data`).
pub fn table_entry(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> Result<(u64, Vec<u8>), u64> {
    let (hr, interface) = query(ctx, memory, object, iid);
    if hr != S_OK || interface == 0 {
        return Err(if hr == S_OK { E_NOINTERFACE } else { hr });
    }
    standard_objref(ctx, memory, iid, interface, MSHLFLAGS_TABLESTRONG, None)
}

/// Entry `id` let go by the process that held it: a normal marshal's with
/// its reference; with `data` (CoReleaseMarshalData) a table marshal's too.
pub fn let_go(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, data: bool) {
    let entry = {
        let mut shared = ctx.shared.borrow_mut();
        let table = shared.ext.get_mut::<Marshalled>();
        match table.entries.get(&id) {
            Some(entry) if data || entry.flags & 3 == MSHLFLAGS_NORMAL => table.entries.remove(&id),
            _ => None,
        }
    };
    if let Some(entry) = entry {
        release(ctx, memory, entry.interface);
    }
}

/// The OBJREF that hands another process `object`'s interface `iid` (an
/// entry with a reference of its own; another process's proxy: its entry
/// there, no reference handed over). Nothing for NULL.
pub fn objref_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> Result<Vec<u8>, u64> {
    if object == 0 {
        return Ok(Vec::new());
    }
    if let Some(bytes) = super::xcall::remote_objref(ctx, memory, object, iid) {
        return bytes;
    }
    if let Some(found) = super::proxy::remarshal(ctx, memory, object, iid) {
        let (interface, apartment, identity) = found?;
        return standard_objref(ctx, memory, iid, interface, MSHLFLAGS_NORMAL, Some((apartment, identity))).map(|(_, bytes)| bytes);
    }
    let (hr, interface) = query(ctx, memory, object, iid);
    if hr != S_OK || interface == 0 {
        return Err(if hr == S_OK { E_NOINTERFACE } else { hr });
    }
    standard_objref(ctx, memory, iid, interface, MSHLFLAGS_NORMAL, None).map(|(_, bytes)| bytes)
}

/// The interface the OBJREF `bytes` (one `objref_of` made) names, as this
/// process has it (with a reference): its own object, or a proxy. 0 for
/// none.
pub fn import(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> Result<u64, u64> {
    if bytes.is_empty() {
        return Ok(0);
    }
    if bytes.len() < 68 || u32_at(bytes, 0) != MEOW || u32_at(bytes, 4) != OBJREF_STANDARD {
        return Err(RPC_E_INVALID_OBJREF);
    }
    let iid = guid_of(bytes, 8);
    let named = named(&bytes[24..64]);
    match named.pid {
        Some(other) if other != pid(ctx) => match super::xcall::unmarshal(ctx, memory, &named, &iid, &iid) {
            Some((S_OK, proxy)) => Ok(proxy),
            Some((hr, _)) => Err(hr),
            None => Err(E_FAIL),
        },
        Some(_) => {
            let scratch = Scratch::new(ctx, 8).ok_or(E_OUTOFMEMORY)?;
            let _ = put_ptr(memory, scratch.va(0), 0);
            let hr = local_unmarshal(ctx, memory, &named, &iid, &iid, scratch.va(0))?;
            let interface = ptr(memory, scratch.va(0));
            if hr == S_OK {
                Ok(interface)
            } else {
                Err(hr)
            }
        }
        None => Err(CO_E_OBJNOTCONNECTED),
    }
}

/// What the standard OBJREF `bytes` (one of [`objref`]'s) names, and its
/// IID.
pub fn named_of(bytes: &[u8]) -> Option<([u8; 16], Named)> {
    if bytes.len() < 68 || u32_at(bytes, 0) != MEOW || u32_at(bytes, 4) != OBJREF_STANDARD {
        return None;
    }
    Some((guid_of(bytes, 8), named(&bytes[24..64])))
}

/// CoReleaseMarshalData(stream).
fn release_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> u64 {
    if stream == 0 {
        return E_INVALIDARG;
    }
    let result = (|| -> Result<u64, u64> {
        let (kind, _) = header(ctx, memory, stream)?;
        if kind == OBJREF_CUSTOM {
            let (clsid, size) = custom_rest(ctx, memory, stream)?;
            if clsid == CLSID_INPROC_FREE_MARSHALER {
                return Ok(ftm_release(ctx, memory, stream));
            }
            let (hr, marshal) = unmarshaler(ctx, memory, &clsid);
            if marshal == 0 {
                seek(memory, stream, i64::from(size), 1);
                return Err(if hr == S_OK { E_NOINTERFACE } else { hr });
            }
            let hr = ocall(ctx, memory, marshal, 7, &[stream]);
            release(ctx, memory, marshal);
            return Ok(hr);
        }
        // An entry already had (or released) is no error.
        let (named, _) = standard_rest(ctx, memory, stream)?;
        if let Some(id) = own_entry(ctx, &named) {
            let entry = ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().entries.remove(&id);
            if let Some(entry) = entry {
                release(ctx, memory, entry.interface);
            }
        } else if named.pid.is_some() {
            // Another process's: its entry let go there (#1673).
            super::xcall::release_data(ctx, memory, &named);
        }
        Ok(S_OK)
    })();
    match result {
        Ok(hr) | Err(hr) => hr,
    }
}

/// A new stream in global memory (CreateStreamOnHGlobal(NULL, TRUE)).
fn new_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u64> {
    let scratch = Scratch::new(ctx, 8)?;
    let _ = put_ptr(memory, scratch.va(0), 0);
    let hr = super::win32(ctx, memory, "ole32.dll", "CreateStreamOnHGlobal", &[0, 1, scratch.at]);
    let stream = ptr(memory, scratch.va(0));
    (hr == 0 && stream != 0).then_some(stream)
}

/// CoMarshalInterThreadInterfaceInStream into `stream`: a normal
/// in-process marshal, the stream back at its start and given to `out`
/// (released on failure).
pub fn in_thread_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, riid: u64, object: u64, out: u64) -> u64 {
    let hr = marshal(ctx, memory, stream, riid, object, MSHCTX_INPROC, 0, MSHLFLAGS_NORMAL);
    if hr != S_OK {
        release(ctx, memory, stream);
        return hr;
    }
    seek(memory, stream, 0, 0);
    let _ = put_ptr(memory, out, stream);
    S_OK
}

// ── The free-threaded marshaler ──

/// CoCreateFreeThreadedMarshaler(outer, &marshaler): its inner IUnknown,
/// then its IMarshal (whose IUnknown is the outer object's).
fn create_ftm(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let size = memory.ptr_size();
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(2 * size) else {
        let _ = put_ptr(memory, out, 0);
        return E_OUTOFMEMORY;
    };
    crate::win32::set_vtable(ctx, memory, object, FTM_UNKNOWN);
    crate::win32::set_vtable(ctx, memory, object + size, FTM_MARSHAL);
    let object = u64::from(object);
    let outer = if outer == 0 { object } else { outer };
    ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().ftms.insert(object, Ftm { outer, refs: 1 });
    let _ = put_ptr(memory, out, object);
    S_OK
}

/// The inner IUnknown's QueryInterface: itself and its IMarshal.
fn ftm_query(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, riid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let iid = guid_at(memory, riid);
    let interface = match iid {
        IID_IUNKNOWN => object,
        IID_IMARSHAL => object + u64::from(memory.ptr_size()),
        _ => {
            let _ = put_ptr(memory, out, 0);
            return E_NOINTERFACE;
        }
    };
    let _ = put_ptr(memory, out, interface);
    // The IMarshal counts for the outer object, as an aggregate's
    // interfaces do.
    let outer = ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().ftms.get(&object).map_or(object, |f| f.outer);
    if interface == object || outer == object {
        ftm_refs(ctx, object, 1);
    } else {
        ocall(ctx, memory, outer, 1, &[]);
    }
    S_OK
}

/// The inner IUnknown's AddRef (`by` 1) and Release (-1): its count; at
/// none it is gone.
fn ftm_refs(ctx: &ApiContext, object: u64, by: i32) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let ftms = &mut shared.ext.get_mut::<Marshalled>().ftms;
    let Some(ftm) = ftms.get_mut(&object) else {
        return 0;
    };
    ftm.refs = ftm.refs.saturating_add_signed(by);
    let refs = ftm.refs;
    if refs == 0 {
        ftms.remove(&object);
        shared.heap.free(object as u32);
    }
    u64::from(refs)
}

/// IMarshal::MarshalInterface: in the process, the interface's pointer
/// (with a reference) and the process's secret; elsewhere the standard
/// way.
fn ftm_marshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, riid: u64, object: u64, context: u32, flags: u32) -> u64 {
    let iid = guid_at(memory, riid);
    let (hr, interface) = query(ctx, memory, object, &iid);
    if interface == 0 {
        return if hr == S_OK { E_NOINTERFACE } else { hr };
    }
    if context != MSHCTX_INPROC {
        return standard_marshal(ctx, memory, stream, &iid, interface, flags, None);
    }
    let mut data = Vec::with_capacity(FTM_DATA as usize);
    data.extend_from_slice(&flags.to_le_bytes());
    data.extend_from_slice(&interface.to_le_bytes());
    data.extend_from_slice(&secret(ctx));
    let hr = write(ctx, memory, stream, &data);
    if hr != S_OK {
        release(ctx, memory, interface);
    }
    hr
}

/// The free-threaded marshaler's data: its flags and pointer, if it is
/// this process's.
fn ftm_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<(u32, u64), u64> {
    let bytes = read(ctx, memory, stream, FTM_DATA)?;
    if bytes[12..28] != secret(ctx) {
        return Err(CO_E_OBJNOTCONNECTED);
    }
    Ok((u32_at(&bytes, 0), u64::from_le_bytes(bytes[4..12].try_into().unwrap_or_default())))
}

/// IMarshal::UnmarshalInterface (riid at `riid`, or the IID `target`):
/// the interface asked of the pointer; a normal marshal's reference let
/// go each time (Windows keeps no count of them).
fn ftm_unmarshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, riid: u64, out: u64, target: Option<[u8; 16]>) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    let _ = put_ptr(memory, out, 0);
    let (flags, pointer) = match ftm_data(ctx, memory, stream) {
        Ok(data) => data,
        Err(hr) => return hr,
    };
    let iid = target.unwrap_or_else(|| guid_at(memory, riid));
    let (hr, interface) = query(ctx, memory, pointer, &iid);
    let _ = put_ptr(memory, out, interface);
    if flags & 3 == MSHLFLAGS_NORMAL {
        release(ctx, memory, pointer);
    }
    if hr == S_OK && interface == 0 {
        E_NOINTERFACE
    } else {
        hr
    }
}

/// IMarshal::ReleaseMarshalData: the marshal's reference let go.
fn ftm_release(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> u64 {
    match ftm_data(ctx, memory, stream) {
        Ok((_, pointer)) => {
            release(ctx, memory, pointer);
            S_OK
        }
        Err(hr) => hr,
    }
}

#[cfg(test)]
#[path = "marshal_tests.rs"]
mod tests;
